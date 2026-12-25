//! Answers `doma screen` on a Unix socket, inside the program that draws.
//!
//! The program needs three lines for it: watch the [`Server`]'s descriptor, set one timer for [`Server::deadline`],
//! and call [`Server::dispatch`] when either is due and after everything that changes the screen: a frame, a window,
//! a tree, an app's answer. In between, the server sleeps.

pub use crate::engine::{ANSWER, FIRST_WINDOW, Folders, Who};
use crate::engine::{Engine, refused};
use crate::error::{Error, Result};
use crate::protocol::Reply;
use crate::screen::Screen;
use rustix::event::epoll::{self, EventData, EventFlags};
use rustix::io::Errno;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The longest request. Everything a person or an agent writes fits many times over.
const LONGEST_LINE: usize = 4 * 1024 * 1024;
/// Requests of one connection that may wait. After that, nothing more is read from it until some are done.
const MOST_WAITING: usize = 32;
/// How often one call looks for more. The program that draws has other things to do.
const MOST_ROUNDS: usize = 8;
/// Connections at one time.
const MOST_CONNECTIONS: usize = 64;

/// Everything behind `screen.sock`. See the module for how to use it.
pub struct Server {
    epoll: OwnedFd,
    engine: Engine,
    listeners: BTreeMap<u64, Listener>,
    connections: BTreeMap<u64, Connection>,
    next: u64,
}

struct Listener {
    socket: UnixListener,
    who: Who,
    /// Removed at the end, if we made it.
    path: Option<PathBuf>,
}

struct Connection {
    stream: UnixStream,
    received: Vec<u8>,
    /// How much of `received` has been searched for the end of a line.
    searched: usize,
    to_send: Vec<u8>,
    /// The other end has nothing more to say. It may still wait for answers.
    finished: bool,
    watched: EventFlags,
}

impl Server {
    /// A server that nobody can reach yet. [`Server::adopt`] or [`Server::listen`] changes that.
    pub fn new(folders: Folders) -> Result<Server> {
        let failed = |e: io::Error| Error::io("Can't start answering doma screen", e);
        let server = Server {
            epoll: epoll::create(epoll::CreateFlags::CLOEXEC).map_err(|e| failed(e.into()))?,
            engine: Engine::new(folders, Instant::now()).map_err(failed)?,
            listeners: BTreeMap::new(),
            connections: BTreeMap::new(),
            next: 0,
        };
        // These two only have to wake us. Who it was is found out by looking.
        for wakes in [
            server.engine.programs.as_fd(),
            server.engine.saved().as_fd(),
        ] {
            epoll::add(
                &server.epoll,
                wakes,
                EventData::new_u64(u64::MAX),
                EventFlags::IN,
            )
            .map_err(|e| failed(e.into()))?;
        }
        Ok(server)
    }

    /// Makes a socket and answers on it. It appears in place only once it can be connected to.
    /// If there is one for [`Who::Owner`], agents can't undo what the owner did.
    pub fn listen(&mut self, path: &Path, who: Who) -> Result<()> {
        let failed = |e: io::Error| Error::io(format!("Can't listen on {}", path.display()), e);
        let mut name = path.as_os_str().to_owned();
        name.push(".new");
        let new = PathBuf::from(name);
        let _ = fs::remove_file(&new);
        let socket = UnixListener::bind(&new).map_err(failed)?;
        // The folder keeps others out. This does too, should the folder ever be opened up.
        fs::set_permissions(&new, fs::Permissions::from_mode(0o600)).map_err(failed)?;
        fs::rename(&new, path).map_err(failed)?;
        self.add_listener(socket, who, Some(path.to_owned()))
    }

    /// Answers on a socket that someone else has made, such as the session manager.
    pub fn adopt(&mut self, socket: UnixListener, who: Who) -> Result<()> {
        self.add_listener(socket, who, None)
    }

    fn add_listener(
        &mut self,
        socket: UnixListener,
        who: Who,
        path: Option<PathBuf>,
    ) -> Result<()> {
        let failed = |e: io::Error| Error::io("Can't answer doma screen", e);
        socket.set_nonblocking(true).map_err(failed)?;
        // One that was handed over stays open in every program we start, unless we say otherwise. Such a program could
        // then answer in our place.
        rustix::io::fcntl_setfd(&socket, rustix::io::FdFlags::CLOEXEC)
            .map_err(|e| failed(e.into()))?;
        self.next += 1;
        epoll::add(
            &self.epoll,
            &socket,
            EventData::new_u64(self.next),
            EventFlags::IN,
        )
        .map_err(|e| failed(e.into()))?;
        self.engine.owner_listens |= who == Who::Owner;
        self.listeners
            .insert(self.next, Listener { socket, who, path });
        Ok(())
    }

