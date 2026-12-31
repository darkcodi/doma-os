//! Reads files of a project that somebody else has made: never outside of it, never a pipe or a device, and never more than a limit.

use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags, StatxFlags};
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Settings are small. What is longer than this isn't read, and the owner hears that.
pub const LONGEST: u64 = 1 << 20;

/// The folder of a project. A link inside of it may lead to another place in it, because the tools follow it, too. The kernel stops
/// every link that leads out.
pub struct Root {
    pub path: PathBuf,
    folder: OwnedFd,
}

/// What became of reading a file.
#[derive(Debug, PartialEq, Eq)]
pub enum Got {
    Nothing,
    /// The link leads out of the project, to this place.
    Outside(PathBuf),
    TooLong,
    /// It is there, and this program may not open it: it is in a protected folder (docs/PROTECTED_FILES.md), or the project has taken the right
    /// to read it away. A tool that the owner allows more can still open it.
    Refused,
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
    File,
    Folder,
    Link,
    Other,
}

impl Root {
    pub fn open(path: &Path) -> std::io::Result<Root> {
        let path = path.canonicalize()?;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let folder = rustix::fs::open(&path, flags, Mode::empty())?;
        Ok(Root { path, folder })
    }

    fn open_in(&self, at: &Path, flags: OFlags, how: ResolveFlags) -> Result<OwnedFd, Errno> {
        let at = if at.as_os_str().is_empty() {
            Path::new(".")
        } else {
            at
        };
        // The kernel refuses the last two together with a mere place.
        let flags = if flags.contains(OFlags::PATH) {
            flags | OFlags::CLOEXEC
        } else {
            flags | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK
        };
        let how = how | ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS;
        // While anybody on the computer moves a file, the kernel can't say where a `..` in a link leads, and wants to be asked again.
        // Taken for a no, a project could hide something that way.
        loop {
            match rustix::fs::openat2(&self.folder, at, flags, Mode::empty(), how) {
                Err(Errno::AGAIN | Errno::INTR) => std::thread::yield_now(),
                done => return done,
            }
        }
    }

    /// A file, and where it really is if a link inside of the project leads there.
    pub fn read(&self, at: &Path) -> Got {
        let file = match self.open_in(at, OFlags::RDONLY, ResolveFlags::empty()) {
            Ok(file) => file,
            Err(Errno::XDEV) => {
                return Got::Outside(std::fs::read_link(self.path.join(at)).unwrap_or_default());
            }
            Err(Errno::PERM | Errno::ACCESS) => return Got::Refused,
            Err(_) => return Got::Nothing,
        };
        let is_file = rustix::fs::fstat(&file)
            .is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile);
        if !is_file {
            return Got::Nothing;
        }
        let mut bytes = Vec::new();
        match File::from(file).take(LONGEST + 1).read_to_end(&mut bytes) {
            Ok(length) if length as u64 > LONGEST => Got::TooLong,
            Ok(_) => Got::Bytes(bytes),
            Err(_) => Got::Nothing,
        }
    }

    /// Where a file really is, seen from the project, after all links inside of it.
    pub fn real(&self, at: &Path) -> Option<PathBuf> {
        let file = self.open_in(at, OFlags::PATH, ResolveFlags::empty()).ok()?;
        let number = std::os::fd::AsRawFd::as_raw_fd(&file);
        let real = std::fs::read_link(format!("/proc/self/fd/{number}")).ok()?;
        real.strip_prefix(&self.path).ok().map(Path::to_owned)
    }

    /// Whether this is there, wherever a link inside of the project leads.
    pub fn is(&self, at: &Path, what: Is) -> bool {
        let Ok(file) = self.open_in(at, OFlags::PATH, ResolveFlags::empty()) else {
            return false;
        };
        rustix::fs::fstat(&file)
            .is_ok_and(|stat| kind(FileType::from_raw_mode(stat.st_mode)) == what)
    }

    /// What is in a folder, in the order of the alphabet, and at most so much of it. Follows no link.
    pub fn list(&self, at: &Path, most: usize) -> Vec<(OsString, Is)> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY;
        self.list_with(at, most, flags, ResolveFlags::NO_SYMLINKS)
    }

    /// The same, also through a link that stays in the project.
    pub fn list_through(&self, at: &Path, most: usize) -> Vec<(OsString, Is)> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY;
        self.list_with(at, most, flags, ResolveFlags::empty())
    }

    fn list_with(
        &self,
        at: &Path,
        most: usize,
        flags: OFlags,
        how: ResolveFlags,
    ) -> Vec<(OsString, Is)> {
        let Ok(folder) = self.open_in(at, flags, how) else {
            return Vec::new();
        };
        let Ok(entries) = Dir::read_from(&folder) else {
            return Vec::new();
        };
        let mut all: Vec<(OsString, Is)> = entries
            .flatten()
            .filter(|entry| !matches!(entry.file_name().to_bytes(), b"." | b".."))
            .take(most)
            .map(|entry| {
                let name = OsString::from_vec(entry.file_name().to_bytes().to_vec());
                let mut is = entry.file_type();
                if is == FileType::Unknown {
                    let stat =
                        rustix::fs::statat(&folder, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW);
                    is = stat.map_or(FileType::Unknown, |s| FileType::from_raw_mode(s.st_mode));
                }
                (name, kind(is))
            })
            .collect();
        all.sort();
        all
    }

    /// When the file got its content and its place, as the kernel remembers it.
    pub fn times(&self, at: &Path) -> Option<Times> {
        times(&self.folder, at)
    }
}

