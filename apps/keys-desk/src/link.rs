//! The connection to the service, `/run/doma-keys/owner`. It brings the lists, and takes along what the service can't get at, because it is
//! another user: the session bus, on which apps ask for their passwords, and the files of oo7.
//!
//! If the service is replaced, a new connection follows, with the same things once more. If there is none, this waits until root puts a socket
//! there, and nothing asks again and again.

use crate::Msg;
use doma_keys::window::{APP, Place};
use doma_keys::{Client, Id, Request, door};
use doma_toolkit::{Cx, Sender};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::io::Errno;
use std::ffi::{CStr, OsString};
use std::fs::{self, File};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Files that the service takes along with one message, but for the two connections to the bus.
const FILES: usize = 14;
const SOCKET: &[u8] = b"owner";
/// Without any news about its socket, a service that has just stopped is there again after one of these. In seconds.
const TRIES: [u64; 5] = [1, 2, 4, 8, 16];

#[derive(Clone)]
pub struct Link {
    /// `None` on a screen that has no Doma Keys.
    socket: Option<Arc<Path>>,
}

impl Link {
    pub fn of_this_computer() -> Link {
        Link::at(door::folder().map(|folder| folder.join("owner")))
    }

    pub fn at(socket: Option<PathBuf>) -> Link {
        Link {
            socket: socket.map(Into::into),
        }
    }

    /// Hears the service from now on, as long as this program runs.
    pub fn listen(&self, to: Sender<Msg>) {
        let Some(socket) = self.socket.clone() else {
            return tracing::warn!("On this screen, there is no Doma Keys.");
        };
        let started = std::thread::Builder::new()
            .name("keys".into())
            .spawn(move || {
                let mut tries = TRIES.iter();
                loop {
                    // Before looking, so that nothing gets lost between the two.
                    let news = News::of(&socket);
                    if hear(&socket, &to) {
                        tries = TRIES.iter();
                        continue;
                    }
                    let patience = tries.next().map(|seconds| Duration::from_secs(*seconds));
                    match news.and_then(|news| news.wait(patience)) {
                        Ok(true) => tries = TRIES.iter(),
                        Ok(false) => {}
                        Err(why) => {
                            return tracing::warn!(
                                "Doma Keys isn't there, and nobody says when it comes: {why}"
                            );
                        }
                    }
                }
            });
        if let Err(why) = started {
            tracing::warn!("Nothing of Doma Keys shows on the desktop: {why}");
        }
    }

    /// Says which row was clicked. `None` if the list was closed.
    pub fn chosen(&self, offer: u64, row: Option<usize>) {
        let Some(socket) = &self.socket else { return };
        let said =
            Client::at(socket).and_then(|mut keys| keys.ask(&Request::Chosen { offer, row }));
        if let Err(why) = said {
            tracing::warn!("Doma Keys didn't hear what was clicked: {why}");
        }
    }

    /// Opens the window. The session starts it, as every part of Doma.
    pub fn open(&self, id: Option<Id>, cx: &mut Cx<Msg>) {
        cx.spawn(async move {
            let place = id.map(Place::entry).unwrap_or_default();
            let words = place.arguments();
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let opened: zbus::Result<u32> = async {
                let bus = zbus::Connection::session().await?;
                let session = doma_bus::SessionProxy::new(&bus).await?;
                session.open(APP, &words, "").await
            }
            .await;
            if let Err(why) = opened {
                tracing::warn!("The window of Doma Keys can't be opened: {why}");
            }
            Msg::Said
        });
    }
}

/// Until the service hangs up. `false` if it was never there.
fn hear(socket: &Path, to: &Sender<Msg>) -> bool {
    let keys = match Client::at(socket) {
        Ok(keys) => keys,
        Err(why) => {
            tracing::debug!("{why}");
            return false;
        }
    };
    // Two of them: one for the passwords of apps, and one for what the session says.
    let buses: Vec<UnixStream> = [bus(), bus()].into_iter().flatten().collect();
    if buses.is_empty() {
        tracing::warn!("There is no session bus, so apps don't get their passwords.");
    }
    let old = old_files();
    let along: Vec<BorrowedFd<'_>> = buses
        .iter()
        .map(AsFd::as_fd)
        .chain(old.iter().map(AsFd::as_fd))
        .collect();
    let events = match keys.be_the_desk(&along) {
        Ok(events) => events,
        Err(why) => {
            tracing::warn!("Doma Keys doesn't take this for the desktop: {why}");
            return false;
        }
    };
    drop((buses, old));
    for event in events {
        to.send(Msg::Keys(event));
    }
    to.send(Msg::Gone);
    true
}

