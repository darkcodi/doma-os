//! What goes over the socket between the profile service and the reader: a message as JSON, open files beside it, and files as they are behind it.
//!
//! ```text
//! 4 bytes: how long the JSON is    8 bytes: how long all files are together    JSON    files
//! ```

use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::{self, ErrorKind, IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// All files of a profile, and room for more.
const FILES: usize = 24;
/// What a whole profile says, many times over.
const LONGEST_MESSAGE: usize = 64 << 20;
const LONGEST_FILES: u64 = 256 << 20;
const HEAD: usize = 12;

/// The socket, but only until this moment. **A limit for each read is none for all of them:** the other end can say one byte now and then.
/// `None`: for as long as it takes, and then the kernel isn't asked for anything beside the reading and writing.
struct Until<'a> {
    stream: &'a UnixStream,
    end: Option<Instant>,
}

impl Until<'_> {
    fn left(&self) -> io::Result<Option<Duration>> {
        let Some(end) = self.end else {
            return Ok(None);
        };
        let left = end.saturating_duration_since(Instant::now());
        match left.is_zero() {
            true => Err(ErrorKind::TimedOut.into()),
            false => Ok(Some(left)),
        }
    }

    fn before_reading(&self) -> io::Result<()> {
        let left = self.left()?;
        left.map_or(Ok(()), |left| self.stream.set_read_timeout(Some(left)))
    }

    fn before_writing(&self) -> io::Result<()> {
        let left = self.left()?;
        left.map_or(Ok(()), |left| self.stream.set_write_timeout(Some(left)))
    }
}

impl Read for Until<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.before_reading()?;
        self.stream.read(bytes)
    }
}

impl Write for Until<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.before_writing()?;
        self.stream.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `end`: the moment at which it gives up.
pub fn send(
    stream: &UnixStream,
    message: &impl Serialize,
    files: &[&[u8]],
    open: &[BorrowedFd<'_>],
    end: Option<Instant>,
) -> io::Result<()> {
    let mut socket = Until { stream, end };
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
        socket.before_writing()?;
        sent = rustix::net::sendmsg(stream, &part, &mut along, SendFlags::NOSIGNAL)?;
    }
    socket.write_all(&head[sent..])?;
    socket.write_all(&message)?;
    files.iter().try_for_each(|file| socket.write_all(file))
}

/// A message with what came with it: all files in one piece, and the open ones.
pub struct Received<T> {
    pub message: T,
    pub files: Vec<u8>,
    pub open: Vec<OwnedFd>,
}

/// `None` if the other end has closed before the first byte. `end`: the moment at which it gives up.
pub fn receive<T: DeserializeOwned>(
    stream: &UnixStream,
    end: Option<Instant>,
) -> io::Result<Option<Received<T>>> {
    let mut socket = Until { stream, end };
    let mut open = Vec::new();
    let mut head = [0; HEAD];
    let mut filled = 0;
    while filled < HEAD {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
        let mut along = RecvAncillaryBuffer::new(&mut space);
        let mut rest = [IoSliceMut::new(&mut head[filled..])];
        socket.before_reading()?;
        let got = match rustix::net::recvmsg(stream, &mut rest, &mut along, RecvFlags::CMSG_CLOEXEC)
        {
            Err(rustix::io::Errno::INTR) => continue,
            got => got?,
        };
        // A process with too few places for open files gets only some of them, and the others would look as if they weren't there.
        if got.flags.contains(ReturnFlags::CTRUNC) {
            return Err(ErrorKind::InvalidData.into());
        }
        let got = got.bytes;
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
        (&mut socket).take(long).read_to_end(&mut bytes)?;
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
            send(
                &here,
                &["a", "ü"],
                &[b"one", &large],
                &[open.as_fd()],
                soon(),
            )
            .unwrap();
        });
        let got = receive::<Vec<String>>(&there, soon()).unwrap().unwrap();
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
            receive::<Vec<String>>(&there, soon()).unwrap().is_none(),
            "the other end is closed"
        );
    }

    fn soon() -> Option<Instant> {
        Some(Instant::now() + Duration::from_secs(10))
    }

    /// Whoever has taken over the reader could hold up the service for hours otherwise.
    #[test]
    fn a_byte_now_and_then_gets_no_more_time() {
        let (mut here, there) = UnixStream::pair().unwrap();
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let sender = std::thread::spawn(move || {
            here.write_all(&u32::to_ne_bytes(1 << 20)).unwrap();
            here.write_all(&u64::to_ne_bytes(0)).unwrap();
            // Until the other end has given up, or the test takes too long.
            for _ in 0..1000 {
                let rest = stopped.recv_timeout(Duration::from_millis(10));
                if rest.is_ok() || here.write_all(b" ").is_err() {
                    return;
                }
            }
        });
        let start = Instant::now();
        let got = receive::<Vec<String>>(&there, Some(start + Duration::from_millis(200)));
        assert!(got.is_err());
        assert!(start.elapsed() < Duration::from_secs(5), "it goes on");
        let _ = stop.send(());
        sender.join().unwrap();
        // The same for one who never reads.
        let (here, _there) = UnixStream::pair().unwrap();
        let large = vec![0; 16 << 20];
        let end = Some(Instant::now() + Duration::from_millis(50));
        assert!(send(&here, &[""; 0], &[&large], &[], end).is_err());
    }

    /// The kernel says so and hands over the others.
    #[test]
    fn a_file_that_did_not_come_through_is_noticed() {
        let (here, there) = UnixStream::pair().unwrap();
        let open = tempfile::tempfile().unwrap();
        let many = [open.as_fd(); 2 * FILES];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2 * FILES))];
        let mut along = SendAncillaryBuffer::new(&mut space);
        assert!(along.push(SendAncillaryMessage::ScmRights(&many)));
        let mut head = u32::to_ne_bytes(2).to_vec();
        head.extend(u64::to_ne_bytes(0));
        head.extend(b"[]");
        let part = [IoSlice::new(&head)];
        rustix::net::sendmsg(&here, &part, &mut along, SendFlags::NOSIGNAL).unwrap();
        assert!(receive::<Vec<String>>(&there, soon()).is_err());
    }

    #[test]
    fn a_promise_costs_no_memory() {
        for (message, behind) in [(u32::MAX, 0), (2, u64::MAX)] {
            let (mut here, there) = UnixStream::pair().unwrap();
            here.write_all(&u32::to_ne_bytes(message)).unwrap();
            here.write_all(&u64::to_ne_bytes(behind)).unwrap();
            drop(here);
            assert!(receive::<Vec<String>>(&there, soon()).is_err());
        }
        // Half a message.
        let (mut here, there) = UnixStream::pair().unwrap();
        here.write_all(&u32::to_ne_bytes(100)).unwrap();
        here.write_all(&u64::to_ne_bytes(0)).unwrap();
        here.write_all(b"[]").unwrap();
        drop(here);
        assert!(receive::<Vec<String>>(&there, soon()).is_err());
    }
}
