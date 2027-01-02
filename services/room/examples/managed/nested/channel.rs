//! The compositor authenticated the original opener. Only the surviving
//! worker uses its window and asks the live clipboard broker for permission.
use super::super::window::Window;
use anyhow::{Context, Result, ensure};
use rustix::{
    io::{Errno, fcntl_dupfd_cloexec},
    net::{
        AddressFamily, RecvAncillaryBuffer, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage,
        SendFlags, SocketFlags, SocketType, recvmsg, sendmsg, socketpair,
    },
};
use std::{
    io::{self, IoSlice, IoSliceMut},
    mem::MaybeUninit,
    os::fd::{AsFd, AsRawFd},
};

fn descriptor(socket: &impl AsFd, refused: Errno) -> Result<()> {
    let (_read, write) = io::pipe()?;
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut send = SendAncillaryBuffer::new(&mut space);
    let files = [write.as_fd()];
    ensure!(send.push(SendAncillaryMessage::ScmRights(&files)));
    ensure!(
        sendmsg(
            socket,
            &[IoSlice::new(b"f")],
            &mut send,
            SendFlags::NOSIGNAL
        ) == Err(refused)
    );
    let mut receive = RecvAncillaryBuffer::new(&mut space);
    let mut byte = [0];
    let error = recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut byte)],
        &mut receive,
        RecvFlags::DONTWAIT,
    )
    .unwrap_err();
    ensure!(
        error == refused,
        "unexpected descriptor receive result: {error}"
    );
    Ok(())
}

pub(super) fn check(window: Window, display: i32) -> Result<()> {
    let (one, two) = socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )?;
    // The file hook refuses ordinary read/write on socket inodes. The
    // fixture exchanges the packet with socket operations.
    ensure!(rustix::io::write(&one, b"a") == Err(Errno::ACCESS));
    ensure!(rustix::net::send(&one, b"a", SendFlags::NOSIGNAL)? == 1);
    let mut byte = [0];
    ensure!(rustix::io::read(&two, &mut byte) == Err(Errno::ACCESS));
    ensure!(rustix::net::recv(&two, &mut byte, RecvFlags::DONTWAIT)?.0 == 1 && byte == *b"a");
    descriptor(&io::stdin(), Errno::PERM).context("private status socket")?;
    descriptor(&one, Errno::PERM).context("private packet socket")?;
    // Reusing the closed Wayland FD satisfies the number in seccomp.
    // Only the BPF control-message rule can still reject the wrong socket.
    drop(window);
    let reused = fcntl_dupfd_cloexec(&one, display)?;
    ensure!(reused.as_raw_fd() == display, "display socket still open");
    descriptor(&reused, Errno::ACCESS).context("reused display number")
}
