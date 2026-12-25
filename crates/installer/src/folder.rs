//! Writing below a folder without ever following a link.
//!
//! The installer is root, and puts files from two places into one home folder: the ones that the owner added, and the ones
//! in a profile, which somebody else may have written. A link from one of them must not lead a file of the other out of it.

use crate::drive::hash;
use crate::error::{Error, Result, at};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, RenameFlags, Timespec, Timestamps};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

pub(crate) struct Folder {
    fd: OwnedFd,
    path: PathBuf,
}

const OPEN: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOFOLLOW);

impl Folder {
    /// Opens a folder of the installer's own, and makes it if it isn't there.
    pub fn own(path: &Path) -> Result<Folder> {
        std::fs::create_dir_all(path).map_err(at(path))?;
        let fd = rustix::fs::open(path, OPEN.difference(OFlags::NOFOLLOW), Mode::empty())
            .map_err(at(path))?;
        Ok(Folder {
            fd,
            path: path.to_owned(),
        })
    }

    /// Opens a folder below this one, and makes those that are missing. `None` if something else is in the way.
    pub fn below(&self, path: &Path, mode: u32) -> Result<Option<Folder>> {
        let mut folder = Folder {
            fd: self.fd.try_clone().map_err(at(&self.path))?,
            path: self.path.clone(),
        };
        for part in path.components() {
            let Component::Normal(name) = part else {
                return Err(Error::other(format!(
                    "{} leaves its folder.",
                    path.display()
                )));
            };
            let inside = folder.path.join(name);
            match rustix::fs::mkdirat(&folder.fd, name, Mode::from_raw_mode(mode)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(at(&inside)(error)),
            }
            match rustix::fs::openat(&folder.fd, name, OPEN, Mode::empty()) {
                Ok(fd) => folder = Folder { fd, path: inside },
                Err(Errno::NOTDIR | Errno::LOOP) => return Ok(None),
                Err(error) => return Err(at(&inside)(error)),
            }
        }
        Ok(Some(folder))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn has(&self, name: &OsStr) -> bool {
        rustix::fs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW).is_ok()
    }

    /// Writes a new file. `false` if there is one already.
    pub fn file(
        &self,
        name: &OsStr,
        from: &mut impl Read,
        mode: u32,
        modified: Option<i64>,
    ) -> Result<bool> {
        let path = self.path.join(name);
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let file = match rustix::fs::openat(&self.fd, name, flags, Mode::from_raw_mode(0o600)) {
            Ok(file) => file,
            Err(Errno::EXIST | Errno::LOOP) => return Ok(false),
            Err(error) => return Err(at(&path)(error)),
        };
        let mut file = File::from(file);
        std::io::copy(from, &mut file).map_err(at(&path))?;
        rustix::fs::fchmod(&file, Mode::from_raw_mode(mode & 0o777)).map_err(at(&path))?;
        if let Some(seconds) = modified {
            let time = Timespec {
                tv_sec: seconds,
                tv_nsec: 0,
            };
            let times = Timestamps {
                last_access: time,
                last_modification: time,
            };
            rustix::fs::futimens(&file, &times).map_err(at(&path))?;
        }
        Ok(true)
    }

    /// Whether the file or link with this name has the same content as `other`. Follows neither.
    pub fn has_same(&self, name: &OsStr, other: &Path) -> Result<bool> {
        let theirs = std::fs::symlink_metadata(other).map_err(at(other))?;
        if theirs.is_symlink() {
            let target = std::fs::read_link(other).map_err(at(other))?;
            let mine = rustix::fs::readlinkat(&self.fd, name, Vec::new());
            return Ok(mine.is_ok_and(|mine| mine.to_bytes() == target.as_os_str().as_bytes()));
        }
        // A pipe would wait for somebody to write into it.
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
        let Ok(mine) = rustix::fs::openat(&self.fd, name, flags, Mode::empty()) else {
            return Ok(false);
        };
        let (mine, path) = (File::from(mine), self.path.join(name));
        let about = mine.metadata().map_err(at(&path))?;
        if !about.is_file() || about.len() != theirs.len() {
            return Ok(false);
        }
        let mine = hash(mine, |_| true).map_err(at(&path))?;
        let theirs = hash(File::open(other).map_err(at(other))?, |_| true).map_err(at(other))?;
        Ok(mine == theirs)
    }

