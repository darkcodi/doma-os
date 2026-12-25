//! Watching a screen live, from a window elsewhere: `doma/watch.sock`.
//!
//! A watcher sees what a person in front of the screen would see, the pointer included, and changes nothing. Whoever wants to
//! take over does that on the socket for `doma screen`.
//!
//! One JSON object per line in both directions, [`ToWatcher`] and [`FromWatcher`]. Pictures don't travel on the socket. With
//! every [`ToWatcher::Display`] comes a descriptor (`SCM_RIGHTS`) of memory that holds the picture of this display:
//! `width × height` pixels of 4 bytes, red, green, blue and one that means nothing, row by row and upright. The memory never
//! changes its size, so it can be mapped.
//!
//! ```text
//! screen                                                watcher
//!   {"type":"display","name":"HEADLESS-1",…}  + memory ──►
//!   {"type":"picture","display":"HEADLESS-1","frame":41} ─►  copies the picture, or shows it
//!   ◄── {"type":"next","display":"HEADLESS-1"}               is done with it
//!   … nothing, until something looks different …
//!   {"type":"picture","display":"HEADLESS-1","frame":42} ─►
//! ```
//!
//! The memory isn't touched between a `picture` and the `next` for it, so a watcher never sees half of one. One that is slow
//! misses pictures and never the last one. While nothing changes and while nobody watches, there is nothing to do.

use std::{
    collections::BTreeMap,
    fs::{self, File, Permissions},
    io::{self, IoSlice, Read},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::{
            fs::{DirBuilderExt, FileExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
};

use doma_screens::protocol::Display;
use rustix::{
    fs::{MemfdFlags, SealFlags},
    net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags},
};
use serde::{Deserialize, Serialize};
use smithay::{
    output::Output,
    reexports::calloop::{Interest, Mode, PostAction, RegistrationToken, generic::Generic},
};

use crate::{
    options::Listen,
    sockets::{SocketError, runtime_folder},
    state::State,
};

pub const VERSION: u32 = 1;

/// Watchers at the same time.
const MOST: usize = 8;
/// A line of a watcher is shorter than this.
const LONGEST_LINE: usize = 4096;

/// Lines to whoever watches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum ToWatcher {
    /// The first line.
    Welcome { version: u32 },
    /// A display is new or different. Comes with the memory for its pictures, in place of the one before.
    Display {
        display: Display,
        /// Of the picture, in pixels. The other way round than the display's own if that is turned.
        width: u32,
        height: u32,
    },
    /// The memory holds a new picture. Nothing more comes for this display before a [`FromWatcher::Next`].
    Picture { display: String, frame: u64 },
    /// The display is gone, and its memory is of no use any more.
    Gone { display: String },
    /// Who is in charge, for showing it.
    State(Status),
}

/// Lines from whoever watches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum FromWatcher {
    /// Done with the last picture of this display.
    Next { display: String },
    /// A line from a newer watcher.
    #[serde(other)]
    Unknown,
}

/// Who may do what on this screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Status {
    /// Input of agents is refused until the screen is handed back.
    pub taken: bool,
    /// Input is refused until the screen is resumed.
    pub paused: bool,
    /// The lock screen or the greeter is over everything.
    pub covered: bool,
}

/// The memory for one display.
struct Canvas {
    memory: File,
    display: Display,
    /// The number of the last picture in it, as [`crate::displays::Displays::sequence`] counts them.
    holds: Option<u64>,
    /// The watcher is done with it.
    free: bool,
}

struct Watcher {
    stream: UnixStream,
    received: Vec<u8>,
    canvases: BTreeMap<String, Canvas>,
    told: Option<Status>,
    source: Option<RegistrationToken>,
}

/// Everybody who watches.
#[derive(Default)]
pub(super) struct Watchers {
    all: BTreeMap<u64, Watcher>,
    last: u64,
    /// Removed at the end.
    path: Option<PathBuf>,
}

/// Makes the folder for a socket if it isn't there. Only the owner gets in.
pub(super) fn folder_for(path: &Path) -> Result<PathBuf, SocketError> {
    let path = match path.is_absolute() {
        true => path.to_owned(),
        false => runtime_folder()?.join(path),
    };
    if let Some(folder) = path.parent()
        && !folder.exists()
    {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(folder)
            .map_err(|source| SocketError::Make {
                path: path.clone(),
                source,
            })?;
    }
    Ok(path)
}

