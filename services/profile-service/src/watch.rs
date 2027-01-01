//! Edits by hand. The kernel says when a file of the profile changes, so nothing here ever looks by itself.

use crate::error::{Failure, Result};
use crate::layers;
use crate::service::{News, Service};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, Reader, WatchFlags};
use rustix::io::Errno;
use std::collections::BTreeSet;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::time::{Instant, sleep, timeout_at};

/// An editor saves in several steps. Doma looks once this much time has passed without another one.
const QUIET: Duration = Duration::from_millis(50);
/// But it doesn't wait forever for a program that never stops writing.
const PATIENCE: Duration = Duration::from_secs(1);

/// The folders whose files decide what the profile says. Editors replace files, so the folders are watched and not the
/// files in them.
fn folders(service: &Service) -> BTreeSet<PathBuf> {
    let root = &service.places.active();
    let mut folders = BTreeSet::new();
    if !root.is_dir() {
        // Somebody may put a profile here, for example with `git clone`.
        let there = root.ancestors().skip(1).find(|folder| folder.is_dir());
        folders.extend(there.map(Path::to_owned));
        return folders;
    }
    folders.insert(root.clone());
    let mut also = |folder: PathBuf| {
        if folder.is_dir() {
            folders.insert(folder);
        }
    };
    also(root.join("assets"));
    also(root.join("hosts"));
    // Versions that somebody makes with Git.
    also(service.places.profile.join(".git/refs/heads"));
    for computer in std::fs::read_dir(root.join("hosts"))
        .into_iter()
        .flatten()
        .flatten()
    {
        also(computer.path());
        // A photo that is only for this computer.
        also(computer.path().join("assets"));
    }
    for file in layers::files(root) {
        if let Some(folder) = root.join(&file.path).parent() {
            also(folder.to_owned());
        }
    }
    folders
}

/// What has happened since the last look.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Seen {
    any: bool,
    /// Something else than a TOML file, such as a wallpaper or a new version. The settings are the same, but not what
    /// is committed.
    other: bool,
}

struct Watch(AsyncFd<OwnedFd>);

impl Watch {
    fn on(folders: &BTreeSet<PathBuf>) -> Result<Watch> {
        let failed = |error: Errno| {
            Failure::failed(format!("Doma can't notice edits of your profile: {error}"))
        };
        let watch = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).map_err(failed)?;
        for folder in folders {
            let what = WatchFlags::CLOSE_WRITE
                | WatchFlags::MOVED_TO
                | WatchFlags::MOVED_FROM
                | WatchFlags::CREATE
                | WatchFlags::DELETE
                | WatchFlags::DELETE_SELF
                | WatchFlags::MOVE_SELF
                | WatchFlags::ONLYDIR
                | WatchFlags::EXCL_UNLINK;
            if let Err(error) = inotify::add_watch(&watch, folder, what) {
                // It may be gone by now. Then its parent says so.
                tracing::debug!("{}: {error}", folder.display());
            }
        }
        // SAFETY: An `OwnedFd` always names the same descriptor, and closes it only when it is dropped. That is after the
        // `AsyncFd` has let go of it.
        let watch = unsafe { AsyncFd::register(watch) };
        let watch = watch.map_err(|error| Failure::failed(error.to_string()))?;
        Ok(Watch(watch))
    }

    /// Waits until something that matters has happened.
    async fn next(&self) -> Result<Seen> {
        loop {
            let ready = self.0.readable().await;
            let mut ready = ready.map_err(|error| Failure::failed(error.to_string()))?;
            let seen = self.read();
            ready.clear_ready();
            if seen.any {
                return Ok(seen);
            }
        }
    }

    fn read(&self) -> Seen {
        let mut seen = Seen::default();
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut events = Reader::new(self.0.get_ref(), &mut buffer);
        loop {
            let event = match events.next() {
                Ok(event) => event,
                Err(Errno::INTR) => continue,
                Err(_) => return seen,
            };
            let what = event.events();
            let name = event.file_name().map(|name| name.to_bytes().to_owned());
            let name = name.unwrap_or_default();
            // Doma's own files that aren't finished, and those of editors and Git.
            let passing =
                name.starts_with(b".doma-") || name.ends_with(b".lock") && name != b"flake.lock";
            // A new file is empty at first. Its first content is another event.
            let empty = what.contains(ReadFlags::CREATE) && !what.contains(ReadFlags::ISDIR);
            if what.contains(ReadFlags::IGNORED) || passing || empty {
                continue;
            }
            seen.any = true;
            seen.other |= !name.ends_with(b".toml") && !what.contains(ReadFlags::ISDIR);
        }
    }
}

/// Reads the profile again whenever somebody has changed it. Never ends, except if the kernel refuses to help.
pub async fn follow(service: Arc<Service>) -> Result<()> {
    let mut watched = service.apart(|service| Ok(folders(service))).await?;
    let mut watch = Watch::on(&watched)?;
    // Something may have happened between the first look and now.
    let mut seen = Seen {
        any: true,
        other: false,
    };
    loop {
        if seen.any {
            let look = |service: &Arc<Service>| {
                let changed = service.reload()?;
                if let Err(failure) = crate::answers::look(service) {
                    tracing::warn!("What apps may do isn't in the profile yet: {failure}");
                }
                crate::firefox::look(&service.write()?);
                service.protected.look();
                Ok(changed)
            };
            let changed = service.apart(look).await?;
            if seen.other && !changed {
                service.tell(News::Status);
            }
        }
        let wanted = service.apart(|service| Ok(folders(service))).await?;
        if wanted != watched {
            watch = Watch::on(&wanted)?;
            watched = wanted;
            // Anything could have changed while the new folders weren't watched yet.
            seen = Seen {
                any: true,
                other: false,
            };
            continue;
        }
        seen = tokio::select! {
            seen = watch.next() => seen?,
            () = service.files_changed.notified() => Seen::default(),
        };
        let end = Instant::now() + PATIENCE;
        while seen.any && Instant::now() < end {
            let quiet = Instant::now() + QUIET;
            match timeout_at(quiet, watch.next()).await {
                Ok(more) => {
                    seen.other |= more?.other;
                    sleep(Duration::ZERO).await;
                }
                Err(_) => break,
            }
        }
    }
}
