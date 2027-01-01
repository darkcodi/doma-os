//! The programs in the kernel, behind a trait. So everything around them can be tried without root.

use doma_protected::{Changed, Process, Protection, Reach, Thing};
use std::io;
use std::os::fd::BorrowedFd;
use std::path::Path;
use std::time::Duration;

/// A process as `/proc` names it for good: its number and its beginning. The same as [`doma_who::Program::key`].
pub type Key = (i32, u64);

/// See [`Protection`] for each of these.
pub trait Kernel: Send {
    fn protect(&mut self, place: BorrowedFd, thing: Thing, sockets: bool) -> io::Result<()>;
    fn leave_open(&mut self, thing: Thing, pattern: &str) -> io::Result<()>;
    fn keep_name(&mut self, folder: BorrowedFd, thing: Thing, only_root: bool) -> io::Result<()>;
    fn forget(&mut self, thing: Thing) -> io::Result<()>;
    fn allow(&mut self, program: &Path, thing: Thing) -> io::Result<()>;
    fn take_back(&mut self, program: &Path, thing: Thing) -> io::Result<()>;
    fn guard(&mut self, program: &Path) -> io::Result<()>;
    fn supervise(&mut self, who: Key, program: &Path) -> io::Result<()>;
    fn stop_supervising(&mut self, who: Key) -> io::Result<()>;
    fn allow_process(
        &mut self,
        who: Key,
        thing: Thing,
        until: Option<Duration>,
        reach: Reach,
    ) -> io::Result<()>;
    fn take_back_process(&mut self, who: Key, thing: Thing) -> io::Result<()>;
    fn trust_again(&mut self, who: Key) -> io::Result<()>;
    fn know_code(&mut self, folder: &Path) -> io::Result<()>;
    /// Has systemd keep this one from now on, and lets go of the one before.
    fn keep(&self, _before: super::systemd::Before) -> io::Result<()> {
        Ok(())
    }
    /// Whether something protected has gone or has another name since the last time.
    fn has_changed(&mut self) -> Changed {
        Changed::default()
    }
}

fn process((id, since): Key) -> Process {
    Process {
        id,
        since,
        name: String::new(),
    }
}

impl Kernel for Protection {
    fn protect(&mut self, place: BorrowedFd, thing: Thing, sockets: bool) -> io::Result<()> {
        self.protect_held(place, thing, sockets)
    }

    fn leave_open(&mut self, thing: Thing, pattern: &str) -> io::Result<()> {
        Protection::leave_open(self, thing, pattern)
    }

    fn keep_name(&mut self, folder: BorrowedFd, thing: Thing, only_root: bool) -> io::Result<()> {
        Protection::keep_name(self, folder, thing, only_root)
    }

    fn forget(&mut self, thing: Thing) -> io::Result<()> {
        Protection::forget(self, thing)
    }

    fn allow(&mut self, program: &Path, thing: Thing) -> io::Result<()> {
        Protection::allow(self, program, thing, None, true)
    }

    fn take_back(&mut self, program: &Path, thing: Thing) -> io::Result<()> {
        Protection::take_back(self, program, thing)
    }

    fn guard(&mut self, program: &Path) -> io::Result<()> {
        Protection::guard(self, program, true).map(drop)
    }

    fn supervise(&mut self, who: Key, program: &Path) -> io::Result<()> {
        Protection::supervise(self, &process(who), program)
    }

    fn stop_supervising(&mut self, who: Key) -> io::Result<()> {
        Protection::stop_supervising(self, &process(who))
    }

    fn allow_process(
        &mut self,
        who: Key,
        thing: Thing,
        until: Option<Duration>,
        reach: Reach,
    ) -> io::Result<()> {
        Protection::allow_process(self, &process(who), thing, until, reach)
    }

    fn take_back_process(&mut self, who: Key, thing: Thing) -> io::Result<()> {
        Protection::take_back_process(self, &process(who), thing)
    }

    fn trust_again(&mut self, who: Key) -> io::Result<()> {
        Protection::trust_again(self, &process(who))
    }

    fn know_code(&mut self, folder: &Path) -> io::Result<()> {
        Protection::know_code(self, folder)
    }

    fn keep(&self, before: super::systemd::Before) -> io::Result<()> {
        super::systemd::change(before, self)
    }

    fn has_changed(&mut self) -> Changed {
        self.changed()
    }
}

