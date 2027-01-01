//! Folders and files of Firefox, reached without ever following a link. The Firefox in a room writes its own folder itself, and this service may
//! open more than that Firefox can.
//!
//! **Everything that changes something on the disk goes through here,** one step after the other. So the tests can stop before each of them.

use doma_firefox::look::Stamp;
use doma_history::{Error, Root};
use rustix::fs::{FileType, Mode, OFlags, RenameFlags, ResolveFlags, Stat, Timespec, Timestamps};
use rustix::io::Errno;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

/// What a new file is called until it takes the place of the old one. Neither Firefox nor the watch on the profile takes notice of such a name.
const NEW: &str = ".doma-new-";

const NO_LINKS: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_MAGICLINKS);

/// An open folder. A link, something of somebody else and anything that is no file is an error of the kind [`InvalidData`](ErrorKind::InvalidData).
#[derive(Debug)]
pub struct Folder(Root);

/// What stands in the way is no answer. It isn't there, or it can't be used.
fn as_io(error: Error) -> io::Error {
    match error {
        Error::Io { error, .. } => error,
        error => io::Error::new(ErrorKind::InvalidData, error),
    }
}

fn in_the_way(name: &str) -> io::Error {
    let why = format!("{name} is a link, or no file of the owner");
    io::Error::new(ErrorKind::InvalidData, why)
}

pub(super) fn stamp_of(about: &Stat) -> Stamp {
    let nanoseconds = i64::try_from(about.st_mtime_nsec).unwrap_or_default();
    Stamp {
        size: about.st_size.unsigned_abs(),
        changed: about
            .st_mtime
            .saturating_mul(1_000_000_000)
            .saturating_add(nanoseconds),
        inode: about.st_ino,
    }
}

fn is_own(about: &Stat) -> bool {
    about.st_uid == rustix::process::geteuid().as_raw()
}

