//! One limit for all compilers, linkers and VMs, across every task (docs/DEVELOPMENT.md, "Sharing the machine").
//!
//! A slot is a file, and whoever holds a lock on it may work. The lock belongs to the compiler itself, so the kernel
//! frees the slot whatever happens to the compiler, to Cargo or to Doma. Waiting costs nothing: the kernel wakes whoever
//! is next.
//!
//! `doma-slot COMMAND…` waits for a slot and turns into the command. Cargo starts every compiler through it, and a
//! linker belongs to its compiler. Build scripts start C compilers by themselves, and find [`STAND_IN`] under the name
//! of each. A VM takes several slots: `doma-slot --slots 4 -- qemu …`.
//!
//! Reruns that somebody is waiting for go before checks in the background. A few slots are kept for them, and a check
//! that finds one waiting gives its slot back.

use crate::error::{Error, Result};
use crate::places::make_folder;
use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
use rustix::io::Errno;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Instant;

/// Held by everybody urgent who waits.
const URGENT: &str = "urgent";
/// Only the first one in each line looks for a slot.
const LINE: &str = "line";
const URGENT_LINE: &str = "urgent-line";
/// Held while collecting several slots, so that two of them never wait for each other.
const SEVERAL: &str = "several";

/// Compilers that build scripts start, often through make or CMake.
pub(crate) const COMPILERS: &[&str] = &["cc", "c++", "gcc", "g++", "clang", "clang++"];
/// In front of each of them in `PATH`. A linker that `rustc` starts also comes through here, and has a slot already.
const STAND_IN: &str = r#"#!/bin/sh
# Waits for a slot, and then turns into the program of the same name that comes later in PATH.
case "$PATH" in
*/doma/compilers:*) PATH="${PATH%%/doma/compilers:*}${PATH#*/doma/compilers:}" ;;
esac
exec /doma/bin/doma-slot "${0##*/}" "$@"
"#;

/// How many slots there are on this computer.
#[derive(Debug, Clone)]
pub struct Slots {
    folder: PathBuf,
}

impl Slots {
    /// One slot for each processor, unless there is another number in the file `limit`.
    pub(crate) fn prepare(folder: &Path) -> Result<Slots> {
        let slots = Slots {
            folder: folder.into(),
        };
        make_folder(folder)?;
        for name in [URGENT, LINE, URGENT_LINE, SEVERAL] {
            create(&folder.join(name))?;
        }
        let stand_in = slots.stand_in();
        // One that is running must not change under the shell that reads it.
        if fs::read(&stand_in).ok().as_deref() != Some(STAND_IN.as_bytes()) {
            let write = || -> io::Result<()> {
                let mut file = tempfile::NamedTempFile::new_in(folder)?;
                file.write_all(STAND_IN.as_bytes())?;
                file.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o755))?;
                file.persist(&stand_in)?;
                Ok(())
            };
            write().map_err(Error::writing(&stand_in))?;
        }
        match limit(folder) {
            // The number is a file that the owner can edit.
            Ok(limit) => slots.create(limit)?,
            Err(_) => {
                slots.set_limit(std::thread::available_parallelism().map_or(1, usize::from))?;
            }
        }
        Ok(slots)
    }

    pub fn limit(&self) -> Result<usize> {
        limit(&self.folder)
    }

    /// Counts for everything that starts from now on.
    pub fn set_limit(&self, slots: usize) -> Result<()> {
        if slots == 0 {
            return Err(Error::refused(
                "At least one compiler has to be able to run. Choose 1 or more.",
            ));
        }
        self.create(slots)?;
        crate::places::write_json(&self.folder.join("limit"), &slots)
    }

    fn create(&self, slots: usize) -> Result<()> {
        (1..=slots).try_for_each(|number| create(&self.folder.join(format!("slot-{number}"))))
    }

    /// How many of them a check, or urgent work, can have at the same time.
    pub(crate) fn usable(&self, urgent: bool) -> Result<usize> {
        let limit = self.limit()?;
        Ok(if urgent {
            limit
        } else {
            limit - reserved(limit)
        })
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// The script that belongs at [`crate::sandbox::COMPILERS`], under the name of each compiler.
    pub(crate) fn stand_in(&self) -> PathBuf {
        self.folder.join("compiler")
    }
}

