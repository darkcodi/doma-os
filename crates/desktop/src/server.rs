//! The compositor's end of `desktop.sock`.

use crate::link::Link;
use crate::{Done, Refusal, ToCompositor, ToProgram};
use rustix::event::epoll::{self, EventFlags};
use rustix::net::sockopt::socket_peercred;
use serde::Serialize;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;

/// Read from one program before the others have their turn.
const ONE_TURN: usize = 1024 * 1024;

/// One connection. Never used twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProgramId(u64);

/// What [`Server::dispatch`] found.
// Nearly every event is a line, so making the others smaller would save nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ServerEvent {
    /// Never [`ToCompositor::Unknown`]. If the line is a question, it needs an answer: see [`ToCompositor::request`]. Some
    /// lines may only come from the session manager: see [`ToCompositor::is_for_session`] and [`Server::pid`].
    Line(ProgramId, ToCompositor),
    /// The program has gone. This is its last event.
    Gone(ProgramId),
}

/// The connections of all programs. It has no thread and never waits.
///
/// Watch its descriptor for reading and call [`Server::dispatch`] when it is readable. Accepting connections is up to the
/// caller, who has the listening socket.
pub struct Server {
    epoll: OwnedFd,
    programs: BTreeMap<ProgramId, Program>,
    last_program: u64,
    last_request: u64,
}

struct Program {
    link: Link,
    pid: u32,
}

impl Server {
    pub fn new() -> io::Result<Server> {
        Ok(Server {
            epoll: epoll::create(epoll::CreateFlags::CLOEXEC)?,
            programs: BTreeMap::new(),
            last_program: 0,
            last_request: 0,
        })
    }

    /// Takes over a connection that was just accepted.
    pub fn add(&mut self, stream: UnixStream) -> io::Result<ProgramId> {
        let pid = socket_peercred(&stream)?.pid.as_raw_nonzero().get() as u32;
        self.last_program += 1;
        let id = ProgramId(self.last_program);
        let link = Link::new(stream, &self.epoll, id.0)?;
        self.programs.insert(id, Program { link, pid });
        Ok(id)
    }

    /// The process that made the connection, as the kernel says. `None` if it has gone.
    pub fn pid(&self, id: ProgramId) -> Option<u32> {
        self.programs.get(&id).map(|program| program.pid)
    }

    /// Everybody who is connected, in the order they came.
    pub fn programs(&self) -> impl Iterator<Item = ProgramId> {
        self.programs.keys().copied()
    }

    /// Sends what is waiting and returns what has arrived. If a program has more to say, the descriptor stays readable.
    pub fn dispatch(&mut self) -> Vec<ServerEvent> {
        let mut ready = Vec::with_capacity(64);
        let at_once = rustix::time::Timespec::default();
        let buffer = rustix::buffer::spare_capacity(&mut ready);
        if let Err(error) = epoll::wait(&self.epoll, buffer, Some(&at_once)) {
            // Interrupted by a signal, usually. The descriptor is still readable then.
            tracing::debug!("Nothing can be read from desktop.sock right now: {error}");
            return Vec::new();
        }
        let mut events = Vec::new();
        for found in ready {
            let (id, flags) = (ProgramId(found.data.u64()), found.flags);
            let Some(Program { link, .. }) = self.programs.get_mut(&id) else {
                continue;
            };
            link.flush();
            let mut there = true;
            if flags != EventFlags::OUT {
                let mut lines = Vec::new();
                there = link.receive(ONE_TURN, &mut lines);
                events.extend(lines.into_iter().map(|line| ServerEvent::Line(id, line)));
            }
            link.watch(&self.epoll, id.0);
            if !there {
                self.programs.remove(&id);
                events.push(ServerEvent::Gone(id));
            }
        }
        events
    }

    /// Sends a line. Does nothing if the program has gone.
    pub fn send(&mut self, id: ProgramId, line: &ToProgram) {
        if let Some(Program { link, .. }) = self.programs.get_mut(&id) {
            link.send(line);
            link.watch(&self.epoll, id.0);
        }
    }

    /// Asks a program and returns the number of the question. The answer is a [`ToCompositor::Done`] with the same one. If
    /// [`ServerEvent::Gone`] comes first, there will be none.
    pub fn ask(&mut self, id: ProgramId, question: impl FnOnce(u64) -> ToProgram) -> u64 {
        self.last_request += 1;
        let request = self.last_request;
        self.send(id, &question(request));
        request
    }

    /// Answers a question: `Ok(())`, `Ok` with a result such as [`Token`](crate::Token), or why not.
    pub fn answer(&mut self, id: ProgramId, request: u64, answer: Result<impl Serialize, Refusal>) {
        self.send(id, &ToProgram::Done(Done::new(request, answer)));
    }

    /// Expects a number back from the process at the other end, together with one end of a connection. **Look at that process before this,** see
    /// [`crate::sight`].
    pub fn expect_proof(&mut self, id: ProgramId) -> io::Result<String> {
        let gone = || io::Error::from(io::ErrorKind::NotConnected);
        let Program { link, pid } = self.programs.get_mut(&id).ok_or_else(gone)?;
        link.expect_proof(i32::try_from(*pid).map_err(io::Error::other)?)
    }

    /// For [`ToCompositor::Proven`]: the connection that came with it. `None` if somebody else has sent it, or the number is wrong. Only once.
    pub fn proven(&mut self, id: ProgramId) -> Option<UnixStream> {
        let own = self.programs.get_mut(&id)?.link.handed()?;
        Some(own.into())
    }

    /// Ends a connection. [`ServerEvent::Gone`] still comes.
    pub fn hang_up(&mut self, id: ProgramId) {
        if let Some(Program { link, .. }) = self.programs.get_mut(&id) {
            link.hang_up();
        }
    }
}

/// Readable when [`Server::dispatch`] has something to do.
impl AsFd for Server {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}
