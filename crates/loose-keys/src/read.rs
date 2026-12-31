//! Reading and writing a file that may be anything.

use rustix::fs::{Mode, OFlags};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// What tells one state of a file from another. A program can set the time of the last change back, but not the other one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub file: (u64, u64),
    pub size: u64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}

impl Stamp {
    pub fn of(known: &Metadata) -> Stamp {
        Stamp {
            file: (known.dev(), known.ino()),
            size: known.size(),
            modified: (known.mtime(), known.mtime_nsec()),
            changed: (known.ctime(), known.ctime_nsec()),
        }
    }
}

pub(crate) struct Content {
    pub bytes: Zeroizing<Vec<u8>>,
    pub stamp: Stamp,
    pub mode: u32,
}

/// The content of a plain file. A link, a pipe, a device or one that is larger than `most` is an error, and nothing waits.
pub(crate) fn read(path: &Path, most: u64) -> io::Result<Content> {
    let odd = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, why);
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = File::from(rustix::fs::open(path, flags, Mode::empty())?);
    let known = file.metadata()?;
    if !known.is_file() {
        return Err(odd("it isn't a file"));
    }
    if known.len() > most {
        return Err(odd("it is too large"));
    }
    // Its whole length at once, so that no copy of a key is left behind when it grows.
    let mut bytes = Zeroizing::new(Vec::with_capacity(known.len() as usize + 1));
    (&file).take(known.len()).read_to_end(&mut bytes)?;
    Ok(Content {
        bytes,
        stamp: Stamp::of(&known),
        mode: known.permissions().mode() & 0o7777,
    })
}

/// The name of the file that takes the place of `path`.
fn beside(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let mut new = std::ffi::OsString::from(".");
    new.push(name);
    new.push(".doma-new");
    Ok(path.with_file_name(new))
}

/// Puts a file with these bytes into the place of `path`, whole or not at all. Its rights stay as they were.
pub(crate) fn replace(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let new = beside(path)?;
    // One that was left behind, or that somebody has put there.
    remove_if_there(&new)?;
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut file = File::from(rustix::fs::open(&new, flags, Mode::RUSR | Mode::WUSR)?);
    let written = (|| {
        file.write_all(bytes)?;
        file.set_permissions(PermissionsExt::from_mode(mode))?;
        file.sync_all()?;
        std::fs::rename(&new, path)?;
        sync_folder(path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

/// Takes a file away, and waits until the disk knows it.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)?;
    sync_folder(path)
}

pub(crate) fn remove_if_there(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn sync_folder(path: &Path) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    File::open(folder)?.sync_all()
}

/// Makes the folder of a file, only for the owner, if it isn't there.
pub(crate) fn folder_for(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_plain_files_are_read_and_nothing_waits() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::write(at("note"), "hello").unwrap();
        symlink(at("note"), at("link")).unwrap();
        rustix::fs::mkfifoat(rustix::fs::CWD, at("pipe"), Mode::RUSR | Mode::WUSR).unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(at("socket")).unwrap();
        assert_eq!(&read(&at("note"), 5).unwrap().bytes[..], b"hello");
        assert!(read(&at("note"), 4).is_err());
        for odd in ["link", "pipe", "socket", "nothing"] {
            assert!(read(&at(odd), 100).is_err(), "{odd}");
        }
        assert!(read(folder.path(), 100).is_err());
        assert!(read(Path::new("/dev/zero"), 100).is_err());
    }

    #[test]
    fn a_file_is_replaced_whole_and_keeps_its_rights() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("note");
        std::fs::write(&file, "old").unwrap();
        // Somebody else's link in the place of the new file is no way to another file.
        let other = folder.path().join("other");
        std::fs::write(&other, "stays").unwrap();
        symlink(&other, folder.path().join(".note.doma-new")).unwrap();
        replace(&file, b"new", 0o640).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(std::fs::read(&other).unwrap(), b"stays");
        assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o7777, 0o640);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
    }
}
