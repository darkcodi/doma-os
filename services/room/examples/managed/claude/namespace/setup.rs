//! Between clone and exec the zygote has its own descriptor table.
//! Only the stopped, single-threaded child can reach these checks.
use super::{Held, OwnedFd, Result};
use doma_protected::projects::MapProbe;
use rustix::{
    io::Errno,
    net::{SocketType, sockopt::socket_type},
    process::{PidfdGetfdFlags, pidfd_getfd},
};
use std::os::fd::{AsFd, BorrowedFd};

pub(super) fn requested(req: &Held) -> bool {
    matches!(
        req.syscall as libc::c_long,
        libc::SYS_dup | libc::SYS_dup2 | libc::SYS_prctl
    )
}

pub(super) fn no_new_privileges(req: &Held) -> bool {
    req.syscall == libc::SYS_prctl as u32
        && req.args[..5] == [libc::PR_SET_NO_NEW_PRIVS as u64, 1, 0, 0, 0]
}

fn packet(fd: BorrowedFd<'_>) -> bool {
    socket_type(fd) == Ok(SocketType::SEQPACKET)
}

fn get(pin: &OwnedFd, number: i32) -> rustix::io::Result<OwnedFd> {
    pidfd_getfd(pin, number, PidfdGetfdFlags::empty())
}

#[derive(Default)]
pub(super) struct Remap {
    input: bool,
    sealed: bool,
}

impl Remap {
    pub(super) fn ready(&self, pin: &OwnedFd, maps: &MapProbe<'_>) -> Result<bool> {
        Ok(self.input && maps.is_null_input(get(pin, 0)?.as_fd())?)
    }

    pub(super) fn allow(&mut self, req: &Held, pin: &OwnedFd, maps: &MapProbe<'_>) -> Result<bool> {
        if self.sealed {
            return Ok(false);
        }
        if req.syscall == libc::SYS_prctl as u32 {
            self.sealed = no_new_privileges(req) && self.ready(pin, maps)?;
            if self.sealed {
                println!(
                    "The isolated child installed read-only null input and reasserted no new privileges."
                );
            }
            return Ok(self.sealed);
        }
        let [old, new, ..] = req.args;
        if !(3..=i32::MAX as u64).contains(&old) {
            return Ok(false);
        }
        let Ok(source) = get(pin, old as i32) else {
            return Ok(false);
        };
        if req.syscall == libc::SYS_dup2 as u32 && new == 0 && !self.input {
            self.input = maps.is_null_input(source.as_fd())?;
            if self.input {
                println!("The isolated child's stdin source is the pinned read-only null device.");
            }
            return Ok(self.input);
        }
        // The private packet pairs are the only movable IPC endpoints.
        // Never replace an existing stream (including Wayland), a pipe,
        // or any of the standard descriptors in a shuffle.
        if !self.ready(pin, maps)? || !packet(source.as_fd()) {
            return Ok(false);
        }
        if req.syscall == libc::SYS_dup as u32 {
            return Ok(true);
        }
        if req.syscall != libc::SYS_dup2 as u32 || !(3..=i32::MAX as u64).contains(&new) {
            return Ok(false);
        }
        Ok(match get(pin, new as i32) {
            Ok(target) => packet(target.as_fd()),
            Err(Errno::BADF) => true,
            Err(_) => false,
        })
    }
}

#[test]
fn the_setup_cannot_move_streams_or_change_another_process_setting() {
    use rustix::net::{AddressFamily, SocketFlags, socketpair};
    let mut call = Held {
        syscall: libc::SYS_prctl as u32,
        id: 1,
        pid: 123,
        at: false,
        short: false,
        args: [libc::PR_SET_NO_NEW_PRIVS as u64, 1, 0, 0, 0, 0],
    };
    assert!(no_new_privileges(&call));
    for slot in 0..5 {
        call.args[slot] ^= 1;
        assert!(!no_new_privileges(&call));
        call.args[slot] ^= 1;
    }
    for kind in [SocketType::STREAM, SocketType::DGRAM, SocketType::SEQPACKET] {
        let (first, _peer) =
            socketpair(AddressFamily::UNIX, kind, SocketFlags::CLOEXEC, None).unwrap();
        assert_eq!(packet(first.as_fd()), kind == SocketType::SEQPACKET);
    }
    let (reader, _writer) = std::io::pipe().unwrap();
    assert!(!packet(reader.as_fd()));
}
