//! Lines in and out of one socket, without ever waiting for the other side.

use crate::{Done, LONGEST_LINE, Refusal, ToCompositor, ToProgram, code};
use rustix::event::epoll::{self, EventData, EventFlags};
use rustix::io::Errno;
use rustix::net::{RecvFlags, SendFlags, Shutdown};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::VecDeque;
use std::io;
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
        })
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
            match rustix::net::recv(&self.stream, &mut chunk, RecvFlags::empty()) {
                Ok((0, _)) => return false,
                Ok((n, _)) => {
                    taken += n;
                    self.take(&chunk[..n], lines);
                }
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return true,
                Err(_) => return false,
            }
        }
        true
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
