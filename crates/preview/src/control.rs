//! Talking to QEMU, one JSON object per line (QMP).

use rustix::event::{PollFd, PollFlags, poll};
use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{IoSlice, Read};
use std::mem::MaybeUninit;
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// How long an answer may take.
const ANSWER: Duration = Duration::from_secs(10);
/// Far more than QEMU ever says at once.
const LONGEST: usize = 4 * 1024 * 1024;

#[derive(Debug)]
pub struct Control {
    socket: UnixStream,
    unread: Vec<u8>,
    /// What happened, in order. Read these after every call and whenever there is something to read.
    pub events: VecDeque<Value>,
    closed: bool,
    next: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Trouble {
    /// QEMU won't do it, and why.
    Refused(String),
    /// It is gone, or doesn't answer any more.
    Silent,
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Trouble::Refused(why) => f.write_str(why),
            Trouble::Silent => f.write_str("the machine doesn't answer"),
        }
    }
}

impl Control {
    /// Waits until QEMU has started. It greets first, and takes commands only after this one.
    pub fn open(socket: UnixStream, deadline: Instant) -> Result<Control, Trouble> {
        let mut control = Control {
            socket,
            unread: Vec::new(),
            events: VecDeque::new(),
            closed: false,
            next: 0,
        };
        control.call("qmp_capabilities", json!({}), None, deadline)?;
        Ok(control)
    }

    pub fn socket(&self) -> &UnixStream {
        &self.socket
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// [`call`](Control::call) with the usual deadline.
    pub fn ask(
        &mut self,
        command: &str,
        arguments: Value,
        descriptor: Option<BorrowedFd<'_>>,
    ) -> Result<Value, Trouble> {
        self.call(command, arguments, descriptor, Instant::now() + ANSWER)
    }

    /// Sends a command, with a descriptor if it needs one, and waits for the answer.
    pub fn call(
        &mut self,
        command: &str,
        arguments: Value,
        descriptor: Option<BorrowedFd<'_>>,
        deadline: Instant,
    ) -> Result<Value, Trouble> {
        self.next += 1;
        let id = self.next;
        let line = json!({"execute": command, "arguments": arguments, "id": id});
        self.send(&format!("{line}\n"), descriptor)
            .map_err(|_| Trouble::Silent)?;
        loop {
            let mut found = None;
            for line in self.lines() {
                if line["event"].is_string() {
                    self.events.push_back(line);
                } else if line["id"] == id {
                    found = Some(line);
                }
            }
            if let Some(mut answer) = found {
                return match answer.get("error") {
                    None => Ok(answer["return"].take()),
                    Some(error) => {
                        let why = error["desc"].as_str().unwrap_or("QEMU doesn't say why");
                        Err(Trouble::Refused(why.into()))
                    }
                };
            }
            if self.closed || !ready(&self.socket, Some(deadline)) {
                return Err(Trouble::Silent);
            }
            self.read();
        }
    }

    fn send(&self, line: &str, descriptor: Option<BorrowedFd<'_>>) -> rustix::io::Result<()> {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut along = SendAncillaryBuffer::new(&mut space);
        let descriptors: Vec<BorrowedFd> = descriptor.into_iter().collect();
        if !descriptors.is_empty() {
            along.push(SendAncillaryMessage::ScmRights(&descriptors));
        }
        let mut rest = line.as_bytes();
        while !rest.is_empty() {
            let sent = rustix::net::sendmsg(
                &self.socket,
                &[IoSlice::new(rest)],
                &mut along,
                SendFlags::NOSIGNAL,
            )?;
            along.clear();
            rest = &rest[sent..];
        }
        Ok(())
    }

    /// Reads once. There has to be something, or the other side has to be gone.
    pub fn read(&mut self) {
        let mut buffer = [0; 16 * 1024];
        match (&self.socket).read(&mut buffer) {
            Ok(0) => self.closed = true,
            Ok(length) => self.unread.extend_from_slice(&buffer[..length]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => self.closed = true,
        }
        if self.unread.len() > LONGEST {
            self.closed = true;
        }
    }

    /// Reads what QEMU said on its own.
    pub fn listen(&mut self) {
        self.read();
        let mut lines = self.lines();
        // An answer that came too late for whoever asked.
        lines.retain(|line| line["event"].is_string());
        self.events.extend(lines);
    }

    /// All complete lines.
    fn lines(&mut self) -> Vec<Value> {
        let Some(end) = self.unread.iter().rposition(|byte| *byte == b'\n') else {
            return Vec::new();
        };
        let complete: Vec<u8> = self.unread.drain(..=end).collect();
        complete
            .split(|byte| *byte == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect()
    }
}

/// Waits until there is something to read. `false` if that takes too long.
pub fn ready(fd: &impl std::os::fd::AsFd, deadline: Option<Instant>) -> bool {
    loop {
        let mut fds = [PollFd::new(fd, PollFlags::IN)];
        let left = deadline.map(|d| timespec(d.saturating_duration_since(Instant::now())));
        match poll(&mut fds, left.as_ref()) {
            Ok(0) => return false,
            Ok(_) => return true,
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return false,
        }
    }
}

fn timespec(time: std::time::Duration) -> rustix::event::Timespec {
    rustix::event::Timespec {
        tv_sec: time.as_secs() as _,
        tv_nsec: time.subsec_nanos() as _,
    }
}
