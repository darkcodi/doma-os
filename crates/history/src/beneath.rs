//! Files in the repository and in Git's own folder, reached without ever being led out of there.
//!
//! **Every program of the owner can write in both,** and the profile service, which works there, may open more than they can
//! (docs/PROTECTED_FILES.md). So a link leads nowhere, whoever made it and whenever: the kernel resolves each name below a folder that is
//! open already, and refuses links on the way. Files are replaced, and never written into.
//!
//! Only `git` gets paths. It runs with the rights of any other program.

use crate::error::{Error, Result, at, at_os};
use rustix::fs::{
    AtFlags, CWD, Dir, FileType, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags, Stat,
};
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

const NO_LINKS: ResolveFlags = ResolveFlags::NO_SYMLINKS.union(ResolveFlags::NO_MAGICLINKS);
const BENEATH: ResolveFlags = ResolveFlags::BENEATH.union(ResolveFlags::NO_MAGICLINKS);
const FOLDER: OFlags = OFlags::DIRECTORY.union(OFlags::RDONLY);
/// Opening a pipe would wait for the other end, and opening some devices does something.
const FILE: OFlags = OFlags::NONBLOCK.union(OFlags::NOCTTY);

/// An open folder. Everything else is looked up below it.
#[derive(Debug)]
pub struct Root {
    folder: OwnedFd,
    /// What it was called when it was opened, for messages and for `git`.
    path: PathBuf,
}

fn open(
    from: impl AsFd,
    name: &Path,
    flags: OFlags,
    mode: u32,
    how: ResolveFlags,
) -> rustix::io::Result<OwnedFd> {
    let name = match name.as_os_str().is_empty() {
        true => Path::new("."),
        false => name,
    };
    // A mode without a file to make is an error.
    let mode = Mode::from_raw_mode(mode);
    loop {
        // The kernel asks to try again if somebody renamed a folder at the same moment.
        match rustix::fs::openat2(&from, name, flags | OFlags::CLOEXEC, mode, how) {
            Err(Errno::AGAIN | Errno::INTR) => {}
            opened => return opened,
        }
    }
}

impl Root {
    /// The owner chose this folder, so it may be a link or behind one.
    pub fn open(path: &Path) -> Result<Root> {
        Root::with(path, ResolveFlags::empty())
    }

    /// A folder whose path has no links, because Git has followed them already.
    pub(crate) fn exactly(path: &Path) -> Result<Root> {
        Root::with(path, NO_LINKS)
    }

    fn with(path: &Path, how: ResolveFlags) -> Result<Root> {
        let folder = open(CWD, path, FOLDER, 0, how).map_err(|e| fail(path, e))?;
        Ok(Root {
            folder,
            path: path.into(),
        })
    }

