//! Files, reached without ever following a symbolic link, and written so that a crash leaves either the old content or
//! the new one.
//!
//! The names come from a repository that somebody else may have written to. Every path is therefore resolved by the
//! kernel below a folder that is already open, and refused if any part of it is a symbolic link.

use crate::{Error, Result};
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// How the name of an unfinished file begins. See [`is_leftover`].
const DRAFT: &str = ".doma-draft-";

/// Whether this is the name of a file that a crash left behind while a secret was being written.
///
/// Such a file can hold a secret in the clear. Whoever collects files from the home folder for the repository has to
/// leave it out. The next write to the same place removes it.
pub fn is_leftover(file_name: &str) -> bool {
    file_name.starts_with(DRAFT)
}

/// Whether a file may take the place of another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Over {
    Never,
    Anything,
}

/// What is at a path.
pub(crate) enum Found {
    Nothing,
    File(File),
    /// A symbolic link, and where it points.
    Link(String),
    Folder,
    /// A device, a socket or a pipe.
    Other,
}

/// An open folder. Everything else is looked up below it.
#[derive(Debug)]
pub(crate) struct Folder {
    fd: OwnedFd,
    path: PathBuf,
}

impl Folder {
    /// The folder itself may be reached through a symbolic link, because the owner chose it.
    pub fn open(path: &Path) -> Result<Folder> {
        let fd = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| Error::io(path, e))?;
        Ok(Folder {
            fd,
            path: path.to_owned(),
        })
    }

    fn fail(&self, place: &str, error: Errno) -> Error {
        let path = self.path.join(place);
        match error {
            Errno::LOOP => Error::Other(format!(
                "{} passes through a symbolic link, which Doma doesn't follow.",
                path.display()
            )),
            Errno::XDEV => Error::Other(format!("{} is outside its folder.", path.display())),
            Errno::NOTDIR => Error::Other(format!(
                "{} can't exist, because part of its path is a file and not a folder.",
                path.display()
            )),
            error => Error::io(&path, error),
        }
    }

    fn below(&self, place: &str, flags: OFlags) -> rustix::io::Result<OwnedFd> {
        rustix::fs::openat2(
            &self.fd,
            if place.is_empty() { "." } else { place },
            flags | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )
    }

    /// The folder that holds `place`, and the last part of the name. `None` if that folder doesn't exist.
    fn parent<'a>(&self, place: &'a str) -> Result<Option<(OwnedFd, &'a str)>> {
        let (folder, name) = place.rsplit_once('/').unwrap_or(("", place));
        match self.below(folder, OFlags::RDONLY | OFlags::DIRECTORY) {
            Ok(fd) => Ok(Some((fd, name))),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(self.fail(place, error)),
        }
    }

    /// The same, but makes what is missing.
    fn make_parent<'a>(&self, place: &'a str, mode: u32) -> Result<(OwnedFd, &'a str)> {
        if let Some(found) = self.parent(place)? {
            return Ok(found);
        }
        let (folder, name) = place.rsplit_once('/').unwrap_or(("", place));
        let mut at = String::new();
        let mut fd = self
            .below("", OFlags::RDONLY | OFlags::DIRECTORY)
            .map_err(|e| self.fail(place, e))?;
        for part in folder.split('/') {
            match rustix::fs::mkdirat(&fd, part, Mode::from_raw_mode(mode)) {
                Ok(()) => rustix::fs::fsync(&fd).map_err(|e| self.fail(place, e))?,
                Err(Errno::EXIST) => {}
                Err(error) => return Err(self.fail(place, error)),
            }
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(part);
            fd = self
                .below(&at, OFlags::RDONLY | OFlags::DIRECTORY)
                .map_err(|e| self.fail(place, e))?;
        }
        Ok((fd, name))
    }

    pub fn look(&self, place: &str) -> Result<Found> {
        let Some((folder, name)) = self.parent(place)? else {
            return Ok(Found::Nothing);
        };
        // Opening a pipe would wait for the other end, and opening some devices does something.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
        match kind(&folder, name) {
            Err(Errno::NOENT) => return Ok(Found::Nothing),
            Err(error) => return Err(self.fail(place, error)),
            Ok(FileType::RegularFile) => {}
            Ok(FileType::Directory) => return Ok(Found::Folder),
            Ok(FileType::Symlink) => {
                let target = rustix::fs::readlinkat(&folder, name, Vec::new())
                    .map_err(|e| self.fail(place, e))?;
                return match target.into_string() {
                    Ok(target) => Ok(Found::Link(target)),
                    Err(_) => Ok(Found::Other),
                };
            }
            Ok(_) => return Ok(Found::Other),
        }
        match rustix::fs::openat(&folder, name, flags | OFlags::CLOEXEC, Mode::empty()) {
            Ok(fd) => {
                let file = File::from(fd);
                let about = file
                    .metadata()
                    .map_err(|e| Error::io(&self.path.join(place), e))?;
                // It may have been replaced since the look above.
                Ok(if about.is_file() {
                    Found::File(file)
                } else {
                    Found::Other
                })
            }
            Err(Errno::NOENT) => Ok(Found::Nothing),
            Err(error) => Err(self.fail(place, error)),
        }
    }

    /// Starts to write a file. Nothing is visible at `place` before [`Draft::place`]. Folders on the way are made with
    /// `folders` as their mode.
    pub fn draft(&self, place: &str, mode: u32, folders: u32) -> Result<Draft> {
        self.start(place, mode, folders, true)
    }

    /// Not every file system has files without a name. `nameless` is false in the tests for those.
    fn start(&self, place: &str, mode: u32, folders: u32, nameless: bool) -> Result<Draft> {
        let (dir, name) = self.make_parent(place, folders)?;
        let mut draft = Draft {
            temporary: temporary_name(name),
            name: name.to_owned(),
            path: self.path.join(place),
            named: false,
            file: None,
            dir,
        };
        // Whatever an earlier crash left behind for this very place.
        draft.discard()?;
        let mode = Mode::from_raw_mode(mode);
        // A file without a name: if the computer stops now, nothing is left behind.
        let attempt = if nameless {
            rustix::fs::openat(
                &draft.dir,
                ".",
                OFlags::TMPFILE | OFlags::WRONLY | OFlags::CLOEXEC,
                mode,
            )
        } else {
            Err(Errno::OPNOTSUPP)
        };
        let fd = match attempt {
            Ok(fd) => fd,
            Err(Errno::OPNOTSUPP | Errno::ISDIR | Errno::INVAL | Errno::NOENT) => {
                draft.named = true;
                rustix::fs::openat(
                    &draft.dir,
                    draft.temporary.as_str(),
                    OFlags::CREATE
                        | OFlags::EXCL
                        | OFlags::WRONLY
                        | OFlags::NOFOLLOW
                        | OFlags::CLOEXEC,
                    mode,
                )
                .map_err(|e| self.fail(place, e))?
            }
            Err(error) => return Err(self.fail(place, error)),
        };
        // The mode above is cut down by the umask.
        rustix::fs::fchmod(&fd, mode).map_err(|e| self.fail(place, e))?;
        draft.file = Some(File::from(fd));
        Ok(draft)
    }

    /// Puts a symbolic link at `place`. Returns false if something is there and may not go.
    pub fn link(&self, place: &str, target: &str, folders: u32, over: Over) -> Result<bool> {
        let (dir, name) = self.make_parent(place, folders)?;
        let done = match rustix::fs::symlinkat(target, &dir, name) {
            Err(Errno::EXIST) if over == Over::Never => return Ok(false),
            Err(Errno::EXIST) => {
                let temporary = temporary_name(name);
                match rustix::fs::unlinkat(&dir, temporary.as_str(), AtFlags::empty()) {
                    Ok(()) | Err(Errno::NOENT) => {}
                    Err(error) => return Err(self.fail(place, error)),
                }
                rustix::fs::symlinkat(target, &dir, temporary.as_str())
                    .and_then(|()| rustix::fs::renameat(&dir, temporary.as_str(), &dir, name))
                    .inspect_err(|_| {
                        let _ = rustix::fs::unlinkat(&dir, temporary.as_str(), AtFlags::empty());
                    })
            }
            other => other,
        };
        done.and_then(|()| rustix::fs::fsync(&dir))
            .map_err(|e| self.fail(place, e))?;
        Ok(true)
    }

    /// Removes a file or link, and the folders above it that are empty then, down to but without `keep`.
    /// Returns false if there was nothing.
    pub fn remove(&self, place: &str, keep: &str) -> Result<bool> {
        let Some((dir, name)) = self.parent(place)? else {
            return Ok(false);
        };
        match rustix::fs::unlinkat(&dir, name, AtFlags::empty()) {
            Ok(()) => {}
            Err(Errno::NOENT) => return Ok(false),
            Err(error) => return Err(self.fail(place, error)),
        }
        rustix::fs::fsync(&dir).map_err(|e| self.fail(place, e))?;
        let mut folder = place;
        while let Some((above, _)) = folder.rsplit_once('/') {
            folder = above;
            if folder == keep {
                break;
            }
            let Some((dir, name)) = self.parent(folder)? else {
                break;
            };
            match rustix::fs::unlinkat(&dir, name, AtFlags::REMOVEDIR) {
                Ok(()) => {}
                Err(Errno::NOTEMPTY | Errno::EXIST) => break,
                Err(error) => return Err(self.fail(folder, error)),
            }
        }
        Ok(true)
    }

    /// Every ordinary file below `place`, sorted, with its path below this folder. Links are never followed, and names
    /// that aren't text are left out, because Doma can't have written them.
    pub fn files(&self, place: &str) -> Result<Vec<String>> {
        let mut found = Vec::new();
        let mut waiting = vec![place.to_owned()];
        while let Some(folder) = waiting.pop() {
            let fd = match self.below(&folder, OFlags::RDONLY | OFlags::DIRECTORY) {
                Ok(fd) => fd,
                Err(Errno::NOENT | Errno::LOOP | Errno::NOTDIR) => continue,
                Err(error) => return Err(self.fail(&folder, error)),
            };
            let entries = rustix::fs::Dir::read_from(&fd).map_err(|e| self.fail(&folder, e))?;
            for entry in entries {
                let entry = entry.map_err(|e| self.fail(&folder, e))?;
                let Ok(name) = entry.file_name().to_str() else {
                    continue;
                };
                if name == "." || name == ".." {
                    continue;
                }
                let path = if folder.is_empty() {
                    name.to_owned()
                } else {
                    format!("{folder}/{name}")
                };
                let kind = match entry.file_type() {
                    FileType::Unknown => match kind(&fd, name) {
                        Ok(kind) => kind,
                        Err(_) => continue,
                    },
                    kind => kind,
                };
                match kind {
                    FileType::RegularFile => found.push(path),
                    FileType::Directory => waiting.push(path),
                    _ => {}
                }
            }
        }
        found.sort();
        Ok(found)
    }

    /// The names of the folders right below `place`, sorted.
    pub fn folders(&self, place: &str) -> Result<Vec<String>> {
        let fd = match self.below(place, OFlags::RDONLY | OFlags::DIRECTORY) {
            Ok(fd) => fd,
            Err(Errno::NOENT | Errno::LOOP | Errno::NOTDIR) => return Ok(Vec::new()),
            Err(error) => return Err(self.fail(place, error)),
        };
        let mut names = Vec::new();
        for entry in rustix::fs::Dir::read_from(&fd).map_err(|e| self.fail(place, e))? {
            let entry = entry.map_err(|e| self.fail(place, e))?;
            if let Ok(name) = entry.file_name().to_str()
                && name != "."
                && name != ".."
                && matches!(kind(&fd, name), Ok(FileType::Directory))
            {
                names.push(name.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn path_of(&self, place: &str) -> PathBuf {
        self.path.join(place)
    }
}

fn kind(folder: impl AsFd, name: &str) -> rustix::io::Result<FileType> {
    let about = rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(FileType::from_raw_mode(about.st_mode))
}

/// Always the same for one place, so that the next write finds what a crash left behind. Short, so that it fits next to
/// a file whose own name is as long as names can be.
fn temporary_name(name: &str) -> String {
    format!(
        "{DRAFT}{}",
        hex::encode(&Sha256::digest(name.as_bytes())[..8])
    )
}

/// A file that is being written. Dropping it leaves everything as it was.
pub(crate) struct Draft {
    dir: OwnedFd,
    name: String,
    temporary: String,
    path: PathBuf,
    /// Whether the temporary name exists.
    named: bool,
    file: Option<File>,
}

impl Write for Draft {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match &mut self.file {
            Some(file) => file.write(bytes),
            None => Err(io::ErrorKind::NotConnected.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Draft {
    fn discard(&mut self) -> Result<()> {
        match rustix::fs::unlinkat(&self.dir, self.temporary.as_str(), AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => {
                self.named = false;
                Ok(())
            }
            Err(error) => Err(Error::io(&self.path, error)),
        }
    }

    /// Makes the content safe on the disk and then visible in one step. Returns false if something is there already and
    /// may not go.
    pub fn place(mut self, over: Over) -> Result<bool> {
        crate::stops::step().map_err(|e| Error::io(&self.path, e))?;
        let path = self.path.clone();
        self.put(over).map_err(|e| Error::io(&path, e))
    }

    fn put(&mut self, over: Over) -> rustix::io::Result<bool> {
        let Some(file) = self.file.take() else {
            return Err(Errno::BADF);
        };
        rustix::fs::fsync(&file)?;
        let placed = if self.named {
            self.rename(over)?
        } else {
            // The only way to name a file without a name, for a program that isn't root.
            let nameless = format!("/proc/self/fd/{}", rustix::fd::AsRawFd::as_raw_fd(&file));
            let link = |name: &str| {
                rustix::fs::linkat(
                    rustix::fs::CWD,
                    nameless.as_str(),
                    &self.dir,
                    name,
                    AtFlags::SYMLINK_FOLLOW,
                )
            };
            match link(&self.name) {
                Ok(()) => true,
                Err(Errno::EXIST) if over == Over::Never => false,
                Err(Errno::EXIST) => {
                    link(&self.temporary)?;
                    self.named = true;
                    self.rename(over)?
                }
                Err(error) => return Err(error),
            }
        };
        if placed {
            rustix::fs::fsync(&self.dir)?;
        }
        Ok(placed)
    }

    fn rename(&mut self, over: Over) -> rustix::io::Result<bool> {
        let (from, to) = (self.temporary.as_str(), self.name.as_str());
        match over {
            Over::Anything => {
                rustix::fs::renameat(&self.dir, from, &self.dir, to)?;
                self.named = false;
                Ok(true)
            }
            // A second name for the same file, which fails if the name is taken. Dropping the draft takes the first one
            // away. Unlike a rename that replaces nothing, every file system with hard links can do this.
            Over::Never => {
                match rustix::fs::linkat(&self.dir, from, &self.dir, to, AtFlags::empty()) {
                    Ok(()) => Ok(true),
                    Err(Errno::EXIST) => Ok(false),
                    Err(error) => Err(error),
                }
            }
        }
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        if self.named {
            // Nothing to be done if this fails too. The next write to this place tries again.
            let _ = self.discard();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn here() -> (tempfile::TempDir, Folder) {
        let folder = tempfile::tempdir().unwrap();
        let open = Folder::open(folder.path()).unwrap();
        (folder, open)
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_draft_that_is_dropped_changes_nothing() {
        let (dir, folder) = here();
        std::fs::write(dir.path().join("a"), "old").unwrap();
        let mut draft = folder.draft("a", 0o600, 0o700).unwrap();
        draft.write_all(b"half").unwrap();
        assert_eq!(names(dir.path()), ["a"], "nothing is visible while writing");
        drop(draft);
        assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), b"old");
        assert_eq!(names(dir.path()), ["a"]);
    }

    #[test]
    fn a_file_appears_whole_with_its_mode() {
        for nameless in [true, false] {
            let (dir, folder) = here();
            let put = |content: &[u8], over| {
                let mut draft = folder.start("x/y/z", 0o600, 0o700, nameless).unwrap();
                draft.write_all(content).unwrap();
                draft.place(over).unwrap()
            };
            let file = dir.path().join("x/y/z");
            let early = folder.start("x/y/z", 0o600, 0o700, nameless).unwrap();
            assert!(!file.exists(), "nothing is visible before its time");
            drop(early);
            assert!(put(b"new", Over::Never));
            assert_eq!(std::fs::read(&file).unwrap(), b"new");
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&file), 0o600);
            assert_eq!(mode(&dir.path().join("x")) & 0o077, 0);

            assert!(!put(b"no", Over::Never));
            assert_eq!(std::fs::read(&file).unwrap(), b"new");
            assert!(put(b"newer", Over::Anything));
            assert_eq!(std::fs::read(&file).unwrap(), b"newer");
            assert_eq!(names(&dir.path().join("x/y")), ["z"]);
        }
    }

    #[test]
    fn a_draft_with_a_name_goes_when_it_is_dropped() {
        let (dir, folder) = here();
        let mut draft = folder.start("a", 0o600, 0o700, false).unwrap();
        draft.write_all(b"half").unwrap();
        assert!(names(dir.path()).iter().all(|name| is_leftover(name)));
        drop(draft);
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn what_a_crash_left_behind_goes_with_the_next_write() {
        let (dir, folder) = here();
        let left = temporary_name("a");
        assert!(is_leftover(&left));
        std::fs::write(dir.path().join(&left), "a secret, half").unwrap();
        folder.draft("a", 0o600, 0o700).unwrap();
        assert_eq!(names(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn a_name_can_be_as_long_as_names_can_be() {
        let (_dir, folder) = here();
        let name = "n".repeat(255);
        for _ in 0..2 {
            let mut draft = folder.draft(&name, 0o600, 0o700).unwrap();
            draft.write_all(b"x").unwrap();
            assert!(draft.place(Over::Anything).unwrap());
        }
    }

    #[test]
    fn symbolic_links_are_never_followed() {
        let (dir, folder) = here();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("file"), "outside").unwrap();
        symlink(outside.path(), dir.path().join("folder")).unwrap();
        symlink(outside.path().join("file"), dir.path().join("file")).unwrap();

        assert!(folder.look("folder/file").is_err());
        assert!(folder.draft("folder/new", 0o600, 0o700).is_err());
        assert!(folder.draft("folder/deep/new", 0o600, 0o700).is_err());
        assert!(folder.remove("folder/file", "").is_err());
        assert!(matches!(folder.look("file").unwrap(), Found::Link(_)));
        assert!(folder.look("../x").is_err());
        assert!(folder.files("").unwrap().is_empty());
        assert!(folder.files("folder").unwrap().is_empty());

        // The link itself is replaced, and not what it points to.
        let mut draft = folder.draft("file", 0o600, 0o700).unwrap();
        draft.write_all(b"inside").unwrap();
        assert!(draft.place(Over::Anything).unwrap());
        assert_eq!(
            std::fs::read(outside.path().join("file")).unwrap(),
            b"outside"
        );
        assert_eq!(names(outside.path()), ["file"]);
    }

    #[test]
    fn a_pipe_is_not_waited_for() {
        let (dir, folder) = here();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            dir.path().join("pipe"),
            FileType::Fifo,
            Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        assert!(matches!(folder.look("pipe").unwrap(), Found::Other));
        assert!(folder.files("").unwrap().is_empty());
    }

    #[test]
    fn empty_folders_go_with_their_last_file() {
        let (dir, folder) = here();
        for file in ["secrets/home/a/b/c", "secrets/home/a/d"] {
            let draft = folder.draft(file, 0o600, 0o755).unwrap();
            draft.place(Over::Never).unwrap();
        }
        assert!(folder.remove("secrets/home/a/b/c", "secrets").unwrap());
        assert_eq!(folder.files("secrets").unwrap(), ["secrets/home/a/d"]);
        assert!(!dir.path().join("secrets/home/a/b").exists());
        assert!(folder.remove("secrets/home/a/d", "secrets").unwrap());
        assert_eq!(names(dir.path()), ["secrets"]);
        assert!(names(&dir.path().join("secrets")).is_empty());
        assert!(!folder.remove("secrets/home/a/d", "secrets").unwrap());
    }

    #[test]
    fn links_can_be_put_in_place_too() {
        let (dir, folder) = here();
        assert!(folder.link("a/l", "there", 0o700, Over::Never).unwrap());
        assert!(!folder.link("a/l", "elsewhere", 0o700, Over::Never).unwrap());
        assert!(
            folder
                .link("a/l", "elsewhere", 0o700, Over::Anything)
                .unwrap()
        );
        let link = std::fs::read_link(dir.path().join("a/l")).unwrap();
        assert_eq!(link, Path::new("elsewhere"));
        assert_eq!(names(&dir.path().join("a")), ["l"]);
    }

    #[test]
    fn look_reads_from_the_start() {
        let (dir, folder) = here();
        std::fs::write(dir.path().join("a"), "content").unwrap();
        let Found::File(mut file) = folder.look("a").unwrap() else {
            panic!("a file");
        };
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "content");
    }
}
