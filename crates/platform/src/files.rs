//! Waits for files to change, without looking at them again and again.

use rustix::fs::inotify::{self, CreateFlags, Reader, WatchFlags};
use rustix::io::Errno;
use std::ffi::OsString;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use tokio::io::unix::AsyncFd;

/// Something new under a name: created, moved here, taken away, or a link that points elsewhere now.
pub(crate) const NAMES: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::DELETE)
    .union(WatchFlags::CLOSE_WRITE);

/// Something that wasn't there before. For the folder above, where others may write all the time.
pub(crate) const ARRIVALS: WatchFlags = WatchFlags::CREATE.union(WatchFlags::MOVED_TO);

/// Watches some files and folders.
#[derive(Debug)]
pub(crate) struct Files {
    inotify: AsyncFd<OwnedFd>,
}

/// One change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub watch: i32,
    /// The name in the folder, if a folder is being watched.
    pub name: Option<OsString>,
}

impl Files {
    pub fn new() -> io::Result<Files> {
        let inotify = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        // SAFETY: `OwnedFd` always gives the same descriptor and keeps it open until `AsyncFd` has let go of it.
        let inotify = unsafe { AsyncFd::register(inotify) }?;
        Ok(Files { inotify })
    }

    pub fn watch(&self, path: &Path, what: WatchFlags) -> io::Result<i32> {
        Ok(inotify::add_watch(self.inotify.get_ref(), path, what)?)
    }

    /// Waits until something has changed, and returns all that has.
    pub async fn changed(&self) -> io::Result<Vec<Change>> {
        loop {
            let mut ready = self.inotify.readable().await?;
            let mut changes = Vec::new();
            let mut buffer = [MaybeUninit::uninit(); 4096];
            let mut reader = Reader::new(self.inotify.get_ref(), &mut buffer);
            loop {
                match reader.next() {
                    Ok(event) => changes.push(Change {
                        watch: event.wd(),
                        name: event
                            .file_name()
                            .map(|name| OsString::from_vec(name.to_bytes().to_vec())),
                    }),
                    Err(Errno::AGAIN) => {
                        ready.clear_ready();
                        break;
                    }
                    Err(Errno::INTR) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            if !changes.is_empty() {
                return Ok(changes);
            }
        }
    }
}
