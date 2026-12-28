//! The passwords that apps have saved, and whether they follow to a new one.
//!
//! `passwd` hands the new password to the daemon that keeps them, oo7, and says yes whatever comes of that: its module for PAM
//! never waits for an answer. But when the daemon takes the new password over, it writes each of its files anew. So the files
//! say whether it did.

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The files of the daemon. A default one has no files, so there is nothing that could stay behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    folder: PathBuf,
    before: Vec<(PathBuf, Mark)>,
}

/// Which file it is, and when it was written. It changes with every new version of the file.
type Mark = (u64, i64, i64);

impl Saved {
    /// Those of whoever runs this program.
    pub fn here() -> Saved {
        let named = |name| std::env::var_os(name).map(PathBuf::from);
        let data = named("XDG_DATA_HOME").filter(|path| path.is_absolute());
        let data = data.or_else(|| Some(named("HOME")?.join(".local/share")));
        data.map_or_else(Saved::default, |data| Saved::at(data.join("keyrings/v1")))
    }

    pub fn at(folder: PathBuf) -> Saved {
        Saved {
            folder,
            before: Vec::new(),
        }
    }

    /// Right before the password changes.
    pub fn remember(&mut self) {
        let files = std::fs::read_dir(&self.folder).into_iter().flatten();
        let files = files.filter_map(|file| Some(file.ok()?.path()));
        self.before = files
            .filter(|path| path.extension().is_some_and(|kind| kind == "keyring"))
            .filter_map(|path| mark(&path).map(|mark| (path, mark)))
            .collect();
    }

    /// Whether all of them have been written since then. Waits for that if it has to.
    pub fn have_followed(&self, patience: Duration) -> bool {
        // Before the first look, so that nothing happens in between.
        let changes = self.watch();
        let until = Instant::now() + patience;
        loop {
            let behind = |(path, before): &(PathBuf, Mark)| mark(path) == Some(*before);
            if !self.before.iter().any(behind) {
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            let (Ok(changes), false) = (&changes, left.is_zero()) else {
                return false;
            };
            let left = Timespec::try_from(left).ok();
            let mut waits = [PollFd::new(changes, PollFlags::IN)];
            if poll(&mut waits, left.as_ref()).is_ok_and(|ready| ready > 0) {
                // What it was doesn't matter: the files are looked at again.
                let _ = rustix::io::read(changes, &mut [0; 4096]);
            }
        }
    }

    fn watch(&self) -> rustix::io::Result<OwnedFd> {
        let changes = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        let what = WatchFlags::MOVED_TO | WatchFlags::CLOSE_WRITE;
        inotify::add_watch(&changes, &self.folder, what)?;
        Ok(changes)
    }
}

fn mark(path: &Path) -> Option<Mark> {
    let about = std::fs::metadata(path).ok()?;
    Some((about.ino(), about.mtime(), about.mtime_nsec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_stays_as_it_is_hasnt_followed() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| folder.path().join(name);
        let short = Duration::from_millis(50);
        let mut saved = Saved::at(folder.path().into());
        saved.remember();
        assert!(saved.have_followed(short), "nothing is saved");

        for name in ["login.keyring", "work.keyring", "notes.txt"] {
            std::fs::write(file(name), "old").unwrap();
        }
        saved.remember();
        assert!(!saved.have_followed(short));
        // As oo7 does it: beside it, and then in its place.
        let again = |name: &str| {
            std::fs::write(file("new"), "new").unwrap();
            std::fs::rename(file("new"), file(name)).unwrap();
        };
        again("login.keyring");
        assert!(!saved.have_followed(short), "one is still behind");
        std::thread::scope(|scope| {
            scope.spawn(|| again("work.keyring"));
            assert!(saved.have_followed(Duration::from_secs(20)));
        });

        assert!(Saved::default().have_followed(short));
    }
}
