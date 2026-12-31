//! Lines in and out of one socket, without ever waiting for the other side.

use crate::{Done, LONGEST_LINE, Refusal, ToCompositor, ToProgram, code};
use rustix::event::epoll::{self, EventData, EventFlags};
use rustix::io::Errno;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, Shutdown, recvmsg, sendmsg, sockopt::set_socket_passcred,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::VecDeque;
use std::io::{self, IoSlice, IoSliceMut, Read};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;

/// Bytes that wait for someone who doesn't read. After that, the connection ends.
pub(crate) const MOST_WAITING: usize = 4 * LONGEST_LINE;

/// One of the two directions.
pub(crate) trait Line: DeserializeOwned {
    /// The other direction.
    type Back: Serialize;
    fn is_unknown(&self) -> bool;
    fn answer(done: Done) -> Self::Back;
}

impl Line for ToProgram {
    type Back = ToCompositor;
    fn is_unknown(&self) -> bool {
        *self == ToProgram::Unknown
    }
    fn answer(done: Done) -> ToCompositor {
        ToCompositor::Done(done)
    }
}

impl Line for ToCompositor {
    type Back = ToProgram;
    fn is_unknown(&self) -> bool {
        *self == ToCompositor::Unknown
    }
    fn answer(done: Done) -> ToProgram {
        ToProgram::Done(done)
    }
}

/// As much as every line has in common.
#[derive(Deserialize, Default)]
#[serde(default)]
struct About {
    r#type: String,
    request: Option<u64>,
}

pub(crate) struct Link {
    stream: UnixStream,
    /// The beginning of a line whose end hasn't arrived.
    received: Vec<u8>,
    /// The line that is arriving is longer than allowed.
    skipping: bool,
    to_send: VecDeque<u8>,
    /// The other side takes nothing any more. It may have left something to read.
    deaf: bool,
    watched: EventFlags,
    /// What the program at the other end has to prove, see [`crate::sight`].
    proof: Option<Expected>,
}

/// A number that this process has to send back.
struct Expected {
    number: String,
    pid: i32,
    /// What came with it.
    handed: Option<OwnedFd>,
}

/// What has arrived at once.
struct Piece {
    bytes: usize,
    /// The process that has sent all of it, and the open files beside it. Only while a proof is expected.
    sender: Option<i32>,
    beside: Vec<OwnedFd>,
}

impl Link {
    pub fn peer(&self) -> Option<i32> {
        let peer = rustix::net::sockopt::socket_peercred(&self.stream).ok()?;
        Some(peer.pid.as_raw_nonzero().get())
    }

    /// Watches the stream with `epoll`, under this key.
    pub fn new(stream: UnixStream, epoll: &OwnedFd, key: u64) -> io::Result<Link> {
        stream.set_nonblocking(true)?;
        let watched = EventFlags::IN;
        epoll::add(epoll, &stream, EventData::new_u64(key), watched)?;
        Ok(Link {
            stream,
            received: Vec::new(),
            skipping: false,
            to_send: VecDeque::new(),
            deaf: false,
            watched,
            proof: None,
        })
    }

