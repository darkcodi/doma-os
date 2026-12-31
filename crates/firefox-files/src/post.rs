//! What goes over the socket between the profile service and the reader: a message as JSON, open files beside it, and files as they are behind it.
//!
//! ```text
//! 4 bytes: how long the JSON is    8 bytes: how long all files are together    JSON    files
//! ```

use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::{self, ErrorKind, IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;

/// All files of a profile, and room for more.
const FILES: usize = 24;
/// What a whole profile says, many times over.
const LONGEST_MESSAGE: usize = 64 << 20;
const LONGEST_FILES: u64 = 256 << 20;
const HEAD: usize = 12;

pub fn send(
    mut stream: &UnixStream,
    message: &impl Serialize,
    files: &[&[u8]],
    open: &[BorrowedFd<'_>],
) -> io::Result<()> {
    let message = serde_json::to_vec(message)?;
    let behind: usize = files.iter().map(|file| file.len()).sum();
    if message.len() > LONGEST_MESSAGE || behind as u64 > LONGEST_FILES {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let mut head = Vec::with_capacity(HEAD);
    head.extend((message.len() as u32).to_ne_bytes());
    head.extend((behind as u64).to_ne_bytes());
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
    let mut along = SendAncillaryBuffer::new(&mut space);
    let mut sent = 0;
    if !open.is_empty() {
        if !along.push(SendAncillaryMessage::ScmRights(open)) {
            return Err(ErrorKind::ArgumentListTooLong.into());
        }
        let part = [IoSlice::new(&head)];
        sent = rustix::net::sendmsg(stream, &part, &mut along, SendFlags::NOSIGNAL)?;
    }
    stream.write_all(&head[sent..])?;
    stream.write_all(&message)?;
    files.iter().try_for_each(|file| stream.write_all(file))
}

/// A message with what came with it: all files in one piece, and the open ones.
pub struct Received<T> {
    pub message: T,
    pub files: Vec<u8>,
    pub open: Vec<OwnedFd>,
}

/// `None` if the other end has closed before the first byte.
pub fn receive<T: DeserializeOwned>(mut stream: &UnixStream) -> io::Result<Option<Received<T>>> {
    let mut open = Vec::new();
    let mut head = [0; HEAD];
    let mut filled = 0;
    while filled < HEAD {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
        let mut along = RecvAncillaryBuffer::new(&mut space);
        let mut rest = [IoSliceMut::new(&mut head[filled..])];
        let got = match rustix::net::recvmsg(stream, &mut rest, &mut along, RecvFlags::CMSG_CLOEXEC)
        {
            Err(rustix::io::Errno::INTR) => continue,
            got => got?.bytes,
        };
        for message in along.drain() {
            if let RecvAncillaryMessage::ScmRights(more) = message {
                open.extend(more);
            }
        }
        match (got, filled) {
            (0, 0) => return Ok(None),
            (0, _) => return Err(ErrorKind::UnexpectedEof.into()),
            _ => filled += got,
        }
    }
    let [a, b, c, d, long @ ..] = head;
    let (message, behind) = (u32::from_ne_bytes([a, b, c, d]), u64::from_ne_bytes(long));
    if message as usize > LONGEST_MESSAGE || behind > LONGEST_FILES {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let mut read = |long: u64| -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        // It grows with what comes, and not with what the other end promises.
        (&mut stream).take(long).read_to_end(&mut bytes)?;
        match bytes.len() as u64 == long {
            true => Ok(bytes),
            false => Err(ErrorKind::UnexpectedEof.into()),
        }
    };
    let message = serde_json::from_slice(&read(u64::from(message))?)?;
    let files = read(behind)?;
    Ok(Some(Received {
        message,
        files,
        open,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Seek;
    use std::os::fd::AsFd;

    #[test]
    fn a_message_arrives_with_its_files() {
        let (here, there) = UnixStream::pair().unwrap();
        let mut open = tempfile::tempfile().unwrap();
        open.write_all(b"open").unwrap();
        open.rewind().unwrap();
        let large = vec![7; 1 << 20];
        let sender = std::thread::spawn(move || {
            send(&here, &["a", "ü"], &[b"one", &large], &[open.as_fd()]).unwrap();
        });
        let got = receive::<Vec<String>>(&there).unwrap().unwrap();
        sender.join().unwrap();
        assert_eq!(got.message, ["a", "ü"]);
        assert_eq!(
            (got.files.len(), &got.files[..4]),
            (3 + (1 << 20), &b"one\x07"[..])
        );
        let mut text = String::new();
        std::fs::File::from(got.open.into_iter().next().unwrap())
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "open");
        assert!(
            receive::<Vec<String>>(&there).unwrap().is_none(),
            "the other end is closed"
        );
    }

    #[test]
    fn a_promise_costs_no_memory() {
        for (message, behind) in [(u32::MAX, 0), (2, u64::MAX)] {
            let (mut here, there) = UnixStream::pair().unwrap();
            here.write_all(&u32::to_ne_bytes(message)).unwrap();
            here.write_all(&u64::to_ne_bytes(behind)).unwrap();
            drop(here);
            assert!(receive::<Vec<String>>(&there).is_err());
        }
        // Half a message.
        let (mut here, there) = UnixStream::pair().unwrap();
        here.write_all(&u32::to_ne_bytes(100)).unwrap();
        here.write_all(&u64::to_ne_bytes(0)).unwrap();
        here.write_all(b"[]").unwrap();
        drop(here);
        assert!(receive::<Vec<String>>(&there).is_err());
    }
}
