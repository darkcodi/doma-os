//! Where Doma keeps tasks and runs, and how it writes them down.

use crate::error::{Error, Result};
use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// `~/.local/state/doma`, or `DOMA_STATE`.
#[derive(Debug, Clone)]
pub struct Places {
    pub state: PathBuf,
}

impl Places {
    pub fn from_environment() -> Result<Places> {
        let set = |name| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let state = set("DOMA_STATE")
            .or_else(|| set("XDG_STATE_HOME").map(|state| state.join("doma")))
            .or_else(|| set("HOME").map(|home| home.join(".local/state/doma")))
            .filter(|state| state.is_absolute())
            .ok_or_else(|| Error::refused("Doma can't tell where your home folder is. Set HOME, or DOMA_STATE to a folder for its own files."))?;
        Ok(Places { state })
    }

    pub(crate) fn tasks(&self) -> PathBuf {
        self.state.join("tasks")
    }

    pub(crate) fn runs(&self) -> PathBuf {
        self.state.join("runs")
    }

    pub(crate) fn slots(&self) -> PathBuf {
        self.state.join("slots")
    }

    /// Where combined trees are checked, one place per repository.
    pub(crate) fn combined(&self) -> PathBuf {
        self.state.join("combined")
    }

    /// Finished dependencies that a new task starts with.
    pub(crate) fn dependencies(&self) -> PathBuf {
        self.state.join("dependencies")
    }
}

/// Creates a folder that only its owner can look into.
pub(crate) fn make_folder(folder: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .map_err(Error::writing(folder))
}

/// Also if it is read-only, as snapshots are.
pub(crate) fn remove_folder(folder: &Path) -> Result<()> {
    let mut removed = fs::remove_dir_all(folder);
    if (removed.as_ref()).is_err_and(|error| error.kind() == ErrorKind::PermissionDenied) {
        unlock(folder).map_err(Error::writing(folder))?;
        removed = fs::remove_dir_all(folder);
    }
    match removed {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Error::writing(folder)(error)),
        _ => Ok(()),
    }
}

/// Lets the owner write to a folder and all folders in it. Tests may have left links in there, and none is followed.
fn unlock(folder: &Path) -> io::Result<()> {
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let open = open(folder, flags, Mode::empty())?;
    let itself = PathBuf::from(format!("/proc/self/fd/{}", open.as_raw_fd()));
    fs::set_permissions(&itself, fs::Permissions::from_mode(0o700))?;
    for entry in fs::read_dir(&itself)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            unlock(&itself.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// `None` if there is no such file.
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Error::reading(path)(error)),
    };
    let value =
        serde_json::from_slice(&text).map_err(|error| Error::reading(path)(error.into()))?;
    Ok(Some(value))
}

/// Whoever reads the file sees the old text or the new one, never half of it.
pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let mut text =
        serde_json::to_vec_pretty(value).map_err(|error| Error::writing(path)(error.into()))?;
    text.push(b'\n');
    write_whole(path, &text)
}

/// Like [`write_json`], for any content.
pub(crate) fn write_whole(path: &Path, text: &[u8]) -> Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(Error::writing(path))?;
    file.write_all(text).map_err(Error::writing(path))?;
    file.as_file().sync_all().map_err(Error::writing(path))?;
    file.persist(path)
        .map_err(|error| Error::writing(path)(error.error))?;
    Ok(())
}

/// Held for as long as it exists. The kernel lets go of it even if the program is killed.
#[derive(Debug)]
pub(crate) struct Lock(File);

impl Drop for Lock {
    /// Closing the file isn't enough. While another thread starts a program, that has the file open too for a moment, and
    /// with it the lock.
    fn drop(&mut self) {
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

impl Lock {
    fn file(path: &Path) -> Result<File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
            .map_err(Error::writing(path))
    }

    /// `None` if somebody else has it.
    pub(crate) fn try_take(path: &Path) -> Result<Option<Lock>> {
        let file = Lock::file(path)?;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(Lock(file))),
            Err(rustix::io::Errno::WOULDBLOCK) => Ok(None),
            Err(error) => Err(Error::writing(path)(error.into())),
        }
    }

    /// Waits. Only for work that takes a moment.
    pub(crate) fn take(path: &Path) -> Result<Lock> {
        let file = Lock::file(path)?;
        loop {
            match flock(&file, FlockOperation::LockExclusive) {
                Ok(()) => return Ok(Lock(file)),
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(Error::writing(path)(error.into())),
            }
        }
    }
}

/// `run-20261224T140500Z-3f2a`. Sorts by time.
pub(crate) fn new_run_id() -> Result<String> {
    let mut random = [0u8; 2];
    rustix::rand::getrandom(&mut random, rustix::rand::GetRandomFlags::empty()).map_err(
        |error| Error::Io {
            what: "Can't get a random number".into(),
            error: error.into(),
        },
    )?;
    let now = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ");
    Ok(format!("run-{now}-{}", hex::encode(random)))
}

/// A run ID ends up in a path, and may come from an agent.
pub(crate) fn is_run_id(id: &str) -> bool {
    id.starts_with("run-")
        && id.len() < 64
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub(crate) fn now() -> String {
    jiff::ZonedDateTime::now()
        .strftime("%Y-%m-%dT%H:%M:%S%:z")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_ids_are_safe_in_a_path() {
        let id = new_run_id().unwrap();
        assert!(is_run_id(&id), "{id}");
        assert_eq!(id.len(), "run-20261224T140500Z-3f2a".len());
        for bad in ["", "run-../../x", "run-a/b", "x", "run-\0"] {
            assert!(!is_run_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_lock_is_free_again_when_it_is_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("lock");
        let held = Lock::try_take(&path).unwrap();
        assert!(held.is_some());
        assert!(Lock::try_take(&path).unwrap().is_none());
        drop(held);
        assert!(Lock::try_take(&path).unwrap().is_some());
    }

    #[test]
    fn a_lock_ends_although_a_program_that_is_starting_has_its_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("lock");
        let lock = Lock::try_take(&path).unwrap().unwrap();
        let _starting = lock.0.try_clone().unwrap();
        assert!(Lock::try_take(&path).unwrap().is_none());
        drop(lock);
        assert!(Lock::try_take(&path).unwrap().is_some());
    }
}