    /// Reads what has arrived, moves every request on as far as it goes and sends the answers. Never waits.
    pub fn dispatch(&mut self, screen: &mut dyn Screen) {
        self.dispatch_at(screen, Instant::now());
    }

    /// [`Server::dispatch`] with a time of your choice, for tests.
    pub fn dispatch_at(&mut self, screen: &mut dyn Screen, now: Instant) {
        // Everything that has arrived is read before anything runs. When the owner takes over, what an agent has
        // already sent has to be known, or it would run after the screen is handed back.
        for _ in 0..MOST_ROUNDS {
            let heard = self.hear(screen, now);
            for (to, reply) in self.engine.advance(screen, now) {
                self.answer(to, &reply);
            }
            let all: Vec<u64> = self.connections.keys().copied().collect();
            let mut more = false;
            for key in all {
                more |= self.tidy(key, screen, now);
            }
            if !heard && !more {
                return;
            }
        }
        // Someone sends faster than we can answer. The screen has to go on drawing in between.
        self.engine.wake();
    }

    /// Takes in what the sockets have to say. `false` if that was nothing.
    fn hear(&mut self, screen: &mut dyn Screen, now: Instant) -> bool {
        let mut events = Vec::with_capacity(64);
        let at_once = rustix::time::Timespec::default();
        let buffer = rustix::buffer::spare_capacity(&mut events);
        if epoll::wait(&self.epoll, buffer, Some(&at_once)).is_err() {
            return false;
        }
        let mut heard = false;
        for event in events {
            let key = event.data.u64();
            if self.listeners.contains_key(&key) {
                self.accept(key);
                heard = true;
            } else if self.connections.contains_key(&key) {
                self.transfer(key, event.flags, screen, now);
                heard = true;
            }
        }
        heard
    }

    /// When to call [`Server::dispatch`] again if nothing happens until then. `None`: not at all.
    pub fn deadline(&self) -> Option<Instant> {
        self.engine.deadline()
    }

    /// Someone asked the screen to end, and has been told that it will.
    pub fn wants_to_quit(&self) -> bool {
        self.engine.quit && self.connections.values().all(|c| c.to_send.is_empty())
    }

    /// Programs started with `run` that are still running.
    pub fn programs(&self) -> Vec<(u32, String)> {
        self.engine
            .programs
            .running()
            .map(|(pid, name)| (pid, name.to_owned()))
            .collect()
    }

    fn accept(&mut self, listener: u64) {
        let Some(listener) = self.listeners.get(&listener) else {
            return;
        };
        let who = listener.who;
        loop {
            // Any error means that there is nobody to talk to: they are gone already, or there is no room.
            let Ok((stream, _)) = listener.socket.accept() else {
                return;
            };
            let same_user = user_of(&stream) == Some(rustix::process::geteuid().as_raw());
            if !same_user
                || self.connections.len() >= MOST_CONNECTIONS
                || stream.set_nonblocking(true).is_err()
            {
                continue;
            }
            self.next += 1;
            let watched = EventFlags::IN | EventFlags::RDHUP;
            if epoll::add(&self.epoll, &stream, EventData::new_u64(self.next), watched).is_err() {
                continue;
            }
            self.engine.connect(self.next, who);
            self.connections.insert(
                self.next,
                Connection {
                    stream,
                    received: Vec::new(),
                    searched: 0,
                    to_send: Vec::new(),
                    finished: false,
                    watched,
                },
            );
        }
    }

    fn transfer(&mut self, key: u64, flags: EventFlags, screen: &mut dyn Screen, now: Instant) {
        if flags.intersects(EventFlags::HUP | EventFlags::ERR) {
            self.close(key, screen);
            return;
        }
        if flags.intersects(EventFlags::IN | EventFlags::RDHUP) {
            self.receive(key, now);
        }
        if flags.contains(EventFlags::OUT) {
            self.flush(key);
        }
    }

    fn receive(&mut self, key: u64, now: Instant) {
        let Some(connection) = self.connections.get_mut(&key) else {
            return;
        };
        let mut chunk = [0; 16 * 1024];
        while !connection.finished && connection.received.len() <= LONGEST_LINE {
            match connection.stream.read(&mut chunk) {
                Ok(0) => connection.finished = true,
                Ok(n) => connection.received.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => connection.finished = true,
            }
        }
        self.take_lines(key, now);
    }

