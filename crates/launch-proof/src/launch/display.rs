//! The trusted session pins the two socket nodes at bind time. The launcher
//! connects only the control channel. The app must be its own Wayland peer.
use super::{Group, refused};
use crate::{number, registered};
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{OFlags, fcntl_getfl, fcntl_setfl, fstat},
    io::{Errno, dup2},
    net::{
        AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with,
        sockopt::socket_peercred,
    },
    time::Timespec,
};
use std::{
    io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::Path,
};

struct Node {
    _pin: OwnedFd,
    address: SocketAddrUnix,
}

impl Node {
    fn new(pin: OwnedFd, owner: u32) -> io::Result<Self> {
        let info = fstat(&pin)?;
        if pin.as_raw_fd() < 3
            || !fcntl_getfl(&pin)?.contains(OFlags::PATH)
            || info.st_mode & libc::S_IFMT != libc::S_IFSOCK
            || info.st_uid != owner
        {
            return Err(refused());
        }
        Ok(Self {
            address: SocketAddrUnix::new(format!("/proc/self/fd/{}", pin.as_raw_fd()))?,
            _pin: pin,
        })
    }
}

pub struct Display {
    pub(super) owner: u32,
    listener: OwnedFd,
    pid: i32,
    compositor: OwnedFd,
    wayland: Node,
    desktop: Node,
}

fn installed(handle: &OwnedFd, program: &str, owner: u32) -> io::Result<i32> {
    let pid = number(handle.as_fd())?;
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    if !status
        .lines()
        .find_map(|s| s.strip_prefix("Uid:"))
        .is_some_and(|users| {
            users
                .split_whitespace()
                .map(|id| id.parse::<u32>().ok())
                .eq([Some(owner); 4])
        })
        || !doma_who::is_in_a_system(Path::new(&format!("/proc/{pid}/exe")), program)
        || registered(handle.as_fd())?.is_some()
    {
        return Err(refused());
    }
    Ok(pid)
}

impl Display {
    /// Both pidfds and both O_PATH handles come from the trusted session.
    /// SO_PEERCRED identifies whoever called listen, normally the session
    /// manager. A standalone compositor can own its own listeners instead.
    pub fn pin(
        group: &Group,
        compositor: OwnedFd,
        manager: Option<OwnedFd>,
        wayland: OwnedFd,
        desktop: OwnedFd,
    ) -> io::Result<Self> {
        let owner = group.owner();
        let compositor_pid = installed(&compositor, "doma-compositor", owner)?;
        let (listener, pid) = match manager {
            Some(manager) => {
                let pid = installed(&manager, "doma-session-manager", owner)?;
                (manager, pid)
            }
            None => (compositor.try_clone()?, compositor_pid),
        };
        if listener.as_raw_fd() < 3
            || compositor.as_raw_fd() < 3
            || fstat(&wayland)?.st_ino == fstat(&desktop)?.st_ino
        {
            return Err(refused());
        }
        Ok(Self {
            owner,
            listener,
            pid,
            compositor,
            wayland: Node::new(wayland, owner)?,
            desktop: Node::new(desktop, owner)?,
        })
    }

    pub fn processes(&self) -> [BorrowedFd<'_>; 2] {
        [self.listener.as_fd(), self.compositor.as_fd()]
    }

    pub fn clipboard(&self) -> io::Result<UnixStream> {
        Ok(self.connect(&self.desktop)?.into())
    }

    // Also called between clone and exec. Only stack data and syscalls here.
    fn connect(&self, node: &Node) -> rustix::io::Result<OwnedFd> {
        let socket = socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        connect(&socket, &node.address)?;
        let peer = socket_peercred(&socket)?;
        let held = doma_who::other_end(socket.as_fd()).map_err(|_| Errno::ACCESS)?;
        // The two live processes with this PID must be one and the same,
        // even if an old listener survived the death of its creator.
        let mut exits = [self.listener.as_fd(), self.compositor.as_fd(), held.as_fd()]
            .map(|fd| PollFd::from_borrowed_fd(fd, PollFlags::IN));
        if peer.pid.as_raw_nonzero().get() != self.pid
            || peer.uid.as_raw() != self.owner
            || poll(&mut exits, Some(&Timespec::default()))? != 0
        {
            return Err(Errno::ACCESS);
        }
        Ok(socket)
    }

    /// Only in the unprivileged child. Reuse the spare status descriptor
    /// after copying it to stdin. dup2 clears CLOEXEC only on this copy.
    pub(super) fn install(&self, target: &mut OwnedFd) -> rustix::io::Result<()> {
        let socket = self.connect(&self.wayland)?;
        fcntl_setfl(&socket, OFlags::empty())?;
        dup2(socket, target)
    }
}

#[cfg(test)]
mod tests;