/// `None`: there is none.
fn found<T>(result: rustix::io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(there) => Ok(Some(there)),
        Err(Errno::NOENT) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl Folder {
    /// The home folder of an account, which may be behind a link itself.
    pub fn home(path: &Path) -> io::Result<Folder> {
        Root::open(path).map(Folder).map_err(as_io)
    }

    /// The same for one that somebody else has opened.
    pub fn of(root: &Root) -> io::Result<Folder> {
        Folder::home(&root.way())
    }

    pub fn again(&self) -> io::Result<Folder> {
        Folder::of(&self.0)
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// Which folder it is, whatever it is called.
    pub fn id(&self) -> io::Result<(u64, u64)> {
        let about = rustix::fs::fstat(&self.0)?;
        Ok((about.st_dev, about.st_ino))
    }

    /// For what takes only paths, in this process.
    pub fn way(&self) -> PathBuf {
        self.0.way()
    }

    /// A folder below this one. `None`: it isn't there.
    pub fn folder(&self, name: &str) -> io::Result<Option<Folder>> {
        let Some(folder) = self.0.folder(name).map_err(as_io)?.map(Folder) else {
            return Ok(None);
        };
        let about = rustix::fs::fstat(&folder.0)?;
        match is_own(&about) {
            true => Ok(Some(folder)),
            false => Err(in_the_way(name)),
        }
    }

    /// The same, and makes what is missing of it. Only the owner can look into a new one.
    pub fn make(&self, name: &str) -> io::Result<Folder> {
        let mut folder = Folder::of(&self.0)?;
        for part in Path::new(name).components() {
            let Component::Normal(part) = part else {
                return Err(ErrorKind::InvalidInput.into());
            };
            let part = part.to_str().ok_or(ErrorKind::InvalidInput)?;
            let next = match folder.folder(part)? {
                Some(there) => there,
                None => {
                    may_go_on()?;
                    match rustix::fs::mkdirat(&folder.0, part, Mode::RWXU) {
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(error) => return Err(error.into()),
                    }
                    folder.folder(part)?.ok_or(ErrorKind::NotFound)?
                }
            };
            folder = next;
        }
        Ok(folder)
    }

    fn open_as(&self, name: &str, flags: OFlags, mode: Mode) -> rustix::io::Result<File> {
        let flags = flags | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        loop {
            // The kernel asks to try again if somebody has renamed a folder at the same moment.
            match rustix::fs::openat2(&self.0, name, flags, mode, NO_LINKS) {
                Err(Errno::AGAIN | Errno::INTR) => {}
                opened => return opened.map(File::from),
            }
        }
    }

    /// Opens a file and says what is open. `None`: there is none, which is something else than one that can't be opened.
    pub fn open(&self, name: &str) -> io::Result<Option<(File, Stamp)>> {
        let file = match self.open_as(name, OFlags::RDONLY, Mode::empty()) {
            Err(Errno::LOOP | Errno::NOTDIR | Errno::XDEV | Errno::NXIO) => {
                return Err(in_the_way(name));
            }
            file => found(file)?,
        };
        let Some(file) = file else { return Ok(None) };
        let about = rustix::fs::fstat(&file)?;
        let is_file = FileType::from_raw_mode(about.st_mode) == FileType::RegularFile;
        match is_file && is_own(&about) {
            true => Ok(Some((file, stamp_of(&about)))),
            false => Err(in_the_way(name)),
        }
    }

    /// Opens a file for its lock and never empties it. Makes one if there is none, and says whether it did.
    pub fn open_to_lock(&self, name: &str) -> io::Result<(File, bool)> {
        let make = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
        loop {
            match self.open_as(name, OFlags::WRONLY, Mode::empty()) {
                Err(Errno::NOENT) => {}
                file => return Ok((file?, false)),
            }
            may_go_on()?;
            match self.open_as(name, make, Mode::RUSR | Mode::WUSR) {
                Err(Errno::EXIST) => {}
                file => return Ok((file?, true)),
            }
        }
    }

    pub fn stat(&self, name: &str) -> io::Result<Option<Stat>> {
        found(self.0.stat(name))
    }

    pub fn has(&self, name: &str) -> io::Result<bool> {
        Ok(self.stat(name)?.is_some())
    }

    pub fn names(&self) -> io::Result<Vec<String>> {
        let names = self.0.names().map_err(as_io)?.into_iter();
        Ok(names.filter_map(|name| name.into_string().ok()).collect())
    }

    /// What a file holds, if it isn't larger than that.
    pub fn read(&self, name: &str, most: usize) -> io::Result<Option<Vec<u8>>> {
        let Some((file, _)) = self.open(name)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(most as u64 + 1).read_to_end(&mut bytes)?;
        match bytes.len() > most {
            true => Err(io::Error::new(ErrorKind::InvalidData, "it is too large")),
            false => Ok(Some(bytes)),
        }
    }

    // What changes something.

    /// Writes a new file beside the place of one, and waits until it is on the disk.
    pub fn prepare(&self, name: &str, bytes: &[u8], mode: u32) -> io::Result<()> {
        self.prepare_from(name, &mut &bytes[..], mode)
    }

    pub fn prepare_from(&self, name: &str, from: &mut dyn Read, mode: u32) -> io::Result<()> {
        // Left behind by somebody who was interrupted.
        self.forget(name)?;
        may_go_on()?;
        let make = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
        let mode = Mode::from_raw_mode(mode);
        let mut file = self.open_as(&new(name), make, mode)?;
        rustix::fs::fchmod(&file, mode)?;
        io::copy(from, &mut file)?;
        file.flush()?;
        file.sync_all()
    }

    /// Whether a new file waits beside the place of this one.
    pub fn prepared(&self, name: &str, most: usize) -> io::Result<Option<Vec<u8>>> {
        self.read(&new(name), most)
    }

    /// Puts it there. Whatever was there is gone afterwards.
    pub fn put(&self, name: &str) -> io::Result<()> {
        self.rename(&new(name), name, RenameFlags::empty())
    }

    /// The same, but never over anything. Says whether it is there now.
    pub fn put_if_free(&self, name: &str) -> io::Result<bool> {
        match self.rename(&new(name), name, RenameFlags::NOREPLACE) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
            done => done.map(|()| true),
        }
    }

    fn rename(&self, from: &str, to: &str, how: RenameFlags) -> io::Result<()> {
        may_go_on()?;
        rustix::fs::renameat_with(&self.0, from, &self.0, to, how)?;
        Ok(())
    }

    /// The new file isn't wanted any more.
    pub fn forget(&self, name: &str) -> io::Result<()> {
        self.remove(&new(name))
    }

    /// Removes a file, if it is there.
    pub fn remove(&self, name: &str) -> io::Result<()> {
        if self.has(name)? {
            may_go_on()?;
            self.0.remove(name).map_err(as_io)?;
        }
        Ok(())
    }

    /// Removes a folder with everything in it.
    pub fn remove_all(&self, name: &str) -> io::Result<()> {
        may_go_on()?;
        self.0.remove_all(name).map_err(as_io)
    }

    /// Removes all new files that never got to their place.
    pub fn sweep(&self) -> io::Result<()> {
        for name in self.names()? {
            if name.starts_with(NEW) {
                self.remove(&name)?;
            }
        }
        Ok(())
    }

    /// Waits until the names in here are on the disk.
    pub fn sync(&self) -> io::Result<()> {
        may_go_on()?;
        Ok(rustix::fs::fsync(&self.0)?)
    }

    /// Replaces a file in one step, and returns once that would survive a power cut.
    pub fn replace(&self, name: &str, bytes: &[u8], mode: u32) -> io::Result<()> {
        self.prepare(name, bytes, mode)?;
        self.put(name)?;
        self.sync()
    }
}

fn new(name: &str) -> String {
    format!("{NEW}{name}")
}

/// As if nobody had ever written it.
pub(super) fn make_ageless(file: &File) -> io::Result<()> {
    let never = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let times = Timestamps {
        last_access: never,
        last_modification: never,
    };
    Ok(rustix::fs::futimens(file, &times)?)
}

/// Before each step on the disk. Only a test ever stops here.
pub(super) fn may_go_on() -> io::Result<()> {
    #[cfg(test)]
    cuts::next()?;
    Ok(())
}

/// The computer stops before a step, and after that nothing gets to the disk any more. Or something else happens right then.
#[cfg(test)]
pub(super) mod cuts {
    use std::cell::{Cell, RefCell};
    use std::io;

    type Work = Box<dyn FnOnce()>;

    thread_local! {
        static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
        static MEANWHILE: RefCell<Option<(usize, Work)>> = const { RefCell::new(None) };
    }

    /// After so many steps. `None`: it doesn't.
    pub fn stop_after(steps: Option<usize>) {
        LEFT.set(steps);
    }

    /// Whether it has stopped.
    pub fn is_over() -> bool {
        LEFT.get() == Some(0)
    }

    /// Somebody else does this after so many steps.
    pub fn meanwhile(steps: usize, work: impl FnOnce() + 'static) {
        MEANWHILE.set(Some((steps, Box::new(work))));
    }

    /// Whether that is still to come. Then it never does.
    pub fn never_came() -> bool {
        MEANWHILE.take().is_some()
    }

    pub fn next() -> io::Result<()> {
        match MEANWHILE.take() {
            Some((0, work)) => work(),
            Some((steps, work)) => MEANWHILE.set(Some((steps - 1, work))),
            None => {}
        }
        let left = LEFT.get();
        match left {
            None => Ok(()),
            Some(0) => Err(io::Error::other("the computer has stopped")),
            Some(steps) => {
                LEFT.set(Some(steps - 1));
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    fn kind<T: std::fmt::Debug>(result: io::Result<T>) -> ErrorKind {
        result.unwrap_err().kind()
    }

    #[test]
    fn a_link_is_no_file_and_no_folder() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("prefs.js"), "private").unwrap();
        for (name, to) in [
            ("folder", outside.path().to_owned()),
            ("prefs.js", outside.path().join("prefs.js")),
            (".parentlock", outside.path().join("new")),
        ] {
            symlink(to, dir.path().join(name)).unwrap();
        }
        let folder = Folder::home(dir.path()).unwrap();
        assert_eq!(kind(folder.folder("folder")), ErrorKind::InvalidData);
        assert_eq!(kind(folder.make("folder/more")), ErrorKind::InvalidData);
        assert_eq!(kind(folder.open("prefs.js")), ErrorKind::InvalidData);
        assert!(folder.open_to_lock(".parentlock").is_err());
        assert!(folder.open("nothing").unwrap().is_none());
        assert!(folder.folder("nothing").unwrap().is_none());
        // It takes the place of the link, and what is behind that stays.
        folder.replace("prefs.js", b"mine", 0o600).unwrap();
        assert_eq!(folder.read("prefs.js", 10).unwrap().unwrap(), b"mine");
        let there = std::fs::read(outside.path().join("prefs.js")).unwrap();
        assert_eq!(there, b"private");
        assert!(!outside.path().join("new").exists());
        assert!(!outside.path().join("more").exists());
    }

    #[test]
    fn nobody_waits_for_a_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("prefs.js");
        let mode = Mode::from_raw_mode(0o600);
        rustix::fs::mknodat(rustix::fs::CWD, &pipe, FileType::Fifo, mode, 0).unwrap();
        let folder = Folder::home(dir.path()).unwrap();
        assert_eq!(kind(folder.open("prefs.js")), ErrorKind::InvalidData);
    }

    #[test]
    fn a_new_file_is_only_for_the_owner_and_replaces_nothing_by_accident() {
        let dir = tempfile::tempdir().unwrap();
        let home = Folder::home(dir.path()).unwrap();
        let folder = home.make("a/b").unwrap();
        let mode = |path: &str| {
            let about = dir.path().join(path).metadata().unwrap();
            about.permissions().mode() & 0o777
        };
        assert_eq!((mode("a"), mode("a/b")), (0o700, 0o700));
        folder.prepare("list", b"one", 0o600).unwrap();
        assert!(!folder.has("list").unwrap());
        assert!(folder.put_if_free("list").unwrap());
        folder.prepare("list", b"two", 0o600).unwrap();
        assert!(!folder.put_if_free("list").unwrap());
        assert_eq!(folder.read("list", 10).unwrap().unwrap(), b"one");
        assert_eq!(mode("a/b/list"), 0o600);
        folder.sweep().unwrap();
        assert_eq!(folder.names().unwrap(), ["list"]);
        assert_eq!(kind(folder.read("list", 2)), ErrorKind::InvalidData);
    }

    #[test]
    fn a_lock_file_is_never_emptied() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::home(dir.path()).unwrap();
        let (file, is_new) = folder.open_to_lock(".parentlock").unwrap();
        assert!(is_new);
        make_ageless(&file).unwrap();
        let path = dir.path().join(".parentlock");
        assert_eq!(path.metadata().unwrap().mtime(), 0);
        std::fs::write(&path, "x").unwrap();
        assert!(!folder.open_to_lock(".parentlock").unwrap().1);
        assert_eq!(std::fs::read(&path).unwrap(), b"x");
    }
}
