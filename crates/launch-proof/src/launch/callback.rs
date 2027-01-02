//! Reserve a descriptor before clone. Only the trusted child setup can
//! turn its copy into a listener, after dropping root in the target group.
use super::{Group, refused};
use crate::{Identity, registered};
use rustix::net::{AddressFamily, SocketFlags, SocketType, bind, listen, socket_with};
use rustix::process::{PidfdGetfdFlags, pidfd_getfd};
use std::{
    fs::File,
    io,
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    os::fd::{AsRawFd, BorrowedFd},
};

pub struct Callback {
    slot: File,
    who: Identity,
}

impl Callback {
    pub fn reserve(group: &Group) -> io::Result<Self> {
        let slot = File::open("/dev/null")?;
        if slot.as_raw_fd() < 3 {
            return Err(refused());
        }
        Ok(Self {
            slot,
            who: group.identity().clone(),
        })
    }

    pub fn number(&self) -> i32 {
        self.slot.as_raw_fd()
    }

    pub(super) fn belongs_to(&self, group: &Group) -> bool {
        self.who == *group.identity()
    }

    /// After the worker has started. The worker supplies neither the PID
    /// nor the descriptor number. The network broker still checks the cookie.
    pub fn listener(&self, peer: BorrowedFd<'_>) -> io::Result<TcpListener> {
        if registered(peer)?.as_ref() != Some(&self.who) {
            return Err(refused());
        }
        let fd = pidfd_getfd(peer, self.number(), PidfdGetfdFlags::empty())?;
        if !rustix::net::sockopt::socket_acceptconn(&fd)? {
            return Err(refused());
        }
        let listener = TcpListener::from(fd);
        if listener.local_addr()?.ip() != Ipv4Addr::LOCALHOST {
            return Err(refused());
        }
        Ok(listener)
    }
}

// Only between clone and exec. Use syscall wrappers without allocation.
pub(super) fn install(slot: i32) -> bool {
    let Ok(fd) = socket_with(
        AddressFamily::INET,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    ) else {
        return false;
    };
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
    bind(&fd, &address).is_ok()
        && listen(&fd, 1).is_ok()
        // SAFETY: the child owns both descriptors. Only this reserved slot
        // survives exec, with no window in which the app can choose the port.
        && unsafe { libc::dup2(fd.as_raw_fd(), slot) } == slot
}

#[cfg(test)]
mod tests {
    use super::super::{Streams, child_calls};
    use super::*;
    use rustix::io::Errno;
    use rustix::net::{SocketFlags, accept_with};

    #[test]
    fn only_the_reserved_listener_can_accept_and_nobody_can_listen() -> io::Result<()> {
        let first = TcpListener::bind("127.0.0.1:0")?;
        let other = TcpListener::bind("127.0.0.1:0")?;
        first.set_nonblocking(true)?;
        other.set_nonblocking(true)?;
        for slot in [None, Some(first.as_raw_fd())] {
            let calls = child_calls(
                None,
                Streams {
                    build: false,
                    ssh: false,
                },
                false,
                false,
                false,
                slot,
            )?;
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    assert!(calls.install());
                    assert_eq!(listen(&first, 1), Err(Errno::PERM));
                    assert_eq!(
                        accept_with(&other, SocketFlags::CLOEXEC).unwrap_err(),
                        Errno::PERM
                    );
                    let expected = if slot.is_some() {
                        Errno::AGAIN
                    } else {
                        Errno::PERM
                    };
                    assert_eq!(
                        accept_with(&first, SocketFlags::CLOEXEC).unwrap_err(),
                        expected
                    );
                });
            });
        }
        Ok(())
    }
}
