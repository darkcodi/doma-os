//! Asks a screen to do things: what `doma screen`, the tests and agents use.

use crate::engine::{ANSWER, FIRST_WINDOW};
use crate::error::{Error, Result};
use crate::files::{open_below, wait_for};
use crate::protocol::{Action, Outcome, Reply, Request, VERSION};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Extra time for the way there and back, on a computer that is busy with builds.
const MARGIN: Duration = Duration::from_secs(20);

/// A connection to a screen.
pub struct Client {
    stream: UnixStream,
    received: Vec<u8>,
    next: u64,
    /// The folder the screen writes pictures to. They are copied from there.
    pictures: Option<PathBuf>,
}

impl Client {
    /// Connects to the `screen.sock` of a screen, which [`crate::Screens::open`] finds by name.
    pub fn connect(socket: &Path) -> Result<Client> {
        let stream = UnixStream::connect(socket).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => Error::refused(format!(
                "No screen answers at {}. In a live session, the owner has to turn it on first.",
                socket.display()
            )),
            _ => Error::io(format!("Can't connect to {}", socket.display()), e),
        })?;
        stream
            .set_nonblocking(true)
            .map_err(|e| Error::io("Can't talk to the screen", e))?;
        Ok(Client {
            stream,
            received: Vec::new(),
            next: 0,
            pictures: None,
        })
    }

    /// Lets `capture` with an `out` write anywhere. The screen itself writes only to this folder.
    pub fn with_pictures(mut self, folder: impl Into<PathBuf>) -> Client {
        self.pictures = Some(folder.into());
        self
    }

    /// Runs steps in order and stops at the first failure. The answer says how far it got.
    pub fn run(&mut self, steps: Vec<Action>) -> Result<Reply> {
        let limit = longest(&steps);
        self.run_within(steps, limit)
    }

    /// [`Client::run`] with a limit of your own, for a screen that the owner may pause for longer.
    pub fn run_within(&mut self, mut steps: Vec<Action>, limit: Duration) -> Result<Reply> {
        // Where the pictures go is our business. The screen may be in a sandbox and not even see that folder.
        let mut wanted = Vec::with_capacity(steps.len());
        for step in &mut steps {
            wanted.push(match step {
                Action::Capture { out, .. } => out.take().map(PathBuf::from),
                _ => None,
            });
        }
        self.next += 1;
        let request = Request {
            version: VERSION,
            id: self.next,
            steps,
        };
        let deadline = Instant::now() + limit;
        self.send(&request, deadline)?;
        let mut reply = self.receive(deadline, limit)?;
        for (outcome, out) in reply.results.iter_mut().zip(&wanted) {
            if let (Some(picture), Some(out)) = (&outcome.picture, out) {
                self.copy_picture(Path::new(picture), out)?;
                outcome.picture = Some(out.to_string_lossy().into_owned());
            }
        }
        Ok(reply)
    }

    /// Runs one step. A failed step is an error.
    pub fn step(&mut self, step: Action) -> Result<Outcome> {
        let mut reply = self.run(vec![step])?;
        if let Some(failure) = reply.failure {
            return Err(Error::Step(Box::new(failure)));
        }
        reply
            .results
            .pop()
            .ok_or_else(|| Error::refused("The screen answered without a result."))
    }

    fn send(&mut self, request: &Request, deadline: Instant) -> Result<()> {
        let failed = |e| Error::io("Can't send to the screen", e);
        let mut line = serde_json::to_vec(request).map_err(|e| failed(e.into()))?;
        line.push(b'\n');
        let mut rest = line.as_slice();
        while !rest.is_empty() {
            match self.stream.write(rest) {
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    let writable = rustix::event::PollFlags::OUT;
                    let left = deadline.saturating_duration_since(Instant::now());
                    let mut fds = [rustix::event::PollFd::new(&self.stream, writable)];
                    let ready = rustix::event::poll(&mut fds, Some(&crate::files::timespec(left)));
                    if ready == Ok(0) {
                        return Err(Error::refused("The screen doesn't take any requests."));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Err(ended()),
                Err(e) => return Err(failed(e)),
            }
        }
        Ok(())
    }

    fn receive(&mut self, deadline: Instant, limit: Duration) -> Result<Reply> {
        let failed = |e| Error::io("Can't read the screen's answer", e);
        let mut searched = 0;
        loop {
            if let Some(end) = self.received[searched..].iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.received.drain(..=searched + end).collect();
                searched = 0;
                let reply: Reply = serde_json::from_slice(&line).map_err(|e| {
                    Error::refused(format!(
                        "The screen's answer can't be read: {e}. Use the doma command from the same build."
                    ))
                })?;
                // Late answers to a request we have given up on are of no use to anyone.
                if reply.id == self.next || reply.id == 0 {
                    return Ok(reply);
                }
                continue;
            }
            searched = self.received.len();
            let mut chunk = [0; 64 * 1024];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(ended()),
                Ok(n) => self.received.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if !wait_for(&[self.stream.as_fd()], deadline).map_err(failed)? {
                        return Err(Error::refused(format!(
                            "The screen hasn't answered within {} seconds. It hangs, or someone has paused it.",
                            limit.as_secs()
                        )));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => return Err(ended()),
                Err(e) => return Err(failed(e)),
            }
        }
    }

    fn copy_picture(&self, picture: &Path, out: &Path) -> Result<()> {
        let mut from = match &self.pictures {
            // The screen may run something hostile, so its word isn't enough to copy just any file.
            Some(folder) => {
                let name = picture.strip_prefix(folder).map_err(|_| {
                    Error::refused(format!(
                        "The screen named a picture outside its own folder: {}.",
                        picture.display()
                    ))
                })?;
                open_below(folder, name).map_err(Error::reading(picture))?
            }
            None => File::open(picture).map_err(Error::reading(picture))?,
        };
        let mut to = File::create(out).map_err(Error::writing(out))?;
        io::copy(&mut from, &mut to).map_err(Error::writing(out))?;
        Ok(())
    }
}

fn ended() -> Error {
    Error::refused("The screen has ended, or closed the connection.")
}

/// The longest these steps can take if the screen works as it should.
pub(crate) fn longest(steps: &[Action]) -> Duration {
    let mut total = MARGIN;
    for step in steps {
        total = total.saturating_add(match step {
            Action::Run { .. } => FIRST_WINDOW + ANSWER,
            Action::Wait { timeout_ms, .. } | Action::Settle { timeout_ms, .. } => {
                Duration::from_millis(*timeout_ms)
            }
            Action::Stats { for_ms } => Duration::from_millis(*for_ms),
            // Arriving, dragging, dropping and answering take their time one after the other.
            _ if step.acts() => ANSWER * 6,
            _ => ANSWER,
        });
    }
    total.min(crate::strict::LONGEST_WAIT * 2)
}