fn create(path: &Path) -> Result<()> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(Error::writing(path))?;
    Ok(())
}

fn limit(folder: &Path) -> Result<usize> {
    let path = folder.join("limit");
    let limit: Option<usize> = crate::places::read_json(&path)?;
    limit
        .filter(|&limit| limit > 0)
        .ok_or_else(|| Error::NotFound(format!("{} isn't there.", path.display())))
}

/// Slots that only urgent work may use.
fn reserved(limit: usize) -> usize {
    if limit < 2 { 0 } else { (limit / 4).max(1) }
}

/// The whole program `doma-slot`. Returns only if the command can't be started.
pub fn slot_program(args: impl IntoIterator<Item = OsString>) -> io::Error {
    let own: Vec<OsString> = args.into_iter().collect();
    let mut args = own.clone();
    let mut wanted = 1;
    if args.first().is_some_and(|arg| arg == "--slots") {
        let number = args.get(1).and_then(|n| n.to_str()?.parse().ok());
        match (number, args.get(2).is_some_and(|arg| arg == "--")) {
            (Some(number), true) => wanted = number,
            _ => return io::Error::other("Use it like this: doma-slot --slots 4 -- COMMAND"),
        }
        args.drain(..3);
    }
    if args.is_empty() {
        return io::Error::other("Say which command to run: doma-slot COMMAND");
    }
    let program = args.remove(0);
    // Cargo asks the compiler what it can do, which takes no time. And whoever has a slot already must not wait for
    // another one.
    let asks = |arg: &OsString| {
        arg.to_str()
            .is_some_and(|a| a == "-vV" || a == "-V" || a.starts_with("--print"))
    };
    let held = std::env::var_os("DOMA_SLOT_HELD").is_some();
    let folder = std::env::var_os("DOMA_SLOTS").map(PathBuf::from);
    let mut command = Command::new(program);
    command.args(&args);
    if let Some(folder) = folder.filter(|_| !held && !args.iter().any(asks)) {
        let urgent = std::env::var_os("DOMA_SLOTS_URGENT").is_none_or(|urgent| urgent != "0");
        let started = Instant::now();
        // The slots stay open in this process, and it is about to become the command.
        match hold(&folder, wanted, urgent) {
            Ok(Held::Slots(slots)) => {
                std::mem::forget(slots);
            }
            Ok(Held::GiveWay) => {
                // Starting over is the simplest way to let go of everything, waiting threads included.
                return match std::env::current_exe() {
                    Ok(program) => Command::new(program).args(own).exec(),
                    Err(error) => error,
                };
            }
            Err(error) => return error,
        }
        note_waiting(started);
        command.env("DOMA_SLOT_HELD", "1");
    }
    command.exec()
}

enum Held {
    Slots(Vec<OwnedFd>),
    /// Somebody urgent is waiting. Nothing may be kept.
    GiveWay,
}

