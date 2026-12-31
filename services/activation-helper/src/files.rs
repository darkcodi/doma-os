//! Reads what a caller hands over, and writes files that look the same wherever they are written.
//!
//! The helper is root, and the open files it gets come from a program that isn't. Only the open file counts, never its
//! path, so nothing else can be slipped in under the same name.

use crate::error::{Error, Result};
use rustix::fd::BorrowedFd;
use rustix::fs::{AtFlags, FileType, Mode, OFlags, ResolveFlags, Timespec, Timestamps};
use rustix::io::Errno;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

/// Hardware settings are a page of text, and a password takes a few hundred bytes.
const MOST_SETTINGS: usize = 1024 * 1024;
/// The list of a snapshot's files, with a hash for each.
pub const MOST_LIST: usize = 64 * 1024 * 1024;

/// Reads a file with settings, such as "The hardware settings". The caller opened it for reading, so it could read it
/// itself.
pub fn read_settings(from: BorrowedFd<'_>, what: &str) -> Result<Vec<u8>> {
    let odd = |error: Errno| Error::refused(format!("{what} can't be read: {error}."));
    let stat = rustix::fs::fstat(from).map_err(odd)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(Error::refused(format!("{what} aren't a file.")));
    }
    // With `O_PATH`, anyone can name a file they may not read.
    let how = rustix::fs::fcntl_getfl(from).map_err(odd)?;
    if how.contains(OFlags::PATH) || how & OFlags::RWMODE == OFlags::WRONLY {
        return Err(Error::refused(format!(
            "{what} weren't opened for reading."
        )));
    }
    let mut text = Vec::new();
    let mut part = [0; 16 * 1024];
    loop {
        // `pread` leaves the caller's position alone.
        match rustix::io::pread(from, &mut part, text.len() as u64) {
            Ok(0) => return Ok(text),
            Ok(read) => text.extend_from_slice(&part[..read]),
            Err(Errno::INTR) => continue,
            Err(error) => return Err(odd(error)),
        }
        if text.len() > MOST_SETTINGS {
            return Err(Error::refused(format!("{what} are larger than 1 MB.")));
        }
    }
}

/// The ID that an open snapshot folder claims to have. Whether that is true shows when it is copied.
pub fn claimed_id(snapshot: BorrowedFd<'_>) -> Result<String> {
    let odd = |why: String| Error::refused(format!("This isn't a snapshot: {why}."));
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let resolve = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS;
    let list = loop {
        match rustix::fs::openat2(snapshot, "snapshot.json", flags, Mode::empty(), resolve) {
            Err(Errno::AGAIN | Errno::INTR) => continue,
            other => break other.map_err(|error| odd(format!("snapshot.json: {error}")))?,
        }
    };
    let stat = rustix::fs::fstat(&list).map_err(|error| odd(error.to_string()))?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(odd("snapshot.json isn't a file".into()));
    }
    let mut text = Vec::new();
    let read = File::from(list)
        .take(MOST_LIST as u64 + 1)
        .read_to_end(&mut text);
    read.map_err(|error| odd(format!("snapshot.json: {error}")))?;
    if text.len() > MOST_LIST {
        return Err(odd("snapshot.json is too large".into()));
    }
    #[derive(serde::Deserialize)]
    struct List {
        id: String,
    }
    let list: List =
        serde_json::from_slice(&text).map_err(|error| odd(format!("snapshot.json: {error}")))?;
    let hash = list.id.strip_prefix("sha256-").unwrap_or_default();
    // The ID becomes the name of a folder, so it can't be just anything.
    if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(odd("its ID has the wrong form".into()));
    }
    Ok(list.id)
}

/// Writes a new file, with rights and a time that don't depend on when and where.
pub fn write_new(place: &Path, contents: &[u8]) -> Result<()> {
    let mut file = File::create_new(place).map_err(|error| Error::io(place, error))?;
    file.write_all(contents)
        .map_err(|error| Error::io(place, error))?;
    finish(&file, place)
}

