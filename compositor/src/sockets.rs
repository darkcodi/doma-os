//! The sockets programs connect to: made here, or handed over by the session manager.
//!
//! The session manager owns the sockets of a real session, so that a new compositor can take over without any app seeing them
//! disappear. It passes the listening descriptors as arguments. Without them, the compositor makes its own and removes them
//! again when it stops. A socket that was handed over is never removed.

use std::{
    cell::Cell,
    ffi::OsString,
    io,
    os::{
        fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
        unix::net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use smithay::reexports::{
    calloop::{
        Interest, Mode, PostAction, RegistrationToken,
        generic::Generic,
        timer::{TimeoutAction, Timer},
    },
    rustix,
    wayland_server::{BindError, ListeningSocket},
};

use crate::{options::Listen, state::State};

#[derive(Debug, thiserror::Error)]
pub enum SocketError {
    #[error(
        "XDG_RUNTIME_DIR isn't set, so there is no place for a socket. Start Doma from a login session, or set it."
    )]
    NoRuntimeFolder,
    #[error(
        "The socket {0} is in use by another compositor. Stop that one, or choose another name."
    )]
    InUse(PathBuf),
    #[error("The socket {path} can't be made: {source}. Check who owns the folder.")]
    Make { path: PathBuf, source: io::Error },
    #[error(
        "Descriptor {0} isn't a listening Unix socket. The session manager has to pass one that is."
    )]
    NotASocket(RawFd),
    #[error("Descriptor {0} can't be written to. The session manager has to pass one that can.")]
    NotWritable(RawFd),
    #[error("The socket can't be watched: {0}")]
    Watch(String),
}

enum Kind {
    Given(UnixListener),
    /// Removes the socket and its lock file when it is dropped.
    Own(ListeningSocket),
}

/// A socket somebody can connect to.
pub struct Socket {
    kind: Kind,
    path: Option<PathBuf>,
}

impl AsFd for Socket {
    fn as_fd(&self) -> BorrowedFd<'_> {
        match &self.kind {
            Kind::Given(listener) => listener.as_fd(),
            Kind::Own(socket) => socket.as_fd(),
        }
    }
}

impl Socket {
    /// Opens what the options ask for. `default` is the path that [`Listen::Free`] means. `None` stands for the first free
    /// `wayland-doma-N`. Returns `None` for [`Listen::Off`].
    pub fn open(listen: Listen, default: Option<&Path>) -> Result<Option<Socket>, SocketError> {
        let own = |socket: ListeningSocket, path: PathBuf| {
            Ok(Some(Socket {
                kind: Kind::Own(socket),
                path: Some(path),
            }))
        };
        match (listen, default) {
            (Listen::Off, _) => Ok(None),
            (Listen::Given(descriptor), _) => {
                let listener = UnixListener::from(descriptor);
                // It should be like that already. The flag belongs to everybody who has this socket, so it isn't touched
                // without need. Waiting for a connection would stop everything else.
                let flags = rustix::fs::fcntl_getfl(&listener)
                    .map_err(|error| SocketError::Watch(error.to_string()))?;
                if !flags.contains(rustix::fs::OFlags::NONBLOCK) {
                    listener
                        .set_nonblocking(true)
                        .map_err(|error| SocketError::Watch(error.to_string()))?;
                }
                let path = listener
                    .local_addr()
                    .ok()
                    .and_then(|address| address.as_pathname().map(Path::to_owned));
                Ok(Some(Socket {
                    kind: Kind::Given(listener),
                    path,
                }))
            }
            (Listen::At(path), _) => {
                let path = if path.is_absolute() {
                    path
                } else {
                    runtime_folder()?.join(path)
                };
                own(bind(&path)?, path)
            }
            (Listen::Free, Some(path)) => {
                let path = runtime_folder()?.join(path);
                own(bind(&path)?, path)
            }
            (Listen::Free, None) => {
                let folder = runtime_folder()?;
                for number in 0..32 {
                    let path = folder.join(format!("wayland-doma-{number}"));
                    match bind(&path) {
                        Err(SocketError::InUse(_)) => continue,
                        Err(error) => return Err(error),
                        Ok(socket) => return own(socket, path),
                    }
                }
                Err(SocketError::InUse(folder.join("wayland-doma-31")))
            }
        }
    }

    /// Where it is, if it has a place in the file system.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// What `WAYLAND_DISPLAY` has to be for it: the bare name in the runtime folder, and the whole path elsewhere.
    pub fn name(&self) -> Option<OsString> {
        let path = self.path.as_deref()?;
        if let (Some(parent), Ok(folder)) = (path.parent(), runtime_folder())
            && parent == folder
        {
            return path.file_name().map(OsString::from);
        }
        Some(path.as_os_str().to_owned())
    }

    fn accept(&self) -> io::Result<Option<UnixStream>> {
        match &self.kind {
            Kind::Own(socket) => socket.accept(),
            Kind::Given(listener) => match listener.accept() {
                Ok((stream, _)) => Ok(Some(stream)),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
                Err(error) => Err(error),
            },
        }
    }

    /// Calls `connected` with every new connection from now on. The socket is closed when the compositor stops.
    pub fn watch(
        self,
        state: &mut State,
        mut connected: impl FnMut(&mut State, UnixStream) + 'static,
    ) -> Result<(), SocketError> {
        let own = Rc::new(Cell::new(None));
        let token = own.clone();
        let source = Generic::new(self, Interest::READ, Mode::Level);
        let inserted = state
            .loop_handle
            .insert_source(source, move |_, socket, state| {
                loop {
                    match socket.accept() {
                        Ok(Some(stream)) => connected(state, stream),
                        Ok(None) => return Ok(PostAction::Continue),
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted
                            ) => {}
                        Err(error) => {
                            // Out of descriptors, usually. The connection stays in line, so looking again at once would keep
                            // the processor busy for nothing.
                            tracing::warn!("A program can't connect: {error}. Trying again soon.");
                            return Ok(pause(state, token.clone()));
                        }
                    }
                }
            })
            .map_err(|error| SocketError::Watch(error.to_string()))?;
        own.set(Some(inserted));
        state.listeners.push(inserted);
        Ok(())
    }
}