/// A connection to the session bus on which nobody has said anything yet. Whoever gets it speaks for the owner there.
fn bus() -> Option<UnixStream> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok()?;
    let mut parts = address.split([';', ',']);
    let path = parts.find_map(|part| part.strip_prefix("unix:path="))?;
    let bus = UnixStream::connect(path);
    bus.inspect_err(|why| tracing::warn!("The session bus doesn't answer: {why}"))
        .ok()
}

/// `~/.local/share/keyrings/v1`, where oo7 has the passwords of apps.
fn old_files() -> Vec<File> {
    let named = |name| std::env::var_os(name).map(PathBuf::from);
    let data = named("XDG_DATA_HOME").filter(|folder| folder.is_absolute());
    let data = data.or_else(|| Some(named("HOME")?.join(".local/share")));
    let Some(data) = data else { return Vec::new() };
    files_in(&data.join("keyrings/v1"))
}

fn files_in(folder: &Path) -> Vec<File> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<PathBuf> = files
        .filter(|file| file.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "keyring"))
        .collect();
    files.sort();
    let files = files.into_iter().take(FILES);
    files.filter_map(|path| File::open(path).ok()).collect()
}

/// Tells when somebody puts a socket there. The kernel says that, and nothing looks for it.
struct News {
    from: OwnedFd,
    /// The folder of the socket. Everything else around it is nobody's business here.
    folder: OsString,
}

impl News {
    fn of(socket: &Path) -> io::Result<News> {
        let from = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        let what =
            WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::ATTRIB | WatchFlags::ONLYDIR;
        let folder = socket.parent().unwrap_or(socket);
        // The one around it first, because it may come between the two.
        let around = folder.parent().unwrap_or(folder);
        let watched =
            [around, folder].map(|folder| inotify::add_watch(&from, folder, what).is_ok());
        if !watched.contains(&true) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let folder = folder.file_name().unwrap_or_default().to_owned();
        Ok(News { from, folder })
    }

    /// `false` if nothing has happened in this time.
    fn wait(&self, patience: Option<Duration>) -> io::Result<bool> {
        let end = patience.map(|patience| Instant::now() + patience);
        loop {
            let left = end.map(|end| {
                let left = end.saturating_duration_since(Instant::now());
                Timespec::try_from(left).unwrap_or_default()
            });
            match poll(&mut [PollFd::new(&self.from, PollFlags::IN)], left.as_ref()) {
                Ok(0) => return Ok(false),
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(why) => return Err(why.into()),
            }
            let mut space = [MaybeUninit::uninit(); 4096];
            let mut events = inotify::Reader::new(&self.from, &mut space);
            while let Ok(event) = events.next() {
                let name = event.file_name().map(CStr::to_bytes).unwrap_or_default();
                if name == self.folder.as_encoded_bytes() || name == SOCKET {
                    return Ok(true);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_oo7_go_along() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["login.keyring", "default.keyring", "note.txt"] {
            fs::write(folder.path().join(name), "x").unwrap();
        }
        fs::create_dir(folder.path().join("folder.keyring")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", folder.path().join("link.keyring")).unwrap();
        assert_eq!(files_in(folder.path()).len(), 2);
        assert!(files_in(&folder.path().join("nothing")).is_empty());
    }

    /// Without asking again and again.
    #[test]
    fn it_hears_when_the_socket_comes() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("doma-keys");
        let socket = place.join("owner");
        let soon = Some(Duration::from_millis(20));
        let news = News::of(&socket).unwrap();
        fs::create_dir(folder.path().join("other")).unwrap();
        assert!(!news.wait(soon).unwrap());
        fs::create_dir(&place).unwrap();
        assert!(news.wait(None).unwrap());
        let news = News::of(&socket).unwrap();
        fs::write(&socket, "").unwrap();
        assert!(news.wait(None).unwrap());
        assert!(!news.wait(soon).unwrap());
        assert!(News::of(Path::new("/nowhere/at/all")).is_err());
    }
}
