//! A single packet from the signed-in session to the root launcher. The
//! abstract name only locates the session. A pidfd obtained independently
//! by the launcher identifies it, including when a name or PID is reused.

use crate::{Reader, other_end};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::fstat,
    net::{
        AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
        SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix, SocketFlags,
        SocketType, bind, listen, recvmsg, sendmsg, socket_with,
        sockopt::{set_socket_passcred, socket_peercred},
    },
};
use std::{
    io::{self, ErrorKind, IoSlice, IoSliceMut},
    mem::MaybeUninit,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
};

fn refused() -> io::Error {
    ErrorKind::PermissionDenied.into()
}

fn address(pid: i32) -> io::Result<SocketAddrUnix> {
    Ok(SocketAddrUnix::new_abstract_name(
        format!("doma-session-display-v1-{pid}").as_bytes(),
    )?)
}

pub const FLAGS: SocketFlags = SocketFlags::CLOEXEC.union(SocketFlags::NONBLOCK);

fn socket() -> io::Result<OwnedFd> {
    Ok(socket_with(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        FLAGS,
        None,
    )?)
}

pub fn listener() -> io::Result<OwnedFd> {
    let fd = socket()?;
    bind(
        &fd,
        &address(rustix::process::getpid().as_raw_nonzero().get())?,
    )?;
    listen(&fd, 8)?;
    Ok(fd)
}

fn alive(process: BorrowedFd<'_>) -> io::Result<()> {
    let mut end = [PollFd::from_borrowed_fd(process, PollFlags::IN)];
    if poll(&mut end, Some(&Timespec::default()))? != 0 {
        return Err(refused());
    }
    Ok(())
}

fn same_peer(
    socket: BorrowedFd<'_>,
    manager: BorrowedFd<'_>,
    pid: i32,
    owner: u32,
) -> io::Result<()> {
    let peer = socket_peercred(socket)?;
    let held = other_end(socket)?;
    let expected = fstat(manager)?;
    let actual = fstat(&held)?;
    if peer.uid.as_raw() != owner
        || peer.pid.as_raw_nonzero().get() != pid
        || (actual.st_dev, actual.st_ino) != (expected.st_dev, expected.st_ino)
    {
        return Err(refused());
    }
    alive(held.as_fd())?;
    alive(manager)
}

/// The launcher supplies the login manager it trusts, never an address or
/// process number read from an app. Display::pin checks the installed files.
pub fn connect(manager: BorrowedFd<'_>, owner: u32) -> io::Result<OwnedFd> {
    let chain = Reader::default().of_pidfd(manager).ok_or_else(refused)?;
    if owner == 0
        || !chain.is_the_session()
        || chain.first().user != owner
        || !chain.first().is_real
    {
        return Err(refused());
    }
    let pid = chain.first().pid;
    let fd = socket()?;
    set_socket_passcred(&fd, true)?;
    rustix::net::connect(&fd, &address(pid)?)?;
    same_peer(fd.as_fd(), manager, pid, owner)?;
    Ok(fd)
}

/// Only root may receive even a temporary copy of a listener. Check the
/// live peer as well as its effective UID at connect (e.g. a setuid tool).
pub fn to_root(socket: BorrowedFd<'_>, pins: [BorrowedFd<'_>; 5]) -> io::Result<()> {
    let peer = socket_peercred(socket)?;
    if !peer.uid.is_root() {
        return Err(refused());
    }
    let process = other_end(socket)?;
    let pid = peer.pid.as_raw_nonzero();
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    let ids = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .ok_or_else(refused)?;
    if !ids.split_whitespace().eq(["0"; 4]) {
        return Err(refused());
    }
    alive(process.as_fd())?;
    send(socket, &pins)
}

