//! The passwords that apps have saved, and whether they follow to a new one.
//!
//! `passwd` hands the new password to Doma Keys and says yes whatever comes of that, because nobody should wait for it. Doma Keys then says
//! itself how things are, and that is what this waits for.
//!
//! In the session in which Doma Keys arrived with an update, the daemon from before still has them: oo7. When that one takes a new password
//! over, it writes each of its files anew. So the files say whether it did.

use doma_keys::{Client, Event, Events, State};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A default one has nothing that could stay behind.
#[derive(Debug, Default)]
pub struct Saved {
    folder: PathBuf,
    before: Vec<(PathBuf, Mark)>,
    /// The socket of Doma Keys.
    socket: PathBuf,
    /// Doma Keys has them, and this hears from it.
    keys: Option<Events>,
}

/// Which file it is, and when it was written. It changes with every new version of the file.
type Mark = (u64, i64, i64);

impl Saved {
    /// Those of whoever runs this program.
    pub fn here() -> Saved {
        let socket = doma_keys::door::folder().map(|folder| folder.join("owner"));
        let folder = doma_keys::old::folder();
        Saved::at(folder.unwrap_or_default(), socket.unwrap_or_default())
    }

    pub fn at(folder: PathBuf, socket: PathBuf) -> Saved {
        Saved {
            folder,
            socket,
            ..Saved::default()
        }
    }

    /// Right before the password changes.
    pub fn remember(&mut self) {
        self.keys = self.listen();
        self.before.clear();
        if self.keys.is_some() {
            return;
        }
        let files = std::fs::read_dir(&self.folder).into_iter().flatten();
        let files = files.filter_map(|file| Some(file.ok()?.path()));
        self.before = files
            .filter(|path| path.extension().is_some_and(|kind| kind == "keyring"))
            .filter_map(|path| mark(&path).map(|mark| (path, mark)))
            .collect();
    }

    /// `None` if Doma Keys isn't there, or has never had a password.
    fn listen(&self) -> Option<Events> {
        let mut keys = Client::at(&self.socket).ok()?;
        if keys.status().ok()?.state == State::New {
            return None;
        }
        let mut events = keys.watch().ok()?;
        // How things are now. What comes after that is new.
        events.next()?;
        Some(events)
    }

    /// Whether all of them open with the new password. Waits for that if it has to.
    pub fn have_followed(&mut self, patience: Duration) -> bool {
        match self.keys.take() {
            Some(keys) => keys_followed(keys, patience),
            None => self.files_followed(patience),
        }
    }

    fn files_followed(&self, patience: Duration) -> bool {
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

/// Doma Keys says how things are after each new password: open, or that another one signs in now. Something else can make it speak in between,
/// and then this is one word too early. It says *Open* then, which is what comes of nearly every change.
fn keys_followed(mut keys: Events, patience: Duration) -> bool {
    let until = Instant::now() + patience;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || keys.stream().set_read_timeout(Some(left)).is_err() {
            return false;
        }
        match keys.next() {
            Some(Event::Status(status)) => {
                let opens = matches!(status.state, State::Open | State::Locked);
                return opens && status.problem.is_empty();
            }
            Some(_) => {}
            None => return false,
        }
    }
}

fn mark(path: &Path) -> Option<Mark> {
    let about = std::fs::metadata(path).ok()?;
    Some((about.ino(), about.mtime(), about.mtime_nsec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::fake::Fake;
    use doma_keys::{Core, Role, Status};

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_file_that_stays_as_it_is_hasnt_followed() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| folder.path().join(name);
        let short = Duration::from_millis(50);
        let mut saved = Saved::at(folder.path().into(), file("nobody"));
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
            assert!(saved.have_followed(LONG));
        });

        assert!(Saved::default().have_followed(short));
    }

    #[test]
    fn doma_keys_says_itself_whether_the_new_password_opens_it() {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("owner");
        let keys = Fake::new();
        keys.serve(&socket, Role::Program).unwrap();
        // What oo7 has left behind says nothing any more.
        std::fs::write(folder.path().join("login.keyring"), "old").unwrap();
        let mut saved = Saved::at(folder.path().into(), socket);
        let status = |state, problem: &str| {
            Event::Status(Status {
                state,
                problem: problem.into(),
                ..keys.status()
            })
        };
        for (state, problem, followed) in [
            (State::Open, "", true),
            (State::Locked, "", true),
            (State::OtherPassword, "", false),
            (State::Open, "The disk is full.", false),
        ] {
            saved.remember();
            keys.tell(Event::Changed);
            keys.tell(status(state, problem));
            assert_eq!(saved.have_followed(LONG), followed, "{state:?} {problem}");
        }
        saved.remember();
        assert!(!saved.have_followed(Duration::from_millis(50)), "nothing");
        // Before the first sign-in after the update, oo7 still has them.
        keys.set_state(State::New);
        saved.remember();
        assert!(!saved.have_followed(Duration::from_millis(50)));
        assert!(saved.keys.is_none() && saved.before.len() == 1);
    }
}
