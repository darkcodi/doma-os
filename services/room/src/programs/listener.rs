//! The kernel's side of holding programs: a filter that stops each `execve`, and the listener that hears of it.
//!
//! See `seccomp_unotify(2)`. Every program in the room inherits the filter, and nobody in there can take it off. If nobody listens any
//! more, each start fails with `ENOSYS`, so nothing hangs.

use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

const X86_64: u32 = 0xc000_003e;
const I386: u32 = 0x4000_0003;
/// Programs with short pointers on a 64-bit kernel say so in the number of the call.
const X32: u32 = 0x4000_0000;

/// What the kernel calls `struct seccomp_notif`: somebody waits in `execve`.
#[derive(Debug, Clone, Copy)]
pub struct Held {
    pub id: u64,
    #[cfg(feature = "nested-proof")]
    pub syscall: u32,
    /// The thread, as this process sees it.
    pub pid: u32,
    /// `execveat`, which can take an open file in place of a path.
    pub at: bool,
    /// Pointers have 4 bytes in place of 8.
    pub short: bool,
    pub args: [u64; 6],
}

/// Puts the filter on this thread and everything that it starts. `no_new_privs` has to be set. Allocates nothing.
///
/// A program that brings a listener of its own, such as another sandbox, gets `EBUSY`: the kernel allows one for each program.
pub fn install() -> io::Result<OwnedFd> {
    const fn load(at: u32) -> libc::sock_filter {
        step(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, at)
    }
    /// Goes on `yes` or `no` lines further below.
    const fn is(value: u32, yes: u8, no: u8) -> libc::sock_filter {
        step(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, yes, no, value)
    }
    const fn answer(value: u32) -> libc::sock_filter {
        step(libc::BPF_RET | libc::BPF_K, 0, 0, value)
    }
    const fn step(code: u32, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
        let code = code as u16;
        libc::sock_filter { code, jt, jf, k }
    }
    // In `struct seccomp_data`, the number of the call is at 0, and the kind of processor at 4.
    let mut filter = [
        load(4),
        is(X86_64, 2, 0),
        is(I386, 6, 0),
        answer(libc::SECCOMP_RET_ALLOW),
        load(0),
        is(libc::SYS_execve as u32, 7, 0),
        is(libc::SYS_execveat as u32, 6, 0),
        is(X32 | 520, 5, 0),
        is(X32 | 545, 4, 3),
        load(0),
        is(11, 2, 0),
        is(358, 1, 0),
        answer(libc::SECCOMP_RET_ALLOW),
        answer(libc::SECCOMP_RET_USER_NOTIF),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // With the second flag, only a signal that ends the program disturbs it while it waits. Otherwise the kernel would start the call
    // again after each one, and the owner would see the same question twice.
    let flags =
        libc::SECCOMP_FILTER_FLAG_NEW_LISTENER | libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV;
    for flags in [flags, libc::SECCOMP_FILTER_FLAG_NEW_LISTENER] {
        // SAFETY: the kernel copies the filter, and the listener is a new descriptor.
        let listener = unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                flags,
                &raw const program,
            )
        };
        if listener >= 0 {
            // SAFETY: as above.
            return Ok(unsafe { OwnedFd::from_raw_fd(listener as i32) });
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EINVAL) {
            return Err(error);
        }
    }
    Err(io::Error::from_raw_os_error(libc::EINVAL))
}

#[derive(Debug)]
pub struct Listener(OwnedFd);

impl AsFd for Listener {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl Listener {
    pub fn new(listener: OwnedFd) -> Self {
        // Both sides then run on the same processor, one after the other. Linux before 6.6 doesn't know it.
        const SET_FLAGS: libc::Ioctl = 0x4008_2104;
        const SYNC_WAKE_UP: libc::c_ulong = 1;
        // SAFETY: takes a number.
        unsafe { libc::ioctl(listener.as_raw_fd(), SET_FLAGS, SYNC_WAKE_UP) };
        Listener(listener)
    }

    /// Sleeps in the kernel until somebody starts a program. `None`: nobody is left in the room.
    pub fn next(&self) -> io::Result<Option<Held>> {
        loop {
            let mut poll = libc::pollfd {
                fd: self.0.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one descriptor, which this value owns.
            if unsafe { libc::poll(&raw mut poll, 1, -1) } < 0 {
                match io::Error::last_os_error() {
                    e if e.kind() == io::ErrorKind::Interrupted => continue,
                    e => return Err(e),
                }
            }
            if poll.revents & libc::POLLIN == 0 {
                return Ok(None);
            }
            // SAFETY: the kernel wants zeros here, and all of it is numbers.
            let mut notif: libc::seccomp_notif = unsafe { zeroed() };
            // SAFETY: the kernel writes no more than its own, older or same size.
            let result = unsafe {
                libc::ioctl(
                    self.0.as_raw_fd(),
                    libc::SECCOMP_IOCTL_NOTIF_RECV,
                    &raw mut notif,
                )
            };
            if result < 0 {
                match io::Error::last_os_error().raw_os_error() {
                    // Whoever waited was ended before this was read.
                    Some(libc::ENOENT | libc::EINTR) => continue,
                    _ => return Err(io::Error::last_os_error()),
                }
            }
            let nr = notif.data.nr as u32;
            let (at, short) = match notif.data.arch {
                I386 => (nr == 358, true),
                _ if nr & X32 != 0 => (nr == X32 | 545, true),
                _ => (nr == libc::SYS_execveat as u32, false),
            };
            return Ok(Some(Held {
                id: notif.id,
                #[cfg(feature = "nested-proof")]
                syscall: nr,
                pid: notif.pid,
                at,
                short,
                args: notif.data.args,
            }));
        }
    }

    /// Whether it still waits. After looking at a process by its number, this says that it was the right one.
    pub fn waits(&self, id: u64) -> bool {
        // SAFETY: the kernel reads one number.
        let result = unsafe {
            libc::ioctl(
                self.0.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_ID_VALID,
                &raw const id,
            )
        };
        result == 0
    }

    /// The caller may have gone while a worker waited, or its number may have been reused during the read.
    /// In either case nothing from that read may reach the owner or the list of programs.
    pub fn inspect<T>(&self, id: u64, read: impl FnOnce() -> T) -> Option<T> {
        if !self.waits(id) {
            return None;
        }
        let value = read();
        self.waits(id).then_some(value)
    }

    /// Lets it go on, or fails its call with this number. If it doesn't wait any more, nothing happens.
    pub fn answer(&self, id: u64, error: Option<i32>) {
        const _: () = assert!(size_of::<libc::seccomp_notif_resp>() == 24);
        let answer = libc::seccomp_notif_resp {
            id,
            val: 0,
            error: -error.unwrap_or(0),
            flags: match error {
                None => libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE as u32,
                Some(_) => 0,
            },
        };
        // SAFETY: the kernel reads the struct and keeps nothing.
        unsafe {
            libc::ioctl(
                self.0.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_SEND,
                &raw const answer,
            )
        };
    }
}
