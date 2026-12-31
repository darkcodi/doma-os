//! A program's end of `desktop.sock`.

use crate::link::Link;
use crate::{Done, Refusal, ToCompositor, ToProgram, VERSION, code};
use rustix::event::epoll;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use serde::Serialize;
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// Why there is no connection.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error(
        "Doma's desktop can't be found, because XDG_RUNTIME_DIR isn't set to a folder. Start this program inside Doma, or set \
         DOMA_FOREIGN=1 to try it on another desktop."
    )]
    NoRuntimeFolder,
    #[error(
        "Doma's desktop doesn't answer on {path}: {source}. Start this program inside Doma, or set DOMA_FOREIGN=1 to try it on \
         another desktop."
    )]
    Unavailable { path: PathBuf, source: io::Error },
}

impl ConnectError {
    /// The code for `doma screen` and the exit code 9.
    pub fn code(&self) -> &'static str {
        code::UNAVAILABLE
    }
}

/// What [`Client::dispatch`] found.
// Nearly every event is a line, so making the others smaller would save nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ClientEvent {
    /// Never [`ToProgram::Unknown`]. If the line is a question, the program has to answer it, also when it can't do that:
    /// see [`ToProgram::request`] and [`Client::answer`].
    Line(ToProgram),
    /// The compositor has gone. This is the last event. Save and exit with 0: the session manager starts the program again
    /// once there is a compositor.
    Gone,
}

/// The connection of a program to Doma's compositor. It has no thread and never waits.
///
/// Watch its descriptor for reading, whatever the event loop is, and call [`Client::dispatch`] when it is readable. Nothing
/// else is needed: the same descriptor also wakes the program when something is left to be sent. It fits into calloop's
/// `Generic`, tokio's `AsyncFd` and a plain `poll`.
///
/// ```no_run
/// use doma_desktop::{Client, ClientEvent, Refusal, ToProgram, code};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let Some(mut client) = Client::connect("explorer", "3f2a")? else {
///     return Ok(()); // On another desktop.
/// };
/// // … when the descriptor is readable:
/// for event in client.dispatch() {
///     match event {
///         ClientEvent::Line(ToProgram::Save { request }) => client.answer(request, Ok(())),
///         ClientEvent::Line(line) => {
///             if let Some(request) = line.request() {
///                 let refusal = Refusal::new(code::UNSUPPORTED, "Explorer can't do that.");
///                 client.answer(request, Err::<(), _>(refusal));
///             }
///         }
///         ClientEvent::Gone => std::process::exit(0),
///     }
/// }
/// # Ok(())
/// # }
/// ```
pub struct Client {
    epoll: OwnedFd,
    /// `None` once the compositor has gone.
    link: Option<Link>,
    last: u64,
}

impl Client {
    /// Connects to the desktop this program was started in and says hello. `app` is the short name, such as `explorer`.
    ///
    /// `None` with `DOMA_FOREIGN=1`: the program runs on another desktop, on purpose. In every other case, a program without
    /// a connection has to stop, so that no test ever opens a window on somebody's desktop.
    ///
    /// Works before the compositor is ready. The connection then waits in line.
    pub fn connect(app: &str, build: &str) -> Result<Option<Client>, ConnectError> {
        let foreign = std::env::var_os("DOMA_FOREIGN");
        match find(foreign, std::env::var_os("XDG_RUNTIME_DIR"))? {
            Some(path) => Client::connect_to(&path, app, build).map(Some),
            None => Ok(None),
        }
    }

    /// The same with a socket of your choice.
    pub fn connect_to(path: &Path, app: &str, build: &str) -> Result<Client, ConnectError> {
        open(path)
            .and_then(|stream| Client::new(stream, app, build))
            .map_err(|source| ConnectError::Unavailable {
                path: path.to_owned(),
                source,
            })
    }

    /// Says hello on a connection that exists already.
    pub fn new(stream: UnixStream, app: &str, build: &str) -> io::Result<Client> {
        let epoll = epoll::create(epoll::CreateFlags::CLOEXEC)?;
        let link = Link::new(stream, &epoll, 0)?;
        let mut client = Client {
            epoll,
            link: Some(link),
            last: 0,
        };
        client.send(&ToCompositor::Hello {
            version: VERSION,
            app: app.into(),
            build: build.into(),
        });
        Ok(client)
    }

