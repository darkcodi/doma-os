//! Firefox's own lock, and whether Firefox has really ended. Whoever writes into its folder holds `.parentlock`, and then a Firefox that starts waits
//! for up to 5 seconds.
//!
//! **"The lock is free" isn't the same as "Firefox has ended".** After a crash it lets go first, and its other threads write for up to half a second
//! more. So its own word for an orderly end counts, `sessionCheckpoints.json`, or else the end of the process.

use super::folder::{Folder, make_ageless, stamp_of};
use doma_firefox_files::{File as Kind, reader};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) const LOCK: &str = ".parentlock";

/// Doma never has it for longer. A second Firefox gives up after 5 seconds, and says that the first one doesn't answer.
pub(super) const AT_MOST: Duration = Duration::from_secs(1);

/// If nobody knows which process it was, everything has to be as old as this.
pub(super) const QUIET: Duration = Duration::from_secs(2);

/// Whether this Firefox can be written into.
#[derive(Debug, Clone)]
pub enum State {
    Runs,
    /// The lock is free, but it hasn't said that everything is written. If its process is known, it is over with that one. The number is that of its
    /// [start].
    Ending(u64, Option<Arc<OwnedFd>>),
    Closed,
}

impl State {
    pub fn is_closed(&self) -> bool {
        matches!(self, State::Closed)
    }
}

/// What this service has seen of it.
#[derive(Debug, Default)]
pub struct Process(Mutex<Known>);

#[derive(Debug, Default)]
struct Known {
    /// The name of its folder.
    folder: String,
    runs: Option<Runs>,
    /// After this [start], it has ended for sure.
    over: Option<u64>,
}

/// The process that has the lock, held so that its number can't become that of another one.
#[derive(Debug)]
struct Runs {
    number: i32,
    start: Option<u64>,
    process: Arc<OwnedFd>,
}

/// Doma has the lock, until this goes.
#[derive(Debug)]
pub struct Lock {
    _file: File,
    since: Instant,
    /// Which folder it is in.
    folder: (u64, u64),
}

impl Lock {
    pub fn is_in(&self, folder: (u64, u64)) -> bool {
        self.folder == folder
    }

    /// Somebody may be waiting for it by now.
    pub fn is_old(&self) -> bool {
        self.since.elapsed() >= AT_MOST
    }
}

enum Holder {
    Nobody,
    /// The number of its process, if the kernel has one.
    Somebody(i32),
}

/// `F_OFD_GETLK` and `F_OFD_SETLK`. **Never `F_SETLK` in here:** with that one, closing any other descriptor of the file lets go of the lock.
fn ask(file: &File, command: libc::c_int) -> io::Result<libc::flock> {
    // SAFETY: it is only numbers, and zero is a value of each of them.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    // All of the file, as Firefox does it.
    lock.l_type = libc::F_WRLCK as libc::c_short;
    lock.l_whence = libc::SEEK_SET as libc::c_short;
    // SAFETY: the descriptor is open, and the kernel writes only into this structure, which lives until the call is over.
    let done = unsafe { libc::fcntl(file.as_raw_fd(), command, &raw mut lock) };
    match done {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(lock),
    }
}

/// Opened only for reading, because the end of writing looks like the end of a Firefox.
fn holder(folder: &Folder) -> io::Result<Holder> {
    let Some((file, _)) = folder.open(LOCK)? else {
        return Ok(Holder::Nobody);
    };
    let found = ask(&file, libc::F_OFD_GETLK)?;
    Ok(match libc::c_int::from(found.l_type) {
        libc::F_UNLCK => Holder::Nobody,
        _ => Holder::Somebody(found.l_pid),
    })
}

/// The same as [`take`], and no event if somebody has it.
pub fn take_if_free(folder: &Folder) -> io::Result<Option<Lock>> {
    match holder(folder)? {
        Holder::Nobody => take(folder),
        Holder::Somebody(_) => Ok(None),
    }
}

/// `None`: Firefox has it.
pub fn take(folder: &Folder) -> io::Result<Option<Lock>> {
    let (file, is_new) = folder.open_to_lock(LOCK)?;
    match ask(&file, libc::F_OFD_SETLK) {
        Ok(_) => {}
        Err(error) if matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::EACCES)) => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    }
    if is_new {
        // Otherwise it would look as if Firefox had been open.
        make_ageless(&file)?;
    }
    Ok(Some(Lock {
        _file: file,
        since: Instant::now(),
        folder: folder.id()?,
    }))
}

