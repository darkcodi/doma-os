//! How the portal gets a connection to the door for the parts that sees every window and what somebody copies.
//!
//! systemd starts the portal, and everybody can ask systemd for that. The kernel names the process that has opened a connection, and that says
//! little: a program can open one, leave it to another process and then turn into the portal with `exec`. It is the same process, and its file is
//! Doma's own.
//!
//! So the portal hands the connection over itself. The compositor looks at the program first, and only then sends a number that nobody knows. If
//! the same process sends it back, then it was the real portal already when it read the number, and the connection that comes with it is one that
//! only the real one has made. The kernel names the sender of each message. `doma_guard::proof` does the same for connections to a message bus.
//!
//! ```text
//! the portal ──► look            ──► the compositor looks at the program
//!            ◄── proof: a number ◄──
//!            ──► proven: the number, with one end of a new connection ──►
//!            ◄── done            ◄── the other end sees the screen
//! ```
//!
//! **While the desktop is replaced,** an old one meets a new one. A compositor that doesn't know these lines says so, and [`open`] connects as
//! before. A portal that doesn't know them finds no screen to share and no clipboard, until it starts again. It must not be let in without a
//! proof, or every earlier portal on the disk would be a way around.

use crate::{Client, ClientEvent, Proof, ToCompositor, ToProgram, code};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::io;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

/// The compositor answers at once, or something is wrong with it.
const PATIENCE: Duration = Duration::from_secs(5);

/// Why the portal sees nothing.
#[derive(Debug, thiserror::Error)]
pub enum SightError {
    /// What the compositor has said.
    #[error("{0}")]
    Refused(String),
    #[error("The desktop didn't answer in time.")]
    Late,
    #[error("The connection to the desktop broke: {0}")]
    Broken(#[from] io::Error),
}

/// A connection to the door for the parts, `door`, that the compositor lets look. `desktop.sock` is beside it. It waits for the compositor.
pub fn open(door: &Path, build: &str) -> Result<UnixStream, SightError> {
    let desktop = door.with_file_name("desktop.sock");
    match Client::connect_to(&desktop, "portal", build) {
        Ok(client) => match prove(client)? {
            Some(own) => Ok(own),
            None => Ok(UnixStream::connect(door)?),
        },
        // Without the one, there is only the other.
        Err(error) => {
            tracing::debug!("{error}");
            Ok(UnixStream::connect(door)?)
        }
    }
}

/// `None` if this compositor wants no proof.
fn prove(mut client: Client) -> Result<Option<UnixStream>, SightError> {
    let until = Instant::now() + PATIENCE;
    let look = client.ask(|request| ToCompositor::Look { request });
    let number = match answer(&mut client, look, until)? {
        Ok(result) => {
            let proof: Proof = serde_json::from_value(result).map_err(io::Error::other)?;
            proof.number
        }
        Err(refusal) if refusal.code == code::UNSUPPORTED => return Ok(None),
        Err(refusal) => return Err(SightError::Refused(refusal.message)),
    };
    let (own, other) = UnixStream::pair()?;
    let proven = client.ask_with(other.into(), |request| ToCompositor::Proven {
        request,
        number,
    })?;
    match answer(&mut client, proven, until)? {
        Ok(_) => Ok(Some(own)),
        Err(refusal) => Err(SightError::Refused(refusal.message)),
    }
}

/// The answer to this question. Everything else that the compositor says meanwhile is for programs with windows.
fn answer(
    client: &mut Client,
    request: u64,
    until: Instant,
) -> Result<Result<serde_json::Value, crate::Refusal>, SightError> {
    loop {
        let mut found = None;
        for event in client.dispatch() {
            match event {
                ClientEvent::Line(ToProgram::Done(done)) if done.request == request => {
                    found = Some(done.into_result());
                }
                ClientEvent::Line(
                    ToProgram::Sync { request }
                    | ToProgram::Idle { request }
                    | ToProgram::Save { request },
                ) => client.answer(request, Ok(())),
                ClientEvent::Line(line) => {
                    if let Some(request) = line.request() {
                        let refusal =
                            crate::Refusal::new(code::UNSUPPORTED, "This connection only looks.");
                        client.answer(request, Err::<(), _>(refusal));
                    }
                }
                ClientEvent::Gone if found.is_none() => {
                    return Err(io::Error::from(io::ErrorKind::ConnectionReset).into());
                }
                ClientEvent::Gone => {}
            }
        }
        if let Some(found) = found {
            return Ok(found);
        }
        let left = until.saturating_duration_since(Instant::now());
        let left = Timespec::try_from(left).map_err(io::Error::other)?;
        match poll(&mut [PollFd::new(client, PollFlags::IN)], Some(&left)) {
            Ok(0) => return Err(SightError::Late),
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(io::Error::from(error).into()),
        }
    }
}