impl PartialOrd for Is {
    fn partial_cmp(&self, other: &Is) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Is {
    fn cmp(&self, other: &Is) -> std::cmp::Ordering {
        (*self as u8).cmp(&(*other as u8))
    }
}

fn kind(is: FileType) -> Is {
    match is {
        FileType::RegularFile => Is::File,
        FileType::Directory => Is::Folder,
        FileType::Symlink => Is::Link,
        _ => Is::Other,
    }
}

/// Since 1970.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    /// When the file came to this disk. Nobody but the kernel sets it.
    pub born: Duration,
    /// When its content was written. Whoever unpacks an archive sets it to what the archive says.
    pub written: Duration,
    /// When anything about it changed. Nobody but the kernel sets it.
    pub changed: Duration,
}

impl Times {
    /// Whether a program has written the file here, instead of unpacking or copying it together with its time. An archive would have to
    /// name the very moment in which somebody unpacks it.
    pub fn are_from_here(&self) -> bool {
        // The kernel takes some times from a clock that is a few milliseconds late.
        let slack = Duration::from_millis(20);
        self.written + slack >= self.born && self.written <= self.changed + slack
    }
}

pub fn times(folder: impl AsFd, at: &Path) -> Option<Times> {
    let wanted = StatxFlags::BASIC_STATS | StatxFlags::BTIME;
    let stat = rustix::fs::statx(folder, at, AtFlags::SYMLINK_NOFOLLOW, wanted).ok()?;
    if stat.stx_mask & StatxFlags::BTIME.bits() == 0 {
        return None;
    }
    let since = |time: rustix::fs::StatxTimestamp| {
        Duration::new(u64::try_from(time.tv_sec).unwrap_or(0), time.tv_nsec)
    };
    Some(Times {
        born: since(stat.stx_btime),
        written: since(stat.stx_mtime),
        changed: since(stat.stx_ctime),
    })
}

/// What a tool would take from the words of a path in a project's file: relative to `from`, and only if it stays in the project.
pub fn beside(from: &Path, words: &str) -> Option<PathBuf> {
    let words = Path::new(words);
    if words.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for part in from.join(words).components() {
        match part {
            std::path::Component::Normal(name) => out.push(name),
            std::path::Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            _ => {}
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

pub fn is_named(name: &OsStr, names: &[&str]) -> bool {
    names.iter().any(|own| name.as_bytes() == own.as_bytes())
}
