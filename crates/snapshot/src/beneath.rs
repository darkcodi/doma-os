//! Opening files of a source without ever leaving it. The kernel checks every step of a path, so a link that is
//! swapped in at the last moment doesn't help either.

use rustix::fs::{CWD, FileType, Mode, OFlags, ResolveFlags, fstat, openat2, readlinkat};
use rustix::io::Errno;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// Whether this file may not be copied. See [`never_copy`].
static CLOSED: OnceLock<Question> = OnceLock::new();

type Question = Box<dyn Fn(&File) -> bool + Send + Sync>;

/// For a program that may open more than others, such as protected files: asks this about each file before it is read. What is frozen lies open to
/// every program. The first one counts, for as long as the program runs.
pub fn never_copy(is_closed: impl Fn(&File) -> bool + Send + Sync + 'static) {
    let _ = CLOSED.set(Box::new(is_closed));
}

/// Copies an ordinary file with its mode, unless it [may not be copied](never_copy). An error for a link.
pub fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let folder = Root::open(from.parent().unwrap_or(Path::new("/")))?;
    let mut file = folder.file(from.file_name().unwrap_or_default(), Links::Never)?;
    let mut new = File::create(to)?;
    io::copy(&mut file, &mut new)?;
    new.set_permissions(file.metadata()?.permissions())
}

/// A folder that nothing gets out of.
#[derive(Debug)]
pub(crate) struct Root {
    folder: OwnedFd,
}

/// What to do about symbolic links on the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Links {
    /// Follow the ones that stay inside.
    Inside,
    /// Refuse all of them.
    Never,
}

/// Why a file can't be used.
#[derive(Debug)]
pub(crate) enum Trouble {
    Missing,
    /// The path leaves the folder, by itself or through a link.
    Leaves,
    /// A folder, pipe, socket or device.
    NotAFile,
    Io(io::Error),
}

impl From<Errno> for Trouble {
    fn from(error: Errno) -> Self {
        match error {
            Errno::NOENT | Errno::NOTDIR => Trouble::Missing,
            Errno::XDEV | Errno::LOOP => Trouble::Leaves,
            // What opening a socket or a pipe without the other end reports.
            Errno::NXIO => Trouble::NotAFile,
            other => Trouble::Io(other.into()),
        }
    }
}

impl From<Trouble> for io::Error {
    fn from(trouble: Trouble) -> Self {
        match trouble {
            Trouble::Missing => io::ErrorKind::NotFound.into(),
            Trouble::Leaves => io::Error::other("it leads out of its folder"),
            Trouble::NotAFile => io::Error::other("it isn't a file"),
            Trouble::Io(error) => error,
        }
    }
}

impl Root {
    pub fn open(folder: &Path) -> io::Result<Root> {
        let folder = openat2(
            CWD,
            folder,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::empty(),
        )?;
        Ok(Root { folder })
    }

    /// The same for a folder that isn't a link itself.
    pub fn exactly(folder: &Path) -> io::Result<Root> {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let folder = openat2(CWD, folder, flags, Mode::empty(), ResolveFlags::empty())?;
        Ok(Root { folder })
    }

    /// A folder in here. An error for a link and for everything else that isn't one.
    pub fn folder(&self, name: impl AsRef<Path>) -> io::Result<Root> {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let how = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
        loop {
            match openat2(&self.folder, name.as_ref(), flags, Mode::empty(), how) {
                Err(Errno::AGAIN | Errno::INTR) => {}
                opened => return Ok(Root { folder: opened? }),
            }
        }
    }

    /// For what takes only paths, in this process. It leads here, whatever has this folder's name by now.
    pub fn way(&self) -> PathBuf {
        use std::os::fd::AsRawFd;
        format!("/proc/self/fd/{}", self.folder.as_raw_fd()).into()
    }