fn hold(folder: &Path, wanted: usize, urgent: bool) -> io::Result<Held> {
    let limit = limit(folder).map_err(io::Error::other)?;
    let usable = if urgent {
        limit
    } else {
        limit - reserved(limit)
    };
    let wanted = wanted.clamp(1, usable);

    let gate = lock_file(folder, URGENT)?;
    if urgent {
        wait(&gate, FlockOperation::LockShared)?;
    }
    let line = lock_file(folder, if urgent { URGENT_LINE } else { LINE })?;
    wait(&line, FlockOperation::LockExclusive)?;
    if !urgent {
        // Until nobody urgent is waiting.
        wait(&gate, FlockOperation::LockExclusive)?;
        flock(&gate, FlockOperation::Unlock)?;
    }
    let several = lock_file(folder, SEVERAL)?;
    if wanted > 1 {
        wait(&several, FlockOperation::LockExclusive)?;
    }
    let slots = collect(folder, usable, wanted)?;
    if !urgent {
        match flock(&gate, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(Errno::WOULDBLOCK) => return Ok(Held::GiveWay),
            Err(error) => return Err(error.into()),
        }
    }
    for slot in &slots {
        // The command keeps the lock for as long as it or anything it starts is alive.
        rustix::io::fcntl_setfd(slot, rustix::io::FdFlags::empty())?;
    }
    Ok(Held::Slots(slots))
}

/// Waits for this many of the first `usable` slots.
fn collect(folder: &Path, usable: usize, wanted: usize) -> io::Result<Vec<OwnedFd>> {
    let mut free = Vec::new();
    let mut taken = Vec::new();
    for number in 1..=usable {
        let slot = lock_file(folder, &format!("slot-{number}"))?;
        match flock(&slot, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => free.push(slot),
            Err(Errno::WOULDBLOCK) => taken.push(slot),
            Err(error) => return Err(error.into()),
        }
        if free.len() == wanted {
            return Ok(free);
        }
    }
    // One thread waits for each, and the first ones win. The others end with this process or when it turns into the
    // command, and what they may have locked by then is free again.
    let (sender, receiver) = mpsc::channel();
    for slot in taken {
        let sender = sender.clone();
        std::thread::Builder::new()
            .stack_size(64 * 1024)
            .spawn(move || {
                let result = wait(&slot, FlockOperation::LockExclusive).map(|()| slot);
                let _ = sender.send(result);
            })?;
    }
    drop(sender);
    while free.len() < wanted {
        free.push(receiver.recv().map_err(io::Error::other)??);
    }
    Ok(free)
}

/// Opened for reading, because a sandbox may not write here.
fn lock_file(folder: &Path, name: &str) -> io::Result<OwnedFd> {
    let path = folder.join(name);
    let file = open(
        &path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    );
    file.map_err(|error| io::Error::other(format!("{}: {error}", path.display())))
}

fn wait(file: &OwnedFd, operation: FlockOperation) -> io::Result<()> {
    loop {
        match flock(file, operation) {
            Err(Errno::INTR) => {}
            result => return Ok(result?),
        }
    }
}

/// For the measurements: how long compilers waited, one line for each.
fn note_waiting(started: Instant) {
    let waited = started.elapsed().as_millis();
    if let Some(file) = std::env::var_os("DOMA_SLOTS_LOG").filter(|_| waited > 0) {
        let file = OpenOptions::new().create(true).append(true).open(file);
        let _ = file.and_then(|mut file| file.write_all(format!("{waited}\n").as_bytes()));
    }
}

/// Adds up what [`note_waiting`] wrote, and starts over.
pub(crate) fn waited(log: &Path) -> u64 {
    let text = fs::read_to_string(log).unwrap_or_default();
    let _ = fs::remove_file(log);
    text.lines()
        .filter_map(|line| line.parse::<u64>().ok())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_slots_are_kept_for_urgent_work() {
        assert_eq!([1, 2, 4, 8, 14, 64].map(reserved), [0, 1, 1, 2, 3, 16]);
    }

    #[test]
    fn the_limit_can_change() {
        let folder = tempfile::tempdir().unwrap();
        let slots = Slots::prepare(folder.path()).unwrap();
        assert!(slots.limit().unwrap() >= 1);
        slots.set_limit(3).unwrap();
        // Opening it again keeps the owner's choice.
        assert_eq!(Slots::prepare(folder.path()).unwrap().limit().unwrap(), 3);
        assert!(slots.set_limit(0).is_err());
    }
}
