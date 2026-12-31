//! Reads what the kernel says about programs, and notices if that didn't work.
//!
//! Every program of the owner can take the open files away from another one for a moment. "I can't read that right now" would then look like "that
//! isn't so", and a part of Doma would believe everybody, as on a virtual screen.

use std::cell::Cell;
use std::fs::{self, File, ReadDir};
use std::io::{self, Read};
use std::path::Path;

thread_local! {
    static MISSED: Cell<bool> = const { Cell::new(false) };
}

/// Whether this thread couldn't read something since it was asked the last time, although it may be there.
pub(crate) fn has_missed() -> bool {
    MISSED.replace(false)
}

fn noted<T>(read: io::Result<T>) -> io::Result<T> {
    use rustix::io::Errno;
    // The process has ended, or this is nobody's business. Both are answers.
    const ANSWERS: [Errno; 5] = [
        Errno::NOENT,
        Errno::NOTDIR,
        Errno::SRCH,
        Errno::ACCESS,
        Errno::PERM,
    ];
    if let Err(error) = &read
        && !Errno::from_io_error(error).is_some_and(|error| ANSWERS.contains(&error))
    {
        MISSED.set(true);
    }
    read
}

pub(crate) fn text(file: &Path) -> io::Result<String> {
    noted(fs::read(file)).map(|text| String::from_utf8_lossy(&text).into_owned())
}

pub(crate) fn folder(folder: &Path) -> io::Result<ReadDir> {
    noted(fs::read_dir(folder))
}

/// The first bytes of a file, and nothing if it can't be read.
pub(crate) fn up_to(file: &Path, most: usize) -> Vec<u8> {
    let mut read = Vec::new();
    if let Ok(file) = noted(File::open(file)) {
        let _ = noted(file.take(most as u64).read_to_end(&mut read));
    }
    read
}
