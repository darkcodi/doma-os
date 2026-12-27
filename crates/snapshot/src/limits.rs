//! How much a source may bring along. Someone else's link could otherwise fill the disk, or never end.

use crate::Error;
use sha2::{Digest, Sha256};
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::Arc;
use std::time::Duration;

/// Generous for any real profile. Raise a limit if the owner asks for it: these are defaults, not rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Files in a source, and files in a snapshot. Not in a folder or bundle that is on this computer already.
    pub files: usize,
    /// Bytes altogether, both downloaded and unpacked.
    pub bytes: u64,
    /// Bytes in one TOML or lock file.
    pub text: u64,
    /// How long one download may take. A server that stops answering is given up on much earlier.
    pub time: Duration,
    /// Downloads end as soon as nobody wants them any more.
    pub wanted: Wanted,
}

/// Whether somebody still waits for a download. By itself, it always is so.
#[derive(Debug, Clone, Default)]
pub struct Wanted(Option<Arc<PipeReader>>);

impl Wanted {
    /// Wanted for as long as the second one is kept.
    pub fn while_kept() -> std::io::Result<(Wanted, Kept)> {
        let (reader, writer) = std::io::pipe()?;
        Ok((Wanted(Some(Arc::new(reader))), Kept(writer)))
    }

    /// Hangs up once nobody wants it any more.
    pub(crate) fn line(&self) -> Option<BorrowedFd<'_>> {
        self.0.as_ref().map(|line| line.as_fd())
    }
}

impl PartialEq for Wanted {
    fn eq(&self, other: &Wanted) -> bool {
        match (&self.0, &other.0) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            (one, other) => one.is_none() && other.is_none(),
        }
    }
}

impl Eq for Wanted {}

/// See [`Wanted::while_kept`].
#[derive(Debug)]
pub struct Kept(#[expect(dead_code, reason = "it counts that it is open")] PipeWriter);

impl Default for Limits {
    fn default() -> Self {
        Limits {
            files: 50_000,
            bytes: 4_000_000_000,
            text: 4_000_000,
            time: Duration::from_secs(60 * 60),
            wanted: Wanted::default(),
        }
    }
}

/// `10 MB`, as on screen. Rounded down, so that a limit is never promised to be higher than it is.
pub(crate) fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{} KB", bytes / 1_000),
        1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{} GB", bytes / 1_000_000_000),
    }
}

/// Counts what a source has used up of its limits.
#[derive(Debug)]
pub(crate) struct Budget {
    /// What is being counted, for the error: an address or a path.
    what: String,
    limits: Limits,
    files: usize,
    bytes: u64,
}

impl Budget {
    pub fn new(what: impl Into<String>, limits: &Limits) -> Budget {
        Budget {
            what: what.into(),
            limits: limits.clone(),
            files: 0,
            bytes: 0,
        }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// What is still allowed.
    pub fn bytes_left(&self) -> u64 {
        self.limits.bytes - self.bytes
    }

    pub fn file(&mut self) -> Result<(), Error> {
        self.files += 1;
        if self.files > self.limits.files {
            return Err(Error::Source(format!(
                "{} holds more than {} files. That is more than a profile needs, so Doma stopped reading it.",
                self.what, self.limits.files
            )));
        }
        Ok(())
    }

    pub fn bytes(&mut self, count: u64) -> Result<(), Error> {
        if count > self.bytes_left() {
            return Err(self.too_large());
        }
        self.bytes += count;
        Ok(())
    }

    pub fn too_large(&self) -> Error {
        Error::Source(format!(
            "{} is larger than {}, so Doma stopped reading it. If you know what is in it, download it yourself and open the copy.",
            self.what,
            size(self.limits.bytes)
        ))
    }

    /// Copies everything and returns its hash in hex and its size. Counts what really arrives, because a size
    /// that was announced can be wrong, and a file can grow while it is read.
    pub fn copy(
        &mut self,
        from: &mut dyn Read,
        to: &mut dyn Write,
    ) -> Result<Result<(String, u64), std::io::Error>, Error> {
        let mut hash = Sha256::new();
        let mut size = 0;
        let mut buffer = vec![0; 128 * 1024];
        loop {
            let count = match from.read(&mut buffer) {
                Ok(0) => return Ok(Ok((hex::encode(hash.finalize()), size))),
                Ok(count) => count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Ok(Err(error)),
            };
            self.bytes(count as u64)?;
            size += count as u64;
            hash.update(&buffer[..count]);
            if let Err(error) = to.write_all(&buffer[..count]) {
                return Ok(Err(error));
            }
        }
    }
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_on_screen() {
        assert_eq!(size(10_000_000), "10 MB");
        assert_eq!(size(4_000_000_000), "4 GB");
        assert_eq!(size(999), "999 bytes");
        assert_eq!(size(1_500), "1 KB");
    }

    #[test]
    fn a_copy_stops_at_the_limit_and_not_after_it() {
        let limits = Limits {
            bytes: 10,
            ..Limits::default()
        };
        let mut budget = Budget::new("it", &limits);
        let mut to = Vec::new();
        let (hash, size) = budget.copy(&mut &b"12345"[..], &mut to).unwrap().unwrap();
        assert_eq!((hash, size), (sha256(b"12345"), 5));
        // The limit counts across files.
        let error = budget.copy(&mut &b"123456"[..], &mut to).unwrap_err();
        assert!(
            error.to_string().starts_with("it is larger than 10 bytes"),
            "{error}"
        );
        // An endless source ends as well.
        assert!(
            Budget::new("it", &limits)
                .copy(&mut std::io::repeat(0), &mut std::io::sink())
                .is_err()
        );
    }

    #[test]
    fn files_are_counted() {
        let limits = Limits {
            files: 2,
            ..Limits::default()
        };
        let mut budget = Budget::new("it", &limits);
        budget.file().unwrap();
        budget.file().unwrap();
        assert!(
            budget
                .file()
                .unwrap_err()
                .to_string()
                .contains("more than 2 files")
        );
    }
}
