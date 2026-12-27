//! Working in a folder without ever leaving it. The kernel checks every step of a path and follows no link, so a link
//! that is swapped in at the last moment doesn't help either.

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags, Stat, Timespec, Timestamps};
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Seek};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

/// The most times to look again when something is renamed while the kernel looks.
const TRIES: usize = 1000;

#[derive(Debug)]
pub(crate) struct Folder(OwnedFd);

impl Folder {
    /// Links on the way to the folder itself are followed.
    pub fn open(path: &Path) -> rustix::io::Result<Folder> {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        rustix::fs::open(path, flags, Mode::empty()).map(Folder)
    }

    fn at(&self, path: &Path, flags: OFlags, mode: Mode) -> rustix::io::Result<OwnedFd> {
        let path = match path.as_os_str().is_empty() {
            true => Path::new("."),
            false => path,
        };
        let resolve =
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
        let flags = flags | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut tries = 0;
        loop {
            match rustix::fs::openat2(&self.0, path, flags, mode, resolve) {
                Err(Errno::AGAIN | Errno::INTR) if tries < TRIES => tries += 1,
                other => return other,
            }
        }
    }

    /// What is at a path, links included.
    pub fn look(&self, path: &Path) -> rustix::io::Result<Stat> {
        rustix::fs::fstat(self.at(path, OFlags::PATH, Mode::empty())?)
    }

    /// Where a link points. It isn't followed.
    pub fn link(&self, path: &Path) -> rustix::io::Result<PathBuf> {
        let link = self.at(path, OFlags::PATH, Mode::empty())?;
        let target = rustix::fs::readlinkat(link, "", Vec::new())?;
        Ok(OsString::from_vec(target.into_bytes()).into())
    }

    pub fn folder(&self, path: &Path) -> rustix::io::Result<Folder> {
        self.at(path, OFlags::PATH | OFlags::DIRECTORY, Mode::empty())
            .map(Folder)
    }

    /// Opens an ordinary file to read.
    pub fn file(&self, path: &Path) -> rustix::io::Result<File> {
        // Without NONBLOCK, opening a pipe that nobody writes to would wait forever.
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY;
        let file = self.at(path, flags, Mode::empty())?;
        match FileType::from_raw_mode(rustix::fs::fstat(&file)?.st_mode) {
            FileType::RegularFile => Ok(file.into()),
            _ => Err(Errno::INVAL),
        }
    }