    /// Makes a link. `false` if something has that name already.
    pub fn link(&self, name: &OsStr, target: &OsStr) -> Result<bool> {
        match rustix::fs::symlinkat(target, &self.fd, name) {
            Ok(()) => Ok(true),
            Err(Errno::EXIST) => Ok(false),
            Err(error) => Err(at(self.path.join(name))(error)),
        }
    }

    /// Moves something here from another folder on the same file system. `false` if the name is taken.
    pub fn take(&self, from: &Folder, name: &OsStr) -> Result<bool> {
        match rustix::fs::renameat_with(&from.fd, name, &self.fd, name, RenameFlags::NOREPLACE) {
            Ok(()) => Ok(true),
            Err(Errno::EXIST) => Ok(false),
            Err(error) => Err(at(from.path.join(name))(error)),
        }
    }

    /// Gives this folder the permissions and times of another one.
    pub fn look_like(&self, other: &Folder) -> Result<()> {
        let stat = rustix::fs::fstat(&other.fd).map_err(at(&other.path))?;
        rustix::fs::fchmod(&self.fd, Mode::from_raw_mode(stat.st_mode & 0o777))
            .map_err(at(&self.path))?;
        let times = Timestamps {
            last_access: Timespec {
                tv_sec: stat.st_atime,
                tv_nsec: 0,
            },
            last_modification: Timespec {
                tv_sec: stat.st_mtime,
                tv_nsec: 0,
            },
        };
        rustix::fs::futimens(&self.fd, &times).map_err(at(&self.path))
    }

    /// The names in here, and which of them are folders. Sorted.
    pub fn entries(&self) -> Result<Vec<(std::ffi::OsString, bool)>> {
        let mut entries = Vec::new();
        for entry in rustix::fs::Dir::read_from(&self.fd).map_err(at(&self.path))? {
            let entry = entry.map_err(at(&self.path))?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes()).to_owned();
            if name == "." || name == ".." {
                continue;
            }
            let stat = rustix::fs::statat(&self.fd, &name, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(at(self.path.join(&name)))?;
            entries.push((
                name,
                FileType::from_raw_mode(stat.st_mode) == FileType::Directory,
            ));
        }
        entries.sort();
        Ok(entries)
    }
}

/// Copies files, links and folders with their permissions and times. Follows no link. The copy shares its data with the
/// original where the file system can do that.
pub(crate) fn copy_all(from: &Path, to: &Path, go_on: impl FnMut(u64) -> bool) -> Result<()> {
    copy_some(from, to, |_| true, go_on)
}

/// Like [`copy_all`], but leaves out what `wanted` says no to, and everything in it. It gets the path below `from`.
pub(crate) fn copy_some(
    from: &Path,
    to: &Path,
    wanted: impl Fn(&Path) -> bool,
    mut go_on: impl FnMut(u64) -> bool,
) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let target = Folder::own(to)?;
    let mut folders = Vec::new();
    for entry in walkdir::WalkDir::new(from)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| entry.path().strip_prefix(from).is_ok_and(&wanted))
    {
        let entry = entry.map_err(|error| Error::other(error.to_string()))?;
        let path = entry.path();
        let inside = path
            .strip_prefix(from)
            .map_err(|_| Error::other("A path has changed."))?;
        let about = entry
            .metadata()
            .map_err(|error| Error::other(error.to_string()))?;
        let (above, name) = (inside.parent().unwrap_or(Path::new("")), entry.file_name());
        let in_the_way = || {
            Error::other(format!(
                "Something is in the way of {}.",
                to.join(inside).display()
            ))
        };
        let folder = target.below(above, 0o755)?.ok_or_else(in_the_way)?;
        let done = if about.is_dir() {
            folders.push((inside.to_owned(), path.to_owned()));
            folder.below(Path::new(name), 0o755)?.is_some()
        } else if about.is_symlink() {
            folder.link(
                name,
                std::fs::read_link(path).map_err(at(path))?.as_os_str(),
            )?
        } else if about.is_file() {
            folder.file(
                name,
                &mut File::open(path).map_err(at(path))?,
                about.mode(),
                Some(about.mtime()),
            )?
        } else {
            // A pipe or a socket is only there while its program runs.
            true
        };
        if !done {
            return Err(in_the_way());
        }
        if !go_on(about.len()) {
            return Err(Error::cancelled());
        }
    }
    // Folders last, or filling them would change their time again.
    for (inside, original) in folders.iter().rev() {
        if let Some(folder) = target.below(inside, 0o755)? {
            folder.look_like(&Folder::own(original)?)?;
        }
    }
    Ok(())
}

