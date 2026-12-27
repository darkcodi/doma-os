//! Erases for good what somebody has named, and nothing beside it: no link is followed, and no other drive is entered.

use super::{Stop, Trouble, is_folder, look, mounts_at, transfer};
use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags};
use rustix::io::Errno;
use std::ffi::{CStr, OsStr};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Erases a file or a folder with everything in it. `kept` are the folders that Doma mounts, because they are kept. They are
/// emptied, and what is left of them goes with the next restart: they are what comes back.
pub fn erase(path: &Path, kept: &[PathBuf], stop: &Stop) -> Result<Vec<PathBuf>, Trouble> {
    if mounts_at(path).iter().any(|mount| !kept.contains(mount)) {
        return Err(Trouble::new("a drive is open in it. Eject it first"));
    }
    if is_folder(&look(path)?) {
        transfer::make_removable(path);
    }
    let mut left = Vec::new();
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Trouble::from(Errno::INVAL))?;
    one(CWD, &name, path, stop, &mut left)?;
    Ok(left)
}

/// Erases what has this name in a folder that is open, so that nobody can put another one there meanwhile.
fn one(
    dir: impl AsFd,
    name: &CStr,
    path: &Path,
    stop: &Stop,
    left: &mut Vec<PathBuf>,
) -> Result<(), Trouble> {
    if stop.is_set() {
        return Err(Trouble::new("it was stopped"));
    }
    let stat = match rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        // Somebody was quicker.
        Err(Errno::NOENT) => return Ok(()),
        stat => stat?,
    };
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        return match rustix::fs::unlinkat(&dir, name, AtFlags::empty()) {
            Err(Errno::NOENT) => Ok(()),
            result => Ok(result?),
        };
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let inside: OwnedFd = rustix::fs::openat(&dir, name, flags, Mode::empty())?;
    let mut names = Vec::new();
    for entry in rustix::fs::Dir::read_from(&inside)? {
        let name = entry?.file_name().to_owned();
        if name.as_bytes() != b"." && name.as_bytes() != b".." {
            names.push(name);
        }
    }
    let before = left.len();
    for name in names {
        let path = path.join(OsStr::from_bytes(name.as_bytes()));
        one(&inside, &name, &path, stop, left)?;
    }
    match rustix::fs::unlinkat(&dir, name, AtFlags::REMOVEDIR) {
        Ok(()) | Err(Errno::NOENT) => Ok(()),
        // A kept folder is mounted here until the next restart, or in one of those below. It is empty now.
        Err(Errno::BUSY) => {
            left.push(path.to_owned());
            Ok(())
        }
        Err(Errno::NOTEMPTY | Errno::EXIST) if left.len() > before => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn erases_what_was_named_and_nothing_that_it_links_to() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir_all(at("old/deep/er")).unwrap();
        fs::create_dir(at("other")).unwrap();
        fs::write(at("other/precious"), "x").unwrap();
        fs::write(at("old/deep/a"), "x").unwrap();
        symlink(at("other"), at("old/way")).unwrap();
        symlink(at("other"), at("way")).unwrap();
        // Nobody may write here, but it is one's own.
        fs::set_permissions(at("old/deep"), fs::Permissions::from_mode(0o500)).unwrap();
        for name in ["old", "way"] {
            assert_eq!(erase(&at(name), &[], &Stop::default()), Ok(Vec::new()));
            assert!(look(&at(name)).is_err());
        }
        assert!(at("other/precious").exists());
    }

    #[test]
    fn another_drive_is_never_emptied_and_a_stop_counts() {
        let refused = erase(Path::new("/"), &[], &Stop::default()).unwrap_err();
        assert_eq!(refused.0, "a drive is open in it. Eject it first");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        fs::write(&file, "").unwrap();
        let stop = Stop::default();
        stop.now();
        assert!(erase(&file, &[], &stop).is_err());
        assert!(file.exists());
    }
}
