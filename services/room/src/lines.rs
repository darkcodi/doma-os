//! What the processes of a room say to each other: JSON, one line each, over sockets that no app can name.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::{self, IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;

pub fn send(mut to: impl Write, what: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    to.write_all(&line)
}

/// Collects what arrives until a line is complete.
#[derive(Debug, Default)]
pub struct Lines(Vec<u8>);

/// More than this in one line is nothing that one of us has written.
const LONGEST: usize = 16 << 20;

impl Lines {
    /// Reads once. `false`: the other side is gone.
    pub fn read(&mut self, mut from: impl Read) -> io::Result<bool> {
        let mut some = [0; 16 << 10];
        let length = match from.read(&mut some) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(true),
            // It went without reading everything.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => return Ok(false),
            other => other?,
        };
        if self.0.len() > LONGEST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.0.extend(&some[..length]);
        Ok(length > 0)
    }

    pub fn add(&mut self, some: &[u8]) {
        self.0.extend(some);
    }

    /// The next complete line. One that nobody understands is an error, and is gone then.
    pub fn take<T: DeserializeOwned>(&mut self) -> Option<io::Result<T>> {
        let end = self.0.iter().position(|byte| *byte == b'\n')?;
        let line: Vec<u8> = self.0.drain(..=end).collect();
        Some(serde_json::from_slice(&line).map_err(io::Error::from))
    }

    /// Waits for the next line. `None`: the other side is gone.
    pub fn wait<T: DeserializeOwned>(&mut self, mut from: impl Read) -> io::Result<Option<T>> {
        loop {
            if let Some(line) = self.take() {
                return line.map(Some);
            }
            if !self.read(&mut from)? {
                return Ok(None);
            }
        }
    }
}

/// One byte that says which descriptors these are, and the descriptors themselves.
pub fn send_descriptors(to: &UnixStream, kind: u8, all: &[&OwnedFd]) -> io::Result<()> {
    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
    let all: Vec<_> = all.iter().map(|one| one.as_fd()).collect();
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(8))];
    let mut ancillary = SendAncillaryBuffer::new(&mut space);
    if !all.is_empty() && !ancillary.push(SendAncillaryMessage::ScmRights(&all)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    sendmsg(
        to,
        &[IoSlice::new(&[kind])],
        &mut ancillary,
        SendFlags::NOSIGNAL,
    )?;
    Ok(())
}

/// The other end of [`send_descriptors`]. `None`: the other side is gone.
pub fn take_descriptors(from: &UnixStream) -> io::Result<Option<(u8, Vec<OwnedFd>)>> {
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(8))];
    let mut ancillary = RecvAncillaryBuffer::new(&mut space);
    let mut kind = [0];
    let got = loop {
        let mut into = [IoSliceMut::new(&mut kind)];
        match recvmsg(from, &mut into, &mut ancillary, RecvFlags::CMSG_CLOEXEC) {
            Err(rustix::io::Errno::INTR) => {}
            other => break other?,
        }
    };
    if got.bytes == 0 {
        return Ok(None);
    }
    let mut all = Vec::new();
    for message in ancillary.drain() {
        if let RecvAncillaryMessage::ScmRights(descriptors) = message {
            all.extend(descriptors);
        }
    }
    Ok(Some((kind[0], all)))
}