/// Stops looking at a socket for a second.
fn pause(state: &mut State, token: Rc<Cell<Option<RegistrationToken>>>) -> PostAction {
    let timer = Timer::from_duration(Duration::from_secs(1));
    let armed = state.loop_handle.insert_source(timer, move |_, _, state| {
        if let Some(token) = token.get()
            && let Err(error) = state.loop_handle.enable(&token)
        {
            tracing::error!("Programs can't connect any more: {error}");
        }
        TimeoutAction::Drop
    });
    match armed {
        Ok(_) => PostAction::Disable,
        Err(_) => PostAction::Continue,
    }
}

pub(crate) fn runtime_folder() -> Result<PathBuf, SocketError> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or(SocketError::NoRuntimeFolder)
}

fn bind(path: &Path) -> Result<ListeningSocket, SocketError> {
    if let Some(folder) = path.parent()
        && !folder.exists()
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(folder)
            .map_err(|source| SocketError::Make {
                path: path.to_owned(),
                source,
            })?;
    }
    ListeningSocket::bind_absolute(path.to_owned()).map_err(|error| match error {
        BindError::RuntimeDirNotSet => SocketError::NoRuntimeFolder,
        BindError::AlreadyInUse => SocketError::InUse(path.to_owned()),
        BindError::PermissionDenied => SocketError::Make {
            path: path.to_owned(),
            source: io::ErrorKind::PermissionDenied.into(),
        },
        BindError::Io(source) => SocketError::Make {
            path: path.to_owned(),
            source,
        },
    })
}

/// Takes over a listening socket that whoever started this program passed as a number.
pub fn take(number: RawFd) -> Result<OwnedFd, SocketError> {
    let descriptor = take_open(number)?;
    // A number that is something else stays open. Closing it would only make the next error harder to understand.
    match rustix::net::sockopt::socket_acceptconn(&descriptor) {
        Ok(true) => Ok(descriptor),
        _ => {
            std::mem::forget(descriptor);
            Err(SocketError::NotASocket(number))
        }
    }
}

/// The same for something that is written to, such as a pipe.
pub fn take_writer(number: RawFd) -> Result<OwnedFd, SocketError> {
    let descriptor = take_open(number).map_err(|_| SocketError::NotWritable(number))?;
    match rustix::fs::fcntl_getfl(&descriptor) {
        Ok(flags) if flags.intersects(rustix::fs::OFlags::WRONLY | rustix::fs::OFlags::RDWR) => {
            Ok(descriptor)
        }
        _ => {
            std::mem::forget(descriptor);
            Err(SocketError::NotWritable(number))
        }
    }
}

fn take_open(number: RawFd) -> Result<OwnedFd, SocketError> {
    use rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};
    if number <= 2 {
        return Err(SocketError::NotASocket(number));
    }
    // SAFETY: only borrowed to ask whether it is open. If it isn't, the kernel says so.
    let borrowed = unsafe { BorrowedFd::borrow_raw(number) };
    fcntl_getfd(borrowed).map_err(|_| SocketError::NotASocket(number))?;
    // Programs started from here must not get it as well.
    fcntl_setfd(borrowed, FdFlags::CLOEXEC).map_err(|_| SocketError::NotASocket(number))?;
    // SAFETY: it is open, as just checked, and was passed to this program for this purpose. `main` calls this once per
    // argument, before anything else opens a descriptor, so nobody else owns the number.
    Ok(unsafe { OwnedFd::from_raw_fd(number) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::IntoRawFd;

    #[test]
    fn only_listening_sockets_are_taken() {
        assert!(matches!(take(0), Err(SocketError::NotASocket(0))));
        assert!(matches!(take(-1), Err(SocketError::NotASocket(-1))));
        let file = std::fs::File::open("/dev/null").unwrap().into_raw_fd();
        assert!(matches!(take(file), Err(SocketError::NotASocket(_))));
        let (one, _two) = UnixStream::pair().unwrap();
        assert!(matches!(
            take(one.into_raw_fd()),
            Err(SocketError::NotASocket(_))
        ));
    }

    #[test]
    fn a_listening_socket_is_taken_and_kept() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("wayland-test");
        let number = UnixListener::bind(&path).unwrap().into_raw_fd();
        let socket = Socket::open(Listen::Given(take(number).unwrap()), None)
            .unwrap()
            .unwrap();
        assert_eq!(socket.path(), Some(path.as_path()));
        assert!(socket.accept().unwrap().is_none(), "must not block");
        let _client = UnixStream::connect(&path).unwrap();
        assert!(socket.accept().unwrap().is_some());
        drop(socket);
        assert!(path.exists(), "it belongs to the session manager");
    }

    #[test]
    fn an_own_socket_goes_with_the_compositor() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("deep/wayland-test");
        let socket = Socket::open(Listen::At(path.clone()), None)
            .unwrap()
            .unwrap();
        assert!(path.exists());
        assert!(matches!(
            Socket::open(Listen::At(path.clone()), None),
            Err(SocketError::InUse(_))
        ));
        drop(socket);
        assert!(!path.exists());
    }
}