/// Removes what `wanted` says yes to, and folders that are empty then. Follows no link.
pub(crate) fn remove_some(folder: &Path, wanted: impl Fn(&Path) -> bool) -> Result<()> {
    let found: Vec<(PathBuf, bool)> = walkdir::WalkDir::new(folder)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| entry.path().strip_prefix(folder).is_ok_and(&wanted))
        .map(|entry| entry.map(|entry| (entry.path().to_owned(), entry.file_type().is_dir())))
        .collect::<std::result::Result<_, _>>()
        .map_err(|error| Error::other(error.to_string()))?;
    // What is in a folder comes after the folder.
    for (path, is_folder) in found.iter().rev() {
        match is_folder {
            false => std::fs::remove_file(path).map_err(at(path))?,
            // One with something else in it stays.
            true => match rustix::fs::rmdir(path) {
                Ok(()) | Err(Errno::NOTEMPTY | Errno::EXIST) => {}
                Err(error) => return Err(at(path)(error)),
            },
        }
    }
    Ok(())
}

/// Everything in a folder, and the folder itself, gets this owner.
pub(crate) fn give_to(path: &Path, owner: crate::places::Owner) -> Result<()> {
    let (uid, gid) = (
        rustix::fs::Uid::from_raw(owner.uid),
        rustix::fs::Gid::from_raw(owner.gid),
    );
    for entry in walkdir::WalkDir::new(path).follow_links(false) {
        let entry = entry.map_err(|error| Error::other(error.to_string()))?;
        let flags = AtFlags::SYMLINK_NOFOLLOW;
        rustix::fs::chownat(rustix::fs::CWD, entry.path(), Some(uid), Some(gid), flags)
            .map_err(at(entry.path()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn a_link_never_leads_a_file_out() {
        let place = tempfile::tempdir().unwrap();
        let outside = place.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let home = Folder::own(&place.path().join("home")).unwrap();
        symlink(&outside, home.path().join("Documents")).unwrap();
        symlink(outside.join("new"), home.path().join("file")).unwrap();
        assert!(
            home.below(Path::new("Documents/x"), 0o755)
                .unwrap()
                .is_none()
        );
        assert!(
            !home
                .file(OsStr::new("file"), &mut &b"x"[..], 0o644, None)
                .unwrap()
        );
        assert!(home.below(Path::new("../x"), 0o755).is_err());
        assert!(home.below(Path::new("/etc"), 0o755).is_err());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[test]
    fn a_copy_is_the_same_down_to_its_times() {
        let place = tempfile::tempdir().unwrap();
        let from = place.path().join("from");
        std::fs::create_dir_all(from.join("a/empty")).unwrap();
        std::fs::write(from.join("a/run"), "x").unwrap();
        std::fs::set_permissions(from.join("a/run"), std::fs::Permissions::from_mode(0o751))
            .unwrap();
        std::fs::set_permissions(from.join("a"), std::fs::Permissions::from_mode(0o700)).unwrap();
        symlink("/etc/passwd", from.join("link")).unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        File::open(from.join("a"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let to = place.path().join("to");
        copy_all(&from, &to, |_| true).unwrap();
        let about = |path: &str| std::fs::symlink_metadata(to.join(path)).unwrap();
        assert_eq!(about("a/run").permissions().mode() & 0o777, 0o751);
        assert_eq!(about("a").permissions().mode() & 0o777, 0o700);
        assert_eq!(about("a").modified().unwrap(), old);
        assert!(about("a/empty").is_dir());
        assert_eq!(
            std::fs::read_link(to.join("link")).unwrap(),
            Path::new("/etc/passwd")
        );
        assert!(
            copy_all(&from, &place.path().join("again"), |_| false)
                .unwrap_err()
                .is_cancelled()
        );
    }
}
