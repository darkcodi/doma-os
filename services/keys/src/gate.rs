//! The two sockets. systemd makes them, so a word from PAM waits there while the service still starts, and only the right ones can
//! connect: the socket for the sign-in belongs to root, and the other one to the owner.
//!
//! A line says what somebody wants, and the rest is a password, until whoever sends it closes their half. The answer is one line.

use crate::LONGEST;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags};
use std::io::IoSliceMut;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::time::Duration;
use tokio::io::{Interest, Ready};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

/// For somebody who connects and says nothing.
const PATIENCE: Duration = Duration::from_secs(5);
/// The bus, and more files of oo7 than anybody has.
const FILES: usize = 16;

pub struct Word {
    pub what: String,
    pub password: Zeroizing<Vec<u8>>,
    pub files: Vec<OwnedFd>,
}

/// Who is at the other end, as the kernel noted it when they connected.
pub fn from(stream: &UnixStream) -> std::io::Result<(u32, i32)> {
    let peer = stream.peer_cred()?;
    Ok((peer.uid(), peer.pid().unwrap_or(0)))
}

/// Reads until the other end has said everything.
pub async fn hear(stream: &UnixStream) -> std::io::Result<Word> {
    let hear = tokio::time::timeout(PATIENCE, hear_all(stream)).await;
    hear.map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))?
}

async fn hear_all(stream: &UnixStream) -> std::io::Result<Word> {
    // It never grows, so that no copy of a password stays behind.
    let mut all = Zeroizing::new(vec![0; 128 + LONGEST]);
    let (mut filled, mut files) = (0, Vec::new());
    loop {
        if filled == all.len() {
            return Err(std::io::Error::other("That is too long."));
        }
        let read = stream
            .async_io(Interest::READABLE, || {
                let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
                let mut control = RecvAncillaryBuffer::new(&mut space);
                let into = &mut [IoSliceMut::new(&mut all[filled..])];
                let got =
                    rustix::net::recvmsg(stream, into, &mut control, RecvFlags::CMSG_CLOEXEC)?;
                for message in control.drain() {
                    if let RecvAncillaryMessage::ScmRights(more) = message {
                        files.extend(more);
                    }
                }
                Ok(got.bytes)
            })
            .await?;
        if read == 0 {
            break;
        }
        filled += read;
        // These bring no password, and whoever says them stays.
        if [&b"bus\n"[..], b"state\n"].contains(&&all[..filled]) {
            break;
        }
    }
    let line = all[..filled].iter().position(|byte| *byte == b'\n');
    let line = line.ok_or_else(|| std::io::Error::other("That isn't a line."))?;
    Ok(Word {
        what: String::from_utf8_lossy(&all[..line]).into_owned(),
        password: Zeroizing::new(all[line + 1..filled].to_vec()),
        files,
    })
}

pub async fn say(stream: &UnixStream, line: &str) -> std::io::Result<()> {
    let line = format!("{line}\n");
    // It is shorter than what the kernel keeps for each socket, so one piece is all of it.
    stream.ready(Interest::WRITABLE).await?;
    stream.try_write(line.as_bytes()).map(drop)
}

/// Until the other end goes.
pub async fn gone(stream: &UnixStream) {
    let closed = |ready: Ready| ready.is_read_closed() || ready.is_error();
    while let Ok(ready) = stream.ready(Interest::READABLE | Interest::ERROR).await {
        if closed(ready)
            || !matches!(stream.try_read(&mut [0; 64]), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
        {
            return;
        }
    }
}