    pub(crate) fn again(&self) -> Result<Root> {
        let folder = self.folder.try_clone().map_err(at(&self.path))?;
        Ok(Root {
            folder,
            path: self.path.clone(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// For what takes only paths, in this process. It leads here, wherever the folder is by now.
    pub(crate) fn way(&self) -> PathBuf {
        format!("/proc/self/fd/{}", self.folder.as_raw_fd()).into()
    }

    fn fail(&self, name: impl AsRef<Path>, error: Errno) -> Error {
        fail(&self.path.join(name), error)
    }

    pub(crate) fn is(&self, other: &Root) -> Result<bool> {
        let about = |root: &Root| rustix::fs::fstat(&root.folder).map_err(at_os(&root.path));
        let (one, two) = (about(self)?, about(other)?);
        Ok((one.st_dev, one.st_ino) == (two.st_dev, two.st_ino))
    }

    // Folders.

    /// `None` if it isn't there. [`Error::InTheWay`] for a link and everything else that isn't a folder.
    pub fn folder(&self, name: impl AsRef<Path>) -> Result<Option<Root>> {
        let name = name.as_ref();
        match open(&self.folder, name, FOLDER, 0, BENEATH | NO_LINKS) {
            Ok(folder) => Ok(Some(Root {
                folder,
                path: self.path.join(name),
            })),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(self.fail(name, error)),
        }
    }

    /// The folder that something is in, and its name there.
    pub(crate) fn parent<'n>(&self, name: &'n Path) -> Result<Option<(Root, &'n OsStr)>> {
        let folder = self.folder(name.parent().unwrap_or(Path::new("")))?;
        Ok(folder.map(|folder| (folder, name.file_name().unwrap_or_default())))
    }

    /// Opens a folder, and makes what is missing of it.
    pub(crate) fn make(&self, name: impl AsRef<Path>) -> Result<Root> {
        let name = name.as_ref();
        if let Some(there) = self.folder(name)? {
            return Ok(there);
        }
        let mut folder = self.again()?;
        for part in name.components() {
            let Component::Normal(part) = part else {
                return Err(self.fail(name, Errno::INVAL));
            };
            folder.add_folder(part, 0o777)?;
            let next = folder.folder(part)?;
            folder = next.ok_or_else(|| self.fail(name, Errno::NOENT))?;
        }
        Ok(folder)
    }

    /// Whether it is new.
    pub(crate) fn add_folder(&self, name: impl AsRef<Path>, mode: u32) -> Result<bool> {
        let name = name.as_ref();
        match rustix::fs::mkdirat(&self.folder, name, Mode::from_raw_mode(mode)) {
            Ok(()) => Ok(true),
            Err(Errno::EXIST) => Ok(false),
            Err(error) => Err(self.fail(name, error)),
        }
    }

    /// An empty folder of Doma's own, whatever had its name. Of a link, only the link goes.
    pub(crate) fn fresh(&self, name: &str) -> Result<Root> {
        match self.folder(name) {
            Ok(Some(there)) => {
                there.clear()?;
                return Ok(there);
            }
            Ok(None) => {}
            Err(Error::InTheWay(_)) => _ = self.remove(name)?,
            Err(error) => return Err(error),
        }
        self.make(name)
    }

    /// Removes everything in here.
    pub(crate) fn clear(&self) -> Result<()> {
        for name in self.names()? {
            self.remove_all(&name)?;
        }
        Ok(())
    }

    /// Removes a file, a link or a folder with everything in it.
    pub(crate) fn remove_all(&self, name: impl AsRef<Path>) -> Result<()> {
        let name = name.as_ref();
        let is_folder = self
            .stat(name)
            .is_ok_and(|about| kind(&about) == FileType::Directory);
        if !is_folder {
            return self.remove(name).map(|_| ());
        }
        // The library follows no link either, neither here nor further down.
        match std::fs::remove_dir_all(self.way().join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(at(self.path.join(name))(e)),
            _ => Ok(()),
        }
    }

    pub(crate) fn names(&self) -> Result<Vec<OsString>> {
        let mut names = Vec::new();
        for entry in Dir::read_from(&self.folder).map_err(at_os(&self.path))? {
            let entry = entry.map_err(at_os(&self.path))?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                names.push(OsStr::from_bytes(name).to_owned());
            }
        }
        Ok(names)
    }

    /// Waits until the names in here are on the disk.
    pub(crate) fn sync(&self) -> Result<()> {
        rustix::fs::fsync(&self.folder).map_err(at_os(&self.path))
    }

    // What is in this very folder.

    /// About a link itself, and not about where it leads.
    pub(crate) fn stat(&self, name: impl AsRef<Path>) -> rustix::io::Result<Stat> {
        rustix::fs::statat(&self.folder, name.as_ref(), AtFlags::SYMLINK_NOFOLLOW)
    }

    pub(crate) fn has(&self, name: impl AsRef<Path>) -> bool {
        self.stat(name).is_ok()
    }

    fn file(
        &self,
        name: &Path,
        flags: OFlags,
        mode: u32,
        how: ResolveFlags,
    ) -> Result<Option<File>> {
        let file = match open(&self.folder, name, flags | FILE, mode, BENEATH | how) {
            Ok(file) => file,
            Err(Errno::NOENT) => return Ok(None),
            Err(error) => return Err(self.fail(name, error)),
        };
        let about = rustix::fs::fstat(&file).map_err(|e| self.fail(name, e))?;
        match kind(&about) {
            FileType::RegularFile => Ok(Some(file.into())),
            _ => Err(Error::InTheWay(self.path.join(name))),
        }
    }

    /// Opens a file to read it. `None` if there is none.
    pub(crate) fn read_file(&self, name: impl AsRef<Path>) -> Result<Option<File>> {
        self.file(name.as_ref(), OFlags::RDONLY, 0, NO_LINKS)
    }

    /// What a file holds. `None` if there is none.
    pub fn read(&self, name: impl AsRef<Path>) -> Result<Option<Vec<u8>>> {
        let file = self.read_file(&name)?;
        self.whole(name.as_ref(), file)
    }

    /// The same for a file of the owner's profile, which may be a link to another one in there.
    pub fn read_linked(&self, name: impl AsRef<Path>) -> Result<Option<Vec<u8>>> {
        let how = ResolveFlags::NO_MAGICLINKS;
        let file = self.file(name.as_ref(), OFlags::RDONLY, 0, how)?;
        self.whole(name.as_ref(), file)
    }

    fn whole(&self, name: &Path, file: Option<File>) -> Result<Option<Vec<u8>>> {
        let Some(mut file) = file else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(at(self.path.join(name)))?;
        Ok(Some(bytes))
    }

    /// Makes a new file. An error if there is anything with this name.
    pub(crate) fn create(&self, name: impl AsRef<Path>, mode: u32) -> Result<File> {
        let name = name.as_ref();
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
        let file = open(&self.folder, name, flags, mode, BENEATH | NO_LINKS);
        Ok(file.map_err(|e| self.fail(name, e))?.into())
    }

    /// Writes a file, so that there is the old one or the new one at any moment.
    pub fn replace(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let new = format!("{name}.new");
        // Left behind by somebody who was interrupted.
        self.remove(&new)?;
        let mut file = self.create(&new, 0o666)?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(at(self.path.join(&new)))?;
        self.rename(&new, self, name, RenameFlags::empty())
            .map_err(|e| self.fail(name, e))?;
        self.sync()
    }

    /// Waits for everybody else who wants this lock. It ends with the file, or with the program.
    pub fn lock(&self, name: &str) -> Result<File> {
        let flags = OFlags::WRONLY | OFlags::CREATE;
        let lock = self.file(name.as_ref(), flags, 0o666, NO_LINKS)?;
        let lock = lock.ok_or_else(|| self.fail(name, Errno::NOENT))?;
        rustix::fs::flock(&lock, FlockOperation::LockExclusive).map_err(|e| self.fail(name, e))?;
        Ok(lock)
    }

    /// Removes a file or link. Returns whether there was one.
    pub(crate) fn remove(&self, name: impl AsRef<Path>) -> Result<bool> {
        let name = name.as_ref();
        match rustix::fs::unlinkat(&self.folder, name, AtFlags::empty()) {
            Ok(()) => Ok(true),
            Err(Errno::NOENT) => Ok(false),
            Err(error) => Err(at_os(self.path.join(name))(error)),
        }
    }

    pub(crate) fn rename(
        &self,
        old: impl AsRef<Path>,
        to: &Root,
        new: impl AsRef<Path>,
        how: RenameFlags,
    ) -> rustix::io::Result<()> {
        rustix::fs::renameat_with(&self.folder, old.as_ref(), &to.folder, new.as_ref(), how)
    }

    pub(crate) fn link(&self, leads_to: &[u8], name: impl AsRef<Path>) -> Result<()> {
        let name = name.as_ref();
        rustix::fs::symlinkat(OsStr::from_bytes(leads_to), &self.folder, name)
            .map_err(|e| self.fail(name, e))
    }
}

impl AsFd for Root {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.folder.as_fd()
    }
}

pub(crate) fn kind(about: &Stat) -> FileType {
    FileType::from_raw_mode(about.st_mode)
}

fn fail(path: &Path, error: Errno) -> Error {
    match error {
        // A link, something else than a folder on the way, or a pipe that nobody reads.
        Errno::LOOP | Errno::NOTDIR | Errno::ISDIR | Errno::XDEV | Errno::NXIO => {
            Error::InTheWay(path.into())
        }
        error => at_os(path)(error),
    }
}

/// A folder that goes away with everything in it.
#[derive(Debug)]
pub(crate) struct Passing {
    around: Root,
    name: String,
    pub(crate) root: Root,
}

impl Passing {
    /// A new folder that only this user can look into.
    pub(crate) fn new(around: &Root) -> Result<Passing> {
        let mut number = 1;
        let name = loop {
            let name = format!("store-{number}");
            if around.add_folder(&name, 0o700)? {
                break name;
            }
            number += 1;
        };
        let root = around.folder(&name)?;
        Ok(Passing {
            root: root.ok_or_else(|| around.fail(&name, Errno::NOENT))?,
            around: around.again()?,
            name,
        })
    }
}

impl Drop for Passing {
    fn drop(&mut self) {
        // Whoever has the next turn removes what is left.
        let _ = self.around.remove_all(&self.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_link_leads_nowhere_whatever_happens_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let (inside, outside) = (dir.path().join("in"), dir.path().join("out"));
        for folder in [&inside, &outside, &outside.join("deep")] {
            std::fs::create_dir(folder).unwrap();
        }
        std::fs::write(outside.join("file"), "private").unwrap();
        for (name, to) in [
            ("folder", "../out"),
            ("file", "../out/file"),
            ("new", "../out/new"),
        ] {
            symlink(to, inside.join(name)).unwrap();
        }
        let root = Root::open(&inside).unwrap();
        let refused = |what: Result<()>| {
            assert!(matches!(what, Err(Error::InTheWay(_))), "{what:?}");
        };
        refused(root.folder("folder").map(|_| ()));
        refused(root.folder("folder/deep").map(|_| ()));
        refused(root.make("folder/other").map(|_| ()));
        refused(root.read("file").map(|_| ()));
        refused(root.read_linked("file").map(|_| ()));
        refused(root.lock("file").map(|_| ()));
        refused(root.lock("new").map(|_| ()));
        assert!(root.create("new", 0o600).is_err());

        root.replace("file", b"mine").unwrap();
        assert_eq!(root.read("file").unwrap().unwrap(), b"mine");
        std::fs::create_dir(inside.join("full")).unwrap();
        symlink("../../out", inside.join("full/link")).unwrap();
        symlink("../../out/file", inside.join("full/other")).unwrap();
        assert_eq!(root.fresh("full").unwrap().names().unwrap().len(), 0);
        assert_eq!(root.fresh("folder").unwrap().names().unwrap().len(), 0);
        root.remove("new").unwrap();

        let mut there = Root::open(&outside).unwrap().names().unwrap();
        there.sort();
        assert_eq!(there, ["deep", "file"]);
        assert_eq!(std::fs::read(outside.join("file")).unwrap(), b"private");
    }

    #[test]
    fn a_link_to_another_file_of_the_profile_is_fine_where_the_owner_may_have_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), "a").unwrap();
        symlink("a", dir.path().join("b")).unwrap();
        let root = Root::open(dir.path()).unwrap();
        assert_eq!(root.read_linked("b").unwrap().unwrap(), b"a");
        assert!(root.read("b").is_err());
        assert_eq!(root.read("c").unwrap(), None);
    }

    #[test]
    fn nobody_waits_for_a_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("pipe");
        rustix::fs::mknodat(CWD, &pipe, FileType::Fifo, Mode::from_raw_mode(0o600), 0).unwrap();
        let root = Root::open(dir.path()).unwrap();
        assert!(matches!(root.read("pipe"), Err(Error::InTheWay(_))));
        assert!(matches!(root.lock("pipe"), Err(Error::InTheWay(_))));
    }

    #[test]
    fn a_passing_folder_goes_and_its_neighbours_stay() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::open(dir.path()).unwrap();
        let (one, two) = (Passing::new(&root).unwrap(), Passing::new(&root).unwrap());
        one.root.make("a/b").unwrap();
        one.root.replace("c", b"c").unwrap();
        drop(one);
        assert_eq!(root.names().unwrap(), ["store-2"]);
        drop(two);
        assert!(root.names().unwrap().is_empty());
    }
}