    /// The connection itself, to ask the kernel who is at the other end. `None` once the compositor has gone.
    pub fn socket(&self) -> Option<BorrowedFd<'_>> {
        Some(self.link.as_ref()?.socket())
    }

    /// Sends what is waiting and returns everything that has arrived.
    pub fn dispatch(&mut self) -> Vec<ClientEvent> {
        let Some(link) = &mut self.link else {
            return Vec::new();
        };
        link.flush();
        let mut lines = Vec::new();
        let there = link.receive(usize::MAX, &mut lines);
        link.watch(&self.epoll, 0);
        let mut events: Vec<_> = lines.into_iter().map(ClientEvent::Line).collect();
        if !there {
            // Closing the socket also takes it out of the descriptor, which is never readable again.
            self.link = None;
            events.push(ClientEvent::Gone);
        }
        events
    }

    /// Sends a line. Does nothing if the compositor has gone, which [`Client::dispatch`] reports.
    pub fn send(&mut self, line: &ToCompositor) {
        if let Some(link) = &mut self.link {
            link.send(line);
            link.watch(&self.epoll, 0);
        }
    }

    /// Asks a question and returns its number. The answer is a [`ToProgram::Done`] with the same one.
    ///
    /// ```no_run
    /// # fn keep(client: &mut doma_desktop::Client) {
    /// let number = client.ask(|request| doma_desktop::ToCompositor::KeepDisplays { request });
    /// # }
    /// ```
    pub fn ask(&mut self, question: impl FnOnce(u64) -> ToCompositor) -> u64 {
        self.last += 1;
        self.send(&question(self.last));
        self.last
    }

    /// The same with an open file that travels in the same message, see [`crate::sight`].
    pub(crate) fn ask_with(
        &mut self,
        beside: OwnedFd,
        question: impl FnOnce(u64) -> ToCompositor,
    ) -> io::Result<u64> {
        self.last += 1;
        let gone = || io::Error::from(io::ErrorKind::NotConnected);
        let link = self.link.as_mut().ok_or_else(gone)?;
        link.send_with(&question(self.last), beside)?;
        Ok(self.last)
    }

    /// Answers a question: `Ok(())`, `Ok` with a result such as [`Counts`](crate::Counts), or why not.
    pub fn answer(&mut self, request: u64, answer: Result<impl Serialize, Refusal>) {
        self.send(&ToCompositor::Done(Done::new(request, answer)));
    }

    /// Whether the compositor is still there, as far as [`Client::dispatch`] has seen.
    pub fn is_connected(&self) -> bool {
        self.link.is_some()
    }
}

/// Readable when [`Client::dispatch`] has something to do.
impl AsFd for Client {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}

/// Where the compositor listens, from the two variables. `None` on another desktop.
fn find(
    foreign: Option<OsString>,
    runtime_folder: Option<OsString>,
) -> Result<Option<PathBuf>, ConnectError> {
    if foreign.is_some_and(|value| value == "1") {
        return Ok(None);
    }
    let folder = runtime_folder
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute());
    let folder = folder.ok_or(ConnectError::NoRuntimeFolder)?;
    Ok(Some(folder.join("doma/desktop.sock")))
}

/// The standard library would wait if too many others are in line already.
fn open(path: &Path) -> io::Result<UnixStream> {
    let socket = rustix::net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?;
    rustix::net::connect(&socket, &SocketAddrUnix::new(path)?)?;
    Ok(socket.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_word_lets_a_program_run_on_another_desktop() {
        let find = |foreign: Option<&str>, folder: Option<&str>| {
            find(foreign.map(Into::into), folder.map(Into::into))
        };
        let socket = PathBuf::from("/run/user/1000/doma/desktop.sock");
        for foreign in [None, Some(""), Some("0")] {
            assert_eq!(
                find(foreign, Some("/run/user/1000")).unwrap(),
                Some(socket.clone())
            );
        }
        assert_eq!(find(Some("1"), Some("/run/user/1000")).unwrap(), None);
        assert_eq!(find(Some("1"), None).unwrap(), None);
        for folder in [None, Some(""), Some("run")] {
            let error = find(None, folder).unwrap_err();
            assert_eq!(error.code(), code::UNAVAILABLE);
        }
    }
}
