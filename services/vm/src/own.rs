//! Folders that belong to one run of this program, and go when it ends, however that happens.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use rustix::fs::FlockOperation;

const LOCK: &str = "lock";

/// Doma's folder for this program on the disk. Nothing in it is kept when the computer starts again.
pub fn cache() -> io::Result<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let cache = cache.or_else(|| Some(std::env::home_dir()?.join(".cache")));
    Ok(cache.ok_or(io::ErrorKind::NotFound)?.join("doma/vm"))
}

/// As long as this is there, the folder belongs to somebody.
#[derive(Debug)]
pub struct Own {
    folder: PathBuf,
    _lock: File,
}

impl Own {
    /// A new folder in this one. Those of programs that were ended from outside go now.
    pub fn new_in(all: &Path) -> io::Result<Own> {
        fs::create_dir_all(all)?;
        tidy(all);
        let folder = tempfile::Builder::new().tempdir_in(all)?.keep();
        let lock = File::create(folder.join(LOCK))?;
        rustix::fs::flock(&lock, FlockOperation::NonBlockingLockExclusive)?;
        Ok(Own {
            folder,
            _lock: lock,
        })
    }

    pub fn path(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.folder) {
            tracing::warn!("{} stays: {e}", self.folder.display());
        }
    }
}

fn tidy(all: &Path) {
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        let folder = entry.path();
        // Without a lock, somebody is just making it.
        let Ok(lock) = File::open(folder.join(LOCK)) else {
            continue;
        };
        if rustix::fs::flock(&lock, FlockOperation::NonBlockingLockExclusive).is_ok() {
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_stays_and_what_is_in_use_is_left_alone() {
        let all = tempfile::tempdir().unwrap();
        let running = Own::new_in(all.path()).unwrap();
        fs::write(running.path().join("program"), "x").unwrap();
        // One of a program that was ended from outside, and one that is just being made.
        let (left, new) = (all.path().join("left"), all.path().join("new"));
        fs::create_dir_all(left.join("app")).unwrap();
        fs::write(left.join(LOCK), "").unwrap();
        fs::create_dir(&new).unwrap();

        let second = Own::new_in(all.path()).unwrap();
        assert!(!left.exists());
        assert!(new.exists() && second.path().exists());
        assert!(running.path().join("program").exists());

        let place = running.path().to_owned();
        drop(running);
        assert!(!place.exists());
    }
}