/// Copies a file or a folder with everything in it to a new place. For snapshots that are checked already.
pub fn copy_new(from: &Path, to: &Path) -> Result<()> {
    let found = std::fs::symlink_metadata(from).map_err(|error| Error::io(from, error))?;
    if found.is_file() {
        let mut source = File::open(from).map_err(|error| Error::io(from, error))?;
        let mut target = File::create_new(to).map_err(|error| Error::io(to, error))?;
        std::io::copy(&mut source, &mut target).map_err(|error| Error::io(to, error))?;
        return finish(&target, to);
    }
    if !found.is_dir() {
        return Err(Error::refused(format!(
            "{} is neither a file nor a folder.",
            from.display()
        )));
    }
    new_folder(to)?;
    for entry in std::fs::read_dir(from).map_err(|error| Error::io(from, error))? {
        let name = entry.map_err(|error| Error::io(from, error))?.file_name();
        copy_new(&from.join(&name), &to.join(&name))?;
    }
    settle(to)
}

/// Makes a folder that must not exist yet, readable by everyone whatever the umask says.
pub fn new_folder(place: &Path) -> Result<()> {
    std::fs::create_dir(place).map_err(|error| Error::io(place, error))?;
    rustix::fs::chmod(place, Mode::from_raw_mode(0o755)).map_err(|error| Error::io(place, error))
}

/// Gives a folder its fixed time, once nothing in it changes any more.
pub fn settle(folder: &Path) -> Result<()> {
    rustix::fs::utimensat(rustix::fs::CWD, folder, &THEN, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|error| Error::io(folder, error))
}

pub fn finish(file: &File, place: &Path) -> Result<()> {
    rustix::fs::fchmod(file, Mode::from_raw_mode(0o644)).map_err(|e| Error::io(place, e))?;
    rustix::fs::futimens(file, &THEN).map_err(|e| Error::io(place, e))
}

/// The time that files in the Nix store have.
const THEN: Timestamps = Timestamps {
    last_access: Timespec {
        tv_sec: 1,
        tv_nsec: 0,
    },
    last_modification: Timespec {
        tv_sec: 1,
        tv_nsec: 0,
    },
};

/// SHA-256 of some bytes, in hex.
pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::fd::AsFd;
    use std::fs;

    fn read(from: BorrowedFd<'_>) -> Result<Vec<u8>> {
        read_settings(from, "The hardware settings")
    }

    #[test]
    fn hardware_comes_from_an_open_file_only() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("hardware.json");
        fs::write(&place, "{}").unwrap();
        let mut file = File::open(&place).unwrap();
        assert_eq!(read(file.as_fd()).unwrap(), b"{}");
        // The caller's position hasn't moved, and doesn't matter.
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "{}");
        assert_eq!(read(file.as_fd()).unwrap(), b"{}");

        let named = rustix::fs::open(&place, OFlags::PATH, Mode::empty()).unwrap();
        assert!(read(named.as_fd()).is_err());
        let write_only = File::options().write(true).open(&place).unwrap();
        assert!(read(write_only.as_fd()).is_err());
        assert!(read(File::open(folder.path()).unwrap().as_fd()).is_err());
        assert!(read(File::open("/dev/zero").unwrap().as_fd()).is_err());
        fs::write(&place, vec![b' '; MOST_SETTINGS + 1]).unwrap();
        assert!(read(file.as_fd()).is_err());
    }

    #[test]
    fn a_folder_that_isnt_a_snapshot_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let open = File::open(folder.path()).unwrap();
        let list = folder.path().join("snapshot.json");
        assert!(claimed_id(open.as_fd()).is_err());
        let id = format!("sha256-{}", "a1".repeat(32));
        for text in [
            "",
            "{}",
            r#"{"id":7}"#,
            r#"{"id":"sha256-../../etc"}"#,
            &format!(r#"{{"id":"{}"}}"#, id.to_uppercase()),
        ] {
            fs::write(&list, text).unwrap();
            assert!(claimed_id(open.as_fd()).is_err(), "{text}");
        }
        fs::write(&list, format!(r#"{{"id":"{id}","format":1}}"#)).unwrap();
        assert_eq!(claimed_id(open.as_fd()).unwrap(), id);

        // A link out of the folder, and a pipe that would make a careless reader wait forever.
        let elsewhere = folder.path().join("elsewhere");
        fs::rename(&list, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &list).unwrap();
        assert!(claimed_id(open.as_fd()).is_err());
        fs::remove_file(&list).unwrap();
        rustix::fs::mkfifoat(rustix::fs::CWD, &list, Mode::from_raw_mode(0o600)).unwrap();
        assert!(claimed_id(open.as_fd()).is_err());
    }
}