/// Opens the socket. It appears in its place once only the owner can connect to it: whoever connects needs the right to write
/// to the file, and the kernel sees to that.
fn bind(path: &Path) -> io::Result<UnixListener> {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    let _ = fs::remove_file(&new);
    let listener = UnixListener::bind(&new)?;
    fs::set_permissions(&new, Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    fs::rename(&new, path)?;
    Ok(listener)
}

impl Watchers {
    /// Lets watchers connect. Nothing else depends on it, so a failure is only written down.
    pub fn listen(state: &mut State, listen: Listen) -> Watchers {
        let mut watchers = Watchers::default();
        let opened = match listen {
            Listen::Off => return watchers,
            Listen::Given(socket) => {
                let listener = UnixListener::from(socket);
                listener
                    .set_nonblocking(true)
                    .map(|()| listener)
                    .map_err(|error| error.to_string())
            }
            Listen::At(_) | Listen::Free => {
                let name = match listen {
                    Listen::At(path) => path,
                    _ => PathBuf::from("doma/watch.sock"),
                };
                folder_for(&name)
                    .map_err(|error| error.to_string())
                    .and_then(|path| {
                        let listener = bind(&path).map_err(|error| error.to_string())?;
                        watchers.path = Some(path);
                        Ok(listener)
                    })
            }
        };
        let watched = opened.and_then(|listener| {
            let source = Generic::new(listener, Interest::READ, Mode::Level);
            state
                .loop_handle
                .insert_source(source, |_, listener, state| {
                    while let Ok((stream, _)) = listener.accept() {
                        add(state, stream);
                    }
                    Ok(PostAction::Continue)
                })
                .map_err(|error| error.to_string())
        });
        match watched {
            Ok(token) => state.listeners.push(token),
            Err(error) => tracing::warn!("Nobody can watch this screen live: {error}"),
        }
        watchers
    }

    /// Draws for everybody who is waiting for something new. Part of the end of a turn.
    pub fn show(&mut self, state: &mut State, status: Status) {
        if self.all.is_empty() {
            return;
        }
        // Between a change and its picture, there is nothing worth showing.
        let outputs: Vec<(Output, Display)> = state
            .displays
            .outputs()
            .map(|output| (output.clone(), crate::displays::describe(output)))
            .collect();
        let frame = state.stats.frames;
        let gone: Vec<u64> = self
            .all
            .iter_mut()
            .filter_map(|(id, watcher)| {
                let shown = watcher.show(state, &outputs, frame, status);
                shown.is_err().then_some(*id)
            })
            .collect();
        for id in gone {
            self.remove(state, id);
        }
    }

    fn remove(&mut self, state: &State, id: u64) {
        if let Some(token) = self.all.remove(&id).and_then(|watcher| watcher.source) {
            state.loop_handle.remove(token);
        }
    }
}

impl Drop for Watchers {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

fn watchers(state: &mut State) -> Option<&mut Watchers> {
    Some(&mut state.screen.served.as_mut()?.watchers)
}

fn add(state: &mut State, stream: UnixStream) {
    let ours = stream
        .set_nonblocking(true)
        .and_then(|()| stream.try_clone());
    let (Ok(ours), Some(all)) = (ours, watchers(state)) else {
        return;
    };
    if all.all.len() >= MOST {
        return;
    }
    all.last += 1;
    let id = all.last;
    let watcher = Watcher {
        stream: ours,
        received: Vec::new(),
        canvases: BTreeMap::new(),
        told: None,
        source: None,
    };
    if watcher
        .send(&ToWatcher::Welcome { version: VERSION }, None)
        .is_err()
    {
        return;
    }
    all.all.insert(id, watcher);
    let source = Generic::new(stream, Interest::READ, Mode::Level);
    let inserted = state.loop_handle.insert_source(source, move |_, _, state| {
        let there = watchers(state)
            .and_then(|all| all.all.get_mut(&id))
            .is_some_and(|watcher| watcher.hear().is_ok());
        if there {
            return Ok(PostAction::Continue);
        }
        if let Some(all) = watchers(state) {
            all.all.remove(&id);
        }
        Ok(PostAction::Remove)
    });
    if let Some(all) = watchers(state) {
        match inserted {
            Ok(token) => {
                if let Some(watcher) = all.all.get_mut(&id) {
                    watcher.source = Some(token);
                }
            }
            Err(error) => {
                tracing::warn!("A watcher can't be heard: {error}");
                all.all.remove(&id);
            }
        }
    }
}

impl Watcher {
    /// Sends one line. Lines are short and there are never many, so a socket without room means that nobody reads.
    fn send(&self, line: &ToWatcher, memory: Option<BorrowedFd<'_>>) -> io::Result<()> {
        let mut text = serde_json::to_vec(line)?;
        text.push(b'\n');
        let descriptors = memory.map(|memory| [memory]);
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut along = SendAncillaryBuffer::new(&mut space);
        if let Some(descriptors) = &descriptors {
            along.push(SendAncillaryMessage::ScmRights(descriptors));
        }
        let sent = rustix::net::sendmsg(
            &self.stream,
            &[IoSlice::new(&text)],
            &mut along,
            SendFlags::NOSIGNAL | SendFlags::DONTWAIT,
        )?;
        match sent == text.len() {
            true => Ok(()),
            false => Err(io::ErrorKind::WriteZero.into()),
        }
    }

    /// Reads what it has to say. An error means that it is gone, or talks nonsense.
    fn hear(&mut self) -> io::Result<()> {
        let mut chunk = [0; 1024];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.received.extend_from_slice(&chunk[..n]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(error),
            }
            while let Some(end) = self.received.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.received.drain(..=end).collect();
                if let FromWatcher::Next { display } = serde_json::from_slice(&line)?
                    && let Some(canvas) = self.canvases.get_mut(&display)
                {
                    canvas.free = true;
                }
            }
            if self.received.len() > LONGEST_LINE {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
    }

    fn show(
        &mut self,
        state: &mut State,
        outputs: &[(Output, Display)],
        frame: u64,
        status: Status,
    ) -> io::Result<()> {
        if self.told != Some(status) {
            self.send(&ToWatcher::State(status), None)?;
            self.told = Some(status);
        }
        let gone: Vec<String> = self
            .canvases
            .keys()
            .filter(|name| !outputs.iter().any(|(_, display)| display.name == **name))
            .cloned()
            .collect();
        for display in gone {
            self.canvases.remove(&display);
            self.send(&ToWatcher::Gone { display }, None)?;
        }
        for (output, display) in outputs {
            let now = state.displays.sequence(output);
            let known = self
                .canvases
                .get(&display.name)
                .filter(|canvas| canvas.display == *display);
            if known.is_some_and(|canvas| !canvas.free || canvas.holds == Some(now)) {
                continue;
            }
            let picture = state
                .view_of_display(&display.name, true)
                .and_then(|view| state.picture(&view));
            let picture = match picture {
                Ok(picture) => picture,
                Err(error) => {
                    tracing::warn!("A watcher misses a picture: {error}");
                    continue;
                }
            };
            if known.is_none() {
                let memory = memory(picture.pixels.len())?;
                let line = ToWatcher::Display {
                    display: display.clone(),
                    width: picture.width,
                    height: picture.height,
                };
                self.send(&line, Some(memory.as_fd()))?;
                let canvas = Canvas {
                    memory: File::from(memory),
                    display: display.clone(),
                    holds: None,
                    free: true,
                };
                self.canvases.insert(display.name.clone(), canvas);
            }
            if let Some(canvas) = self.canvases.get_mut(&display.name) {
                canvas.memory.write_all_at(&picture.pixels, 0)?;
                (canvas.holds, canvas.free) = (Some(now), false);
            }
            let display = display.name.clone();
            self.send(&ToWatcher::Picture { display, frame }, None)?;
        }
        Ok(())
    }
}

/// Memory of this size, for good. Otherwise the watcher could shrink it, or we under its feet.
fn memory(size: usize) -> io::Result<OwnedFd> {
    let memory = rustix::fs::memfd_create(
        "doma-watch",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?;
    rustix::fs::ftruncate(&memory, size as u64)?;
    rustix::fs::fcntl_add_seals(
        &memory,
        SealFlags::SHRINK | SealFlags::GROW | SealFlags::SEAL,
    )?;
    Ok(memory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owner_can_connect() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder_for(&folder.path().join("doma/watch.sock")).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder.path().join("doma")), 0o700);
        let _listener = bind(&path).unwrap();
        assert_eq!(mode(&path), 0o600);
        // A dead one is replaced.
        let _again = bind(&path).unwrap();
        assert!(UnixStream::connect(&path).is_ok());
    }

    #[test]
    fn lines_look_as_they_are_described() {
        let line = |line: &ToWatcher| serde_json::to_string(line).unwrap();
        let status = Status {
            taken: true,
            ..Status::default()
        };
        assert_eq!(
            line(&ToWatcher::State(status)),
            r#"{"type":"state","taken":true,"paused":false,"covered":false}"#
        );
        assert_eq!(
            line(&ToWatcher::Picture {
                display: "A".into(),
                frame: 41
            }),
            r#"{"type":"picture","display":"A","frame":41}"#
        );
        let heard: FromWatcher = serde_json::from_str(r#"{"type":"dance","with":"me"}"#).unwrap();
        assert_eq!(heard, FromWatcher::Unknown);
    }

    #[test]
    fn the_memory_of_a_picture_keeps_its_size() {
        let memory = memory(64).unwrap();
        assert!(rustix::fs::ftruncate(&memory, 32).is_err());
        assert!(rustix::fs::ftruncate(&memory, 128).is_err());
        File::from(memory).write_all_at(&[1; 64], 0).unwrap();
    }
}
