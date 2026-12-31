//! A power cut for tests: after so many files, nothing gets to the disk any more in this thread. Without the feature `stops`, there is none.

use std::io;

#[cfg(feature = "stops")]
thread_local! {
    static LEFT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    static FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Only so many files still get into their place. `None`: all of them.
#[cfg(feature = "stops")]
pub fn after(files: Option<u32>) {
    LEFT.set(files);
    if files.is_some() {
        FAILED.set(false);
    }
}

/// Whether a file hasn't got into its place since the last [`after`] with a number.
#[cfg(feature = "stops")]
pub fn has_failed() -> bool {
    FAILED.get()
}

/// Called right before a file gets into its place.
#[cfg(feature = "stops")]
pub fn step() -> io::Result<()> {
    match LEFT.get() {
        Some(0) => {
            FAILED.set(true);
            Err(io::Error::other("the power is off"))
        }
        left => {
            LEFT.set(left.map(|left| left - 1));
            Ok(())
        }
    }
}

#[cfg(not(feature = "stops"))]
pub(crate) fn step() -> io::Result<()> {
    Ok(())
}