    /// Expects a number back from this process, and says which one. From now on, the kernel adds the sender to each message.
    pub fn expect_proof(&mut self, pid: i32) -> io::Result<String> {
        set_socket_passcred(&self.stream, true)?;
        let mut number = [0u8; 16];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut number)?;
        let number: String = number.iter().map(|byte| format!("{byte:02x}")).collect();
        self.proof = Some(Expected {
            number: number.clone(),
            pid,
            handed: None,
        });
        Ok(number)
    }

    /// What came with the right number from the right process. A number counts only once, right or wrong.
    pub fn handed(&mut self) -> Option<OwnedFd> {
        self.proof.take()?.handed
    }

    /// Watches for exactly what comes next. Has to follow everything that sends or receives.
    pub fn watch(&mut self, epoll: &OwnedFd, key: u64) {
        let mut wanted = EventFlags::IN;
        if !self.to_send.is_empty() {
            wanted |= EventFlags::OUT;
        }
        if wanted == self.watched {
            return;
        }
        match epoll::modify(epoll, &self.stream, EventData::new_u64(key), wanted) {
            Ok(()) => self.watched = wanted,
            Err(error) => {
                tracing::error!("A connection can't be watched: {error}");
                self.hang_up();
            }
        }
    }

    /// Ends the connection. Whoever reads next finds its end.
    pub fn hang_up(&mut self) {
        self.deaf = true;
        self.to_send = VecDeque::new();
        // It fails only if the other side was faster.
        let _ = rustix::net::shutdown(&self.stream, Shutdown::Both);
    }

    /// Sends a line now, or as much of it as fits. The rest waits for [`Link::flush`].
    pub fn send(&mut self, line: &impl Serialize) {
        if self.deaf {
            return;
        }
        let text = match serde_json::to_vec(line) {
            Ok(text) if text.len() <= LONGEST_LINE => text,
            Ok(text) => {
                tracing::error!("A line of {} bytes is too long to be sent.", text.len());
                return;
            }
            Err(error) => {
                tracing::error!("A line can't be written: {error}");
                return;
            }
        };
        self.to_send.extend(&text);
        self.to_send.push_back(b'\n');
        self.flush();
        if self.to_send.len() > MOST_WAITING {
            tracing::warn!("The other side of desktop.sock doesn't read. The connection ends.");
            self.hang_up();
        }
    }

    /// Sends a short line together with an open file, at once or not at all.
    pub fn send_with(&mut self, line: &impl Serialize, beside: OwnedFd) -> io::Result<()> {
        self.flush();
        if self.deaf {
            return Err(io::ErrorKind::NotConnected.into());
        }
        if !self.to_send.is_empty() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut text = serde_json::to_vec(line)?;
        text.push(b'\n');
        let files = [beside.as_fd()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut around = SendAncillaryBuffer::new(&mut space);
        around.push(SendAncillaryMessage::ScmRights(&files));
        let sent = sendmsg(
            &self.stream,
            &[IoSlice::new(&text)],
            &mut around,
            SendFlags::NOSIGNAL,
        )?;
        if sent < text.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }

    pub fn flush(&mut self) {
        while !self.to_send.is_empty() {
            let (text, _) = self.to_send.as_slices();
            match rustix::net::send(&self.stream, text, SendFlags::NOSIGNAL) {
                Ok(sent) => drop(self.to_send.drain(..sent)),
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return,
                Err(_) => {
                    self.deaf = true;
                    self.to_send = VecDeque::new();
                }
            }
        }
    }

    /// Takes in what has arrived, and stops after about `most` bytes. `false` if nothing will ever arrive again.
    pub fn receive<T: Line>(&mut self, most: usize, lines: &mut Vec<T>) -> bool {
        let mut chunk = [0; 16 * 1024];
        let mut taken = 0;
        while taken < most {
            match self.piece(&mut chunk) {
                Ok(Piece { bytes: 0, .. }) => return false,
                Ok(piece) => {
                    let text = &chunk[..piece.bytes];
                    taken += piece.bytes;
                    self.check(text, piece.sender, piece.beside);
                    self.take(text, lines);
                }
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return true,
                Err(_) => return false,
            }
        }
        true
    }

    /// The kernel never puts what two processes have sent into one piece, and ends one after an open file.
    fn piece(&self, into: &mut [u8]) -> Result<Piece, Errno> {
        if self.proof.is_none() {
            let (bytes, _) = rustix::net::recv(&self.stream, into, RecvFlags::empty())?;
            return Ok(Piece {
                bytes,
                sender: None,
                beside: Vec::new(),
            });
        }
        let mut space =
            [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1), ScmRights(4))];
        let mut around = RecvAncillaryBuffer::new(&mut space);
        let mut into = [IoSliceMut::new(into)];
        let bytes = recvmsg(
            &self.stream,
            &mut into,
            &mut around,
            RecvFlags::CMSG_CLOEXEC,
        )?
        .bytes;
        let mut piece = Piece {
            bytes,
            sender: None,
            beside: Vec::new(),
        };
        for message in around.drain() {
            match message {
                RecvAncillaryMessage::ScmCredentials(by) => {
                    piece.sender = Some(by.pid.as_raw_nonzero().get());
                }
                RecvAncillaryMessage::ScmRights(files) => piece.beside.extend(files),
                _ => {}
            }
        }
        Ok(piece)
    }

    /// Whether this is the proof: the last line of the piece, whole, from the right process, with one open file.
    fn check(&mut self, text: &[u8], sender: Option<i32>, mut beside: Vec<OwnedFd>) {
        let is_fresh = self.received.is_empty() && !self.skipping;
        let Some(expected) = &mut self.proof else {
            return;
        };
        let Some(text) = text.strip_suffix(b"\n") else {
            return;
        };
        if !is_fresh || sender != Some(expected.pid) || beside.len() != 1 {
            return;
        }
        let last = text.rsplit(|byte| *byte == b'\n').next();
        let line = serde_json::from_slice(last.unwrap_or_default());
        if let Ok(ToCompositor::Proven { number, .. }) = line
            && number == expected.number
        {
            expected.handed = beside.pop();
        }
    }

    fn take<T: Line>(&mut self, mut new: &[u8], lines: &mut Vec<T>) {
        while let Some(end) = new.iter().position(|byte| *byte == b'\n') {
            let line = &new[..end];
            new = &new[end + 1..];
            if std::mem::take(&mut self.skipping) || self.received.len() + line.len() > LONGEST_LINE
            {
                tracing::warn!("A line on desktop.sock was too long and is ignored.");
                self.received = Vec::new();
            } else if self.received.is_empty() {
                self.understand(line, lines);
            } else {
                self.received.extend_from_slice(line);
                let line = std::mem::take(&mut self.received);
                self.understand(&line, lines);
            }
        }
        if self.skipping || self.received.len() + new.len() > LONGEST_LINE {
            self.received = Vec::new();
            self.skipping = true;
        } else {
            self.received.extend_from_slice(new);
        }
    }

    fn understand<T: Line>(&mut self, line: &[u8], lines: &mut Vec<T>) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let error = match serde_json::from_slice::<T>(line) {
            Ok(line) if !line.is_unknown() => return lines.push(line),
            Ok(_) => None,
            Err(error) => Some(error),
        };
        let About { r#type, request } = serde_json::from_slice(line).unwrap_or_default();
        match error {
            Some(error) => {
                tracing::warn!("The line \"{type}\" on desktop.sock can't be read: {error}")
            }
            None => tracing::debug!("The line \"{type}\" on desktop.sock is from a newer program."),
        }
        // Whoever asks waits for an answer. An answer gets none.
        if let Some(request) = request
            && r#type != "done"
        {
            let message =
                format!("This version of the program doesn't know \"{type}\" in this form.");
            let refusal = Refusal::new(code::UNSUPPORTED, message);
            self.send(&T::answer(Done::new(request, Err::<(), _>(refusal))));
        }
    }
}

impl AsFd for Link {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }
}