    /// Opens an ordinary file to read.
    pub fn file(&self, path: impl AsRef<Path>, links: Links) -> Result<File, Trouble> {
        let mut resolve = ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS;
        if links == Links::Never {
            resolve |= ResolveFlags::NO_SYMLINKS;
        }
        // Without NONBLOCK, opening a pipe that nobody writes to would wait forever.
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let mut tries = 0;
        let file = loop {
            match openat2(&self.folder, path.as_ref(), flags, Mode::empty(), resolve) {
                // The kernel asks to try again if something was renamed while it looked.
                Err(Errno::AGAIN) if tries < 100 => tries += 1,
                other => break other?,
            }
        };
        let stat = fstat(&file)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(Trouble::NotAFile);
        }
        let file = File::from(file);
        match CLOSED.get().is_some_and(|is_closed| is_closed(&file)) {
            true => Err(Trouble::Io(io::Error::other("it is protected"))),
            false => Ok(file),
        }
    }

    /// Where a link points, without following it or any other.
    pub fn link(&self, path: impl AsRef<Path>) -> Result<PathBuf, Trouble> {
        use std::os::unix::ffi::OsStringExt;
        let link = openat2(
            &self.folder,
            path.as_ref(),
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
            // NO_SYMLINKS would refuse the link itself. A link further up can't lead outside either way.
            ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS,
        )?;
        let target = readlinkat(&link, "", Vec::new())?;
        Ok(std::ffi::OsString::from_vec(target.into_bytes()).into())
    }
}

/// `a/./b/../c` as `a/c`. `None` for an absolute path and for one that climbs out of its folder.
pub(crate) fn inside(path: &Path) -> Option<PathBuf> {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => result.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::symlink;

    fn read(file: File) -> String {
        let mut text = String::new();
        { file }.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn links_are_followed_only_while_they_stay_inside() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("key"), "private").unwrap();
        let folder = outside.path().join("profile");
        std::fs::create_dir_all(folder.join("assets")).unwrap();
        std::fs::write(folder.join("assets/a.jpg"), "a").unwrap();
        symlink("assets/a.jpg", folder.join("near")).unwrap();
        symlink("../key", folder.join("far")).unwrap();
        symlink(outside.path().join("key"), folder.join("absolute")).unwrap();
        symlink("..", folder.join("up")).unwrap();
        symlink("loop", folder.join("loop")).unwrap();
        symlink("/proc/self/cwd", folder.join("magic")).unwrap();
        let root = Root::open(&folder).unwrap();

        assert_eq!(read(root.file("assets/a.jpg", Links::Never).unwrap()), "a");
        assert_eq!(read(root.file("near", Links::Inside).unwrap()), "a");
        assert!(matches!(
            root.file("near", Links::Never),
            Err(Trouble::Leaves)
        ));
        for path in ["far", "absolute", "up/key", "../key", "loop", "magic/x"] {
            assert!(
                matches!(root.file(path, Links::Inside), Err(Trouble::Leaves)),
                "{path}"
            );
        }
        assert!(matches!(
            root.file("none", Links::Inside),
            Err(Trouble::Missing)
        ));
        assert_eq!(root.link("far").unwrap(), Path::new("../key"));
    }

    #[test]
    fn only_ordinary_files_are_read() {
        let folder = tempfile::tempdir().unwrap();
        rustix::fs::mknodat(
            CWD,
            folder.path().join("pipe"),
            FileType::Fifo,
            Mode::RUSR | Mode::WUSR,
            0,
        )
        .unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(folder.path().join("socket")).unwrap();
        std::fs::create_dir(folder.path().join("folder")).unwrap();
        let root = Root::open(folder.path()).unwrap();
        for path in ["pipe", "socket", "folder"] {
            // Opening a pipe that nobody writes to must not hang.
            assert!(
                matches!(root.file(path, Links::Inside), Err(Trouble::NotAFile)),
                "{path}"
            );
        }
    }

    #[test]
    fn paths_are_put_in_order_without_climbing_out() {
        assert_eq!(inside(Path::new("a/./b/../c")).unwrap(), Path::new("a/c"));
        assert_eq!(inside(Path::new("a/..")).unwrap(), Path::new(""));
        assert_eq!(inside(Path::new("a/../../b")), None);
        assert_eq!(inside(Path::new("/a")), None);
    }
}