    /// The names in a folder, sorted.
    pub fn names(&self, path: &Path) -> rustix::io::Result<Vec<OsString>> {
        let folder = self.at(path, OFlags::RDONLY | OFlags::DIRECTORY, Mode::empty())?;
        let mut names = Vec::new();
        for entry in Dir::new(folder)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                names.push(OsStr::from_bytes(name).to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    /// Makes a folder and those above it, unless they are there. A link in the way is an error.
    pub fn make(&self, path: &Path) -> rustix::io::Result<Folder> {
        let mut folder = self.folder(Path::new(""))?;
        for part in path.components() {
            // Whoever wrote the path may be a stranger.
            let Component::Normal(name) = part else {
                return Err(Errno::INVAL);
            };
            match rustix::fs::mkdirat(&folder.0, name, Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(error),
            }
            folder = folder.folder(Path::new(name))?;
        }
        Ok(folder)
    }

    /// Writes a new file with the content of another one. Never replaces anything.
    pub fn copy(&self, path: &Path, from: &File) -> io::Result<()> {
        let (folder, name) = self.parent(path)?;
        copy_new(&folder, name, from)
    }

    /// Writes a new link. Never replaces anything.
    pub fn put_link(&self, path: &Path, target: &Path) -> io::Result<()> {
        let (folder, name) = self.parent(path)?;
        Ok(rustix::fs::symlinkat(target, &folder.0, name)?)
    }

    fn parent<'a>(&self, path: &'a Path) -> rustix::io::Result<(Folder, &'a OsStr)> {
        let name = path.file_name().ok_or(Errno::INVAL)?;
        Ok((self.make(path.parent().unwrap_or(Path::new("")))?, name))
    }
}

impl AsFd for Folder {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// Puts a copy of a file into a folder, under a name that nothing has yet. The file appears there once it is complete.
///
/// On Btrfs, the copy shares its data with the original and takes hardly any space. It has the same time and may be run
/// if the original may, but it never runs with somebody else's rights.
pub(crate) fn copy_new(folder: impl AsFd, name: &OsStr, from: &File) -> io::Result<()> {
    let stat = rustix::fs::fstat(from)?;
    let mode = Mode::from_raw_mode((stat.st_mode & 0o777) | 0o600);
    let mut to: File = rustix::fs::openat(
        &folder,
        ".",
        OFlags::TMPFILE | OFlags::WRONLY | OFlags::CLOEXEC,
        mode,
    )?
    .into();
    if rustix::fs::ioctl_ficlone(&to, from).is_err() {
        let mut from = from;
        // Somebody may have read it already, such as the last try with a name that was taken.
        from.rewind()?;
        io::copy(&mut from, &mut to)?;
    }
    // The mask of this process may have taken some of it away.
    rustix::fs::fchmod(&to, mode)?;
    let time = Timespec {
        tv_sec: stat.st_mtime as _,
        tv_nsec: stat.st_mtime_nsec as _,
    };
    rustix::fs::futimens(
        &to,
        &Timestamps {
            last_access: time,
            last_modification: time,
        },
    )?;
    let open = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&to));
    rustix::fs::linkat(
        rustix::fs::CWD,
        open,
        &folder,
        name,
        AtFlags::SYMLINK_FOLLOW,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    #[test]
    fn nothing_leads_out() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("key"), "private").unwrap();
        let inside = outside.path().join("inside");
        std::fs::create_dir(&inside).unwrap();
        symlink("..", inside.join("up")).unwrap();
        symlink("../key", inside.join("link")).unwrap();
        let folder = Folder::open(&inside).unwrap();
        for path in ["link", "up/key", "../key", "/etc/passwd"] {
            assert!(folder.file(Path::new(path)).is_err(), "{path}");
        }
        assert_eq!(folder.link(Path::new("link")).unwrap(), Path::new("../key"));
        let from = File::open(outside.path().join("key")).unwrap();
        for path in ["up/new", "../new", "/tmp/new", "..", ""] {
            assert!(folder.copy(Path::new(path), &from).is_err(), "{path}");
            assert!(folder.put_link(Path::new(path), Path::new("x")).is_err());
        }
        assert!(!outside.path().join("new").exists());
    }

    #[test]
    fn a_copy_replaces_nothing_and_keeps_time_and_permission_to_run() {
        let place = tempfile::tempdir().unwrap();
        let path = |name: &str| place.path().join(name);
        std::fs::write(path("tool"), "new").unwrap();
        std::fs::set_permissions(path("tool"), std::fs::Permissions::from_mode(0o4755)).unwrap();
        let from = File::open(path("tool")).unwrap();
        from.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
            .unwrap();
        std::fs::write(path("old"), "old").unwrap();
        symlink("nowhere", path("dangling")).unwrap();

        let folder = Folder::open(place.path()).unwrap();
        for taken in ["old", "dangling"] {
            let error = folder.copy(Path::new(taken), &from).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(std::fs::read(path("old")).unwrap(), b"old");
        assert!(!path("nowhere").exists());

        folder.copy(Path::new("a/b/copy"), &from).unwrap();
        let copy = std::fs::metadata(path("a/b/copy")).unwrap();
        assert_eq!(copy.mode() & 0o7777, 0o755);
        assert_eq!(copy.mtime(), 1_000_000);
        assert_eq!(std::fs::read(path("a/b/copy")).unwrap(), b"new");
    }

    #[test]
    fn a_second_copy_is_as_complete_as_the_first() {
        // In memory, where no file can share its data with another one.
        let place = tempfile::tempdir_in("/dev/shm").unwrap();
        std::fs::write(place.path().join("one"), "new").unwrap();
        let from = File::open(place.path().join("one")).unwrap();
        let folder = Folder::open(place.path()).unwrap();
        folder.copy(Path::new("one"), &from).unwrap_err();
        folder.copy(Path::new("two"), &from).unwrap();
        assert_eq!(std::fs::read(place.path().join("two")).unwrap(), b"new");
    }

    #[test]
    fn on_btrfs_a_copy_shares_its_data() {
        let place = tempfile::tempdir().unwrap();
        let path = place.path().join("original");
        std::fs::write(&path, vec![b'x'; 1024 * 1024]).unwrap();
        let from = File::open(&path).unwrap();
        from.sync_all().unwrap();
        let system = rustix::fs::fstatfs(&from).unwrap().f_type;
        let folder = Folder::open(place.path()).unwrap();
        folder.copy(Path::new("copy"), &from).unwrap();
        let copy = place.path().join("copy");
        assert_eq!(std::fs::metadata(&copy).unwrap().len(), 1024 * 1024);
        let asked = std::process::Command::new("filefrag")
            .arg("-v")
            .arg(&copy)
            .output();
        match asked {
            Ok(answer) if system == 0x9123_683e => {
                let answer = String::from_utf8_lossy(&answer.stdout);
                assert!(answer.contains("shared"), "{answer}");
            }
            _ => eprintln!("NOT TESTED: this folder isn't on Btrfs, or there is no filefrag."),
        }
    }

    #[test]
    fn a_pipe_is_no_file() {
        let place = tempfile::tempdir().unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            place.path().join("pipe"),
            FileType::Fifo,
            Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        let folder = Folder::open(place.path()).unwrap();
        assert!(folder.file(Path::new("pipe")).is_err());
    }
}