    /// Hands complete lines to the engine. `true` if there were any.
    fn take_lines(&mut self, key: u64, now: Instant) -> bool {
        let mut taken = false;
        while let Some(connection) = self.connections.get_mut(&key) {
            if self.engine.unanswered(key) >= MOST_WAITING
                || connection.to_send.len() > LONGEST_LINE
            {
                break;
            }
            let rest = &connection.received[connection.searched..];
            let line: Vec<u8> = match rest.iter().position(|b| *b == b'\n') {
                Some(end) => {
                    let end = connection.searched + end;
                    let line = connection.received.drain(..=end).collect();
                    connection.searched = 0;
                    line
                }
                // The last line may come without its end.
                None if connection.finished && !connection.received.is_empty() => {
                    connection.searched = 0;
                    std::mem::take(&mut connection.received)
                }
                None => {
                    connection.searched = connection.received.len();
                    if connection.received.len() > LONGEST_LINE {
                        // There is no telling where the next request would begin.
                        connection.received.clear();
                        connection.searched = 0;
                        connection.finished = true;
                        let limit = LONGEST_LINE / (1024 * 1024);
                        let message = format!("A request has at most {limit} MiB.");
                        self.answer(key, &refused(message));
                    }
                    break;
                }
            };
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            taken = true;
            if let Some(reply) = self.engine.submit(key, &line, now) {
                self.answer(key, &reply);
                // Whoever doesn't send JSON talks to the wrong socket. There is no point in going on.
                if serde_json::from_slice::<serde::de::IgnoredAny>(&line).is_err()
                    && let Some(connection) = self.connections.get_mut(&key)
                {
                    connection.received.clear();
                    connection.searched = 0;
                    connection.finished = true;
                }
            }
        }
        taken
    }

    fn answer(&mut self, key: u64, reply: &Reply) {
        if let Some(connection) = self.connections.get_mut(&key)
            && let Ok(mut line) = serde_json::to_vec(reply)
        {
            line.push(b'\n');
            connection.to_send.append(&mut line);
        }
        self.flush(key);
    }

    fn flush(&mut self, key: u64) {
        let Some(connection) = self.connections.get_mut(&key) else {
            return;
        };
        while !connection.to_send.is_empty() {
            match connection.stream.write(&connection.to_send) {
                Ok(n) => drop(connection.to_send.drain(..n)),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    // Nobody is there to read it.
                    connection.to_send.clear();
                    connection.finished = true;
                }
            }
        }
    }

    /// Reads on where that had to stop, closes what is done with and watches for exactly what comes next.
    /// `true` if there is something new to run.
    fn tidy(&mut self, key: u64, screen: &mut dyn Screen, now: Instant) -> bool {
        let taken = self.take_lines(key, now);
        let waiting = self.engine.unanswered(key);
        let Some(connection) = self.connections.get_mut(&key) else {
            return taken;
        };
        if connection.finished
            && waiting == 0
            && connection.to_send.is_empty()
            && connection.received.is_empty()
        {
            self.close(key, screen);
            return taken;
        }
        let mut wanted = EventFlags::empty();
        let has_room = waiting < MOST_WAITING && connection.to_send.len() <= LONGEST_LINE;
        if !connection.finished && has_room {
            wanted |= EventFlags::IN | EventFlags::RDHUP;
        }
        if !connection.to_send.is_empty() {
            wanted |= EventFlags::OUT;
        }
        if wanted != connection.watched
            && epoll::modify(
                &self.epoll,
                &connection.stream,
                EventData::new_u64(key),
                wanted,
            )
            .is_ok()
        {
            connection.watched = wanted;
        }
        taken
    }

    fn close(&mut self, key: u64, screen: &mut dyn Screen) {
        if let Some(connection) = self.connections.remove(&key) {
            match epoll::delete(&self.epoll, &connection.stream) {
                Ok(()) | Err(Errno::NOENT) => {}
                // Closing the socket takes it out as well.
                Err(_) => {}
            }
        }
        self.engine.disconnect(key, screen);
    }
}

/// The user at the other end. Rustix can't be asked: it takes process 0 for impossible, and that is what the kernel
/// reports for everyone outside of our sandbox.
fn user_of(stream: &UnixStream) -> Option<u32> {
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the descriptor is open, and the kernel writes at most `length` bytes into a struct of that size, in which
    // every value is valid.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &raw mut length,
        )
    };
    (result == 0 && length as usize == size_of::<libc::ucred>()).then_some(peer.uid)
}

/// Readable when [`Server::dispatch`] has something to do.
impl AsFd for Server {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        for listener in self.listeners.values() {
            if let Some(path) = &listener.path {
                let _ = fs::remove_file(path);
            }
        }
    }
}