/// Refuses nothing. For virtual screens, where nobody is root, and for tests, which can look at what it was told.
#[derive(Debug, Clone, Default)]
pub struct Pretended(pub std::sync::Arc<std::sync::Mutex<Seen>>);

/// Everything that was told and not taken back.
#[derive(Debug, Default)]
pub struct Seen {
    /// The numbers of the file on its drive, and its thing.
    pub protected: std::collections::BTreeMap<(u64, u64), Thing>,
    pub above: std::collections::BTreeMap<(u64, u64), (Thing, bool)>,
    pub open: std::collections::BTreeSet<(Thing, String)>,
    pub allowed: std::collections::BTreeSet<(std::path::PathBuf, Thing)>,
    pub guarded: std::collections::BTreeSet<std::path::PathBuf>,
    pub supervisors: std::collections::BTreeMap<Key, std::path::PathBuf>,
    pub cannot_supervise: bool,
    pub processes: std::collections::BTreeMap<(Key, Thing), (Option<Duration>, u8)>,
    pub code: std::collections::BTreeSet<std::path::PathBuf>,
    pub trusted_again: Vec<Key>,
    /// The next of these fails.
    pub fails: bool,
    #[cfg(test)]
    pub fails_to_allow: Option<std::path::PathBuf>,
}

impl Pretended {
    pub fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub(super) fn number(place: BorrowedFd) -> io::Result<(u64, u64)> {
    let about = rustix::fs::fstat(place)?;
    Ok((about.st_dev, about.st_ino))
}

impl Kernel for Pretended {
    fn protect(&mut self, place: BorrowedFd, thing: Thing, _sockets: bool) -> io::Result<()> {
        let mut seen = self.seen();
        if std::mem::take(&mut seen.fails) {
            return Err(io::Error::other("as it was told"));
        }
        seen.protected.insert(number(place)?, thing);
        Ok(())
    }

    fn leave_open(&mut self, thing: Thing, pattern: &str) -> io::Result<()> {
        self.seen().open.insert((thing, pattern.into()));
        Ok(())
    }

    fn keep_name(&mut self, folder: BorrowedFd, thing: Thing, only_root: bool) -> io::Result<()> {
        self.seen()
            .above
            .insert(number(folder)?, (thing, only_root));
        Ok(())
    }

    fn forget(&mut self, thing: Thing) -> io::Result<()> {
        let mut seen = self.seen();
        seen.protected.retain(|_, of| *of != thing);
        seen.above.retain(|_, (of, _)| *of != thing);
        seen.open.retain(|(of, _)| *of != thing);
        seen.allowed.retain(|(_, of)| *of != thing);
        seen.processes.retain(|(_, of), _| *of != thing);
        Ok(())
    }

    fn allow(&mut self, program: &Path, thing: Thing) -> io::Result<()> {
        #[cfg(test)]
        if self.seen().fails_to_allow.as_deref() == Some(program) {
            return Err(io::Error::other("as it was told"));
        }
        self.seen().allowed.insert((program.into(), thing));
        Ok(())
    }

    fn take_back(&mut self, program: &Path, thing: Thing) -> io::Result<()> {
        self.seen().allowed.remove(&(program.into(), thing));
        Ok(())
    }

    fn guard(&mut self, program: &Path) -> io::Result<()> {
        self.seen().guarded.insert(program.into());
        Ok(())
    }

    fn supervise(&mut self, who: Key, program: &Path) -> io::Result<()> {
        let mut seen = self.seen();
        if seen.cannot_supervise {
            return Err(io::ErrorKind::Unsupported.into());
        }
        seen.supervisors.insert(who, program.into());
        Ok(())
    }

    fn stop_supervising(&mut self, who: Key) -> io::Result<()> {
        self.seen().supervisors.remove(&who);
        Ok(())
    }

    fn allow_process(
        &mut self,
        who: Key,
        thing: Thing,
        until: Option<Duration>,
        reach: Reach,
    ) -> io::Result<()> {
        self.seen()
            .processes
            .insert((who, thing), (until, reach as u8));
        Ok(())
    }

    fn take_back_process(&mut self, who: Key, thing: Thing) -> io::Result<()> {
        self.seen().processes.remove(&(who, thing));
        Ok(())
    }

    fn trust_again(&mut self, who: Key) -> io::Result<()> {
        self.seen().trusted_again.push(who);
        Ok(())
    }

    fn know_code(&mut self, folder: &Path) -> io::Result<()> {
        self.seen().code.insert(folder.into());
        Ok(())
    }
}