fn send(socket: BorrowedFd<'_>, pins: &[BorrowedFd<'_>]) -> io::Result<()> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(5))];
    let mut more = SendAncillaryBuffer::new(&mut space);
    if !more.push(SendAncillaryMessage::ScmRights(pins))
        || sendmsg(
            socket,
            &[IoSlice::new(b"D")],
            &mut more,
            SendFlags::NOSIGNAL,
        )? != 1
    {
        return Err(refused());
    }
    Ok(())
}

/// In order, the compositor pidfd, direct and desktop O_PATH handles,
/// then both listeners for the launcher's kernel check. Always close the
/// listeners after comparing them, before doing anything with the app.
pub fn receive(socket: BorrowedFd<'_>) -> io::Result<[OwnedFd; 5]> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1), ScmRights(5))];
    let mut more = RecvAncillaryBuffer::new(&mut space);
    let mut byte = [0];
    let got = recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut byte)],
        &mut more,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let mut sender = None;
    let mut pins = Vec::new();
    for item in more.drain() {
        match item {
            RecvAncillaryMessage::ScmCredentials(peer) => sender = Some(peer),
            RecvAncillaryMessage::ScmRights(files) => pins.extend(files),
            _ => return Err(refused()),
        }
    }
    if got.bytes != 1
        || byte != *b"D"
        || got
            .flags
            .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC)
        || sender != Some(socket_peercred(socket)?)
    {
        return Err(refused());
    }
    pins.try_into().map_err(|_| refused())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::{
        fs::{Mode, OFlags, open},
        io::{FdFlags, fcntl_getfd},
        net::{accept_with, connect as dial},
        process::{getpid, getuid},
    };
    use std::os::unix::net::UnixListener;

    #[test]
    fn only_the_pinned_session_and_root_can_exchange_the_five_descriptors() {
        let pid = getpid().as_raw_nonzero().get();
        let own = crate::hold(pid).unwrap();
        let uid = getuid().as_raw();
        let server = listener().unwrap();
        let client = socket().unwrap();
        set_socket_passcred(&client, true).unwrap();
        dial(&client, &address(pid).unwrap()).unwrap();
        let peer = accept_with(&server, FLAGS).unwrap();
        same_peer(client.as_fd(), own.as_fd(), pid, uid).unwrap();
        assert!(same_peer(client.as_fd(), own.as_fd(), pid, uid ^ 1).is_err());
        assert!(same_peer(client.as_fd(), own.as_fd(), pid + 1, uid).is_err());
        assert!(same_peer(client.as_fd(), server.as_fd(), pid, uid).is_err());
        assert!(connect(own.as_fd(), uid).is_err());

        let folder = tempfile::tempdir().unwrap();
        let bind = |name| {
            let path = folder.path().join(name);
            let listener = UnixListener::bind(&path).unwrap();
            let pin = open(&path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty()).unwrap();
            (listener, pin)
        };
        let (direct, wayland) = bind("wayland-direct");
        let (control, desktop) = bind("desktop.sock");
        let pins = [
            own.as_fd(),
            wayland.as_fd(),
            desktop.as_fd(),
            direct.as_fd(),
            control.as_fd(),
        ];
        if uid == 0 {
            to_root(peer.as_fd(), pins).unwrap();
        } else {
            assert!(to_root(peer.as_fd(), pins).is_err());
            assert_eq!(
                receive(client.as_fd()).unwrap_err().kind(),
                ErrorKind::WouldBlock
            );
            // Only the wire format, on the fixture's own descriptors.
            send(peer.as_fd(), &pins).unwrap();
        }
        let received = receive(client.as_fd()).unwrap();
        for (before, after) in pins.into_iter().zip(received) {
            assert_eq!(fstat(before).unwrap().st_ino, fstat(&after).unwrap().st_ino);
            assert!(fcntl_getfd(after).unwrap().contains(FdFlags::CLOEXEC));
        }
        send(peer.as_fd(), &pins[..4]).unwrap();
        assert_eq!(
            receive(client.as_fd()).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
    }
}