/// Another number after each start of Firefox: when it has opened its lock, which it empties each time. Nothing else changes that time, neither its end
/// nor Doma. `None`: it was never open.
pub fn start(folder: &Folder) -> io::Result<Option<u64>> {
    let about = folder.stat(LOCK)?;
    let changed = about.map_or(0, |about| stamp_of(&about).changed);
    Ok(u64::try_from(changed).ok().filter(|changed| *changed > 0))
}

fn has_ended(process: &OwnedFd) -> bool {
    let mut all = [PollFd::new(process, PollFlags::IN)];
    let at_once = Timespec::default();
    matches!(poll(&mut all, Some(&at_once)), Ok(1))
}

/// Firefox has said that everything is written, since it was started the last time.
fn is_in_order(folder: &Folder, start: u64) -> io::Result<bool> {
    let Some((file, stamp)) = folder.open(Kind::Checkpoints.name())? else {
        return Ok(false);
    };
    let is_of_this_run = u64::try_from(stamp.changed).is_ok_and(|at| at >= start);
    Ok(is_of_this_run && reader::ended_in_order(&file) == Ok(true))
}

/// Somebody has written something just now.
fn is_fresh(folder: &Folder) -> io::Result<bool> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.unwrap_or_default().as_nanos();
    let names = Kind::SETTINGS.map(Kind::name).into_iter();
    for name in names.chain([LOCK, Kind::Checkpoints.name()]) {
        let changed = folder
            .stat(name)?
            .map_or(0, |about| stamp_of(&about).changed);
        // A clock that was wrong says nothing.
        if now.abs_diff(changed.unsigned_abs().into()) < QUIET.as_nanos() {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Process {
    /// `name` is that of the folder. Call this while Firefox runs, too: only then its process is known at the end.
    ///
    /// `own`: if Doma has the lock already. That looks like a Firefox otherwise.
    pub fn state(&self, folder: &Folder, name: &str, own: Option<&Lock>) -> io::Result<State> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known.folder != name {
            *known = Known {
                folder: name.into(),
                ..Known::default()
            };
        }
        if own.is_none()
            && let Holder::Somebody(number) = holder(folder)?
        {
            let start = start(folder)?;
            let is_same = |runs: &Runs| (runs.number, runs.start) == (number, start);
            if !known.runs.as_ref().is_some_and(is_same) {
                known.runs = hold(folder, number, start)?;
            }
            return Ok(State::Runs);
        }
        let Some(start) = start(folder)? else {
            return Ok(State::Closed);
        };
        if known.over == Some(start) {
            return Ok(State::Closed);
        }
        // Nobody has seen this one while it was open, if it is another.
        known.runs = known.runs.take().filter(|runs| runs.start == Some(start));
        let is_over = match &known.runs {
            _ if is_in_order(folder, start)? => true,
            Some(runs) => has_ended(&runs.process),
            None => !is_fresh(folder)?,
        };
        if !is_over {
            let process = known.runs.as_ref().map(|runs| Arc::clone(&runs.process));
            return Ok(State::Ending(start, process));
        }
        (known.runs, known.over) = (None, Some(start));
        Ok(State::Closed)
    }

    /// Somebody has waited for long enough after this [start].
    pub fn is_over(&self, start: u64) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (known.runs, known.over) = (None, Some(start));
    }
}

/// `None`: it is a lock without a process, or it has just ended.
fn hold(folder: &Folder, number: i32, start: Option<u64>) -> io::Result<Option<Runs>> {
    // The kernel says -1 for a lock that belongs to an open file and not to a process.
    let process = if number > 0 {
        Pid::from_raw(number)
    } else {
        None
    };
    let process = process.and_then(|pid| pidfd_open(pid, PidfdFlags::empty()).ok());
    // If it still has the lock now, nobody else can have its number.
    let is_same = matches!(holder(folder)?, Holder::Somebody(one) if one == number);
    let process = process.filter(|_| is_same);
    Ok(process.map(|process| Runs {
        number,
        start,
        process: Arc::new(process),
    }))
}
