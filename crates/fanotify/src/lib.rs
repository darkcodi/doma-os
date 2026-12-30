//! Holds a program that opens one of some chosen files, until a service says yes or no.
//!
//! The kernel has this under the name fanotify, and only root may use it. A [`Group`] is one listener. Each file and each
//! folder that it should hear of gets a mark, which belongs to the file itself and not to its name: another link, another
//! place or another mount doesn't change it. The mark on a folder also covers what is right in it, by its name, so a file that
//! was made a moment ago is covered before it has a mark of its own.
//!
//! # What whoever answers has to keep to
//!
//! While an opening waits, the program behind it stands still, and so does everybody who waits for that program. So the thread
//! that reads a [`Group`] answers and does nothing else: it opens no file that could be marked, it takes no lock that another
//! thread holds while that one opens a file, and it writes neither to the journal nor to a bus. What the kernel does when the
//! listener goes is in `tests/kernel.rs`, which `doma-small-vm files` runs on this computer's kernel: once the last descriptor
//! of the group is closed, everything that waited is let through, and there is no protection any more.

mod arrivals;
mod doorman;
mod program;
mod tree;

use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;

pub use arrivals::{Arrival, Arrivals};
pub use doorman::answer_all;
pub use program::{Identity, Person, TakenOver};
pub use tree::{Marked, mark_all};

/// Every opening of the file itself, also to run it.
pub const FILE: u64 = libc::FAN_OPEN_PERM;
/// The same for a folder and for everything right in it.
pub const FOLDER: u64 = libc::FAN_OPEN_PERM | libc::FAN_EVENT_ON_CHILD | libc::FAN_ONDIR;

/// How many bytes one reading takes at most.
const ROOM: usize = 4096;
/// An opening with its process.
const ONE: usize = 32;

/// One listener. All of its marks are gone with its last descriptor.
#[derive(Debug)]
pub struct Group(OwnedFd);

/// Somebody opens a marked file, and stands still until [`Group::answer`].
#[derive(Debug)]
pub struct Opening {
    /// The process, as its number.
    pub pid: i32,
    /// The process itself. Without one it is gone already.
    pub process: Option<OwnedFd>,
    /// What is opened. Whoever reads this descriptor, or opens it as a folder, causes no opening of its own.
    pub file: OwnedFd,
}

impl Opening {
    /// How the kernel calls this opening in [`Group::answer`].
    pub fn number(&self) -> RawFd {
        self.file.as_raw_fd()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Allow,
    /// The program hears "Operation not permitted".
    Refuse,
}

impl Group {
    /// Without a limit for openings that wait, because the kernel lets through whatever doesn't fit any more.
    pub fn new() -> io::Result<Group> {
        Group::with(libc::FAN_UNLIMITED_QUEUE | libc::FAN_UNLIMITED_MARKS)
    }

    /// With other flags than [`Group::new`], for the tests of what they are for.
    pub fn with(flags: u32) -> io::Result<Group> {
        let flags = flags
            | libc::FAN_CLASS_CONTENT
            | libc::FAN_CLOEXEC
            | libc::FAN_NONBLOCK
            | libc::FAN_REPORT_PIDFD;
        let files = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_LARGEFILE | libc::O_NONBLOCK;
        // SAFETY: Two numbers go in, and a new descriptor or an error comes out.
        let fd = unsafe { libc::fanotify_init(flags, files as _) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Nobody else has this descriptor.
        Ok(Group(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// A group that systemd has kept while the service was away.
    pub fn from_store(fd: OwnedFd) -> Group {
        Group(fd)
    }

    /// Marks a file or a folder, without following a link in the last place. This opens nothing.
    pub fn mark(&self, folder: impl AsFd, name: &Path, mask: u64) -> io::Result<()> {
        mark(&self.0, libc::FAN_MARK_ADD, folder.as_fd(), name, mask)
    }

    /// One mark for everything that is reached through a mount. A copy of the mount in another room has none, so this protects
    /// nothing by itself.
    pub fn mark_mount(&self, folder: &Path, mask: u64) -> io::Result<()> {
        let how = libc::FAN_MARK_ADD | libc::FAN_MARK_MOUNT;
        mark(&self.0, how, rustix::fs::CWD, folder, mask)
    }

    /// Marks a file that is open here, whatever its name is by now.
    pub fn mark_open(&self, file: impl AsFd, mask: u64) -> io::Result<()> {
        let file = file.as_fd().as_raw_fd();
        let add = libc::FAN_MARK_ADD;
        // SAFETY: Without a name, the kernel takes the descriptor itself.
        let done =
            unsafe { libc::fanotify_mark(self.0.as_raw_fd(), add, mask, file, std::ptr::null()) };
        match done {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn unmark(&self, folder: impl AsFd, name: &Path, mask: u64) -> io::Result<()> {
        mark(&self.0, libc::FAN_MARK_REMOVE, folder.as_fd(), name, mask)
    }

    /// Takes all marks away, which costs next to nothing, however many they are.
    pub fn unmark_all(&self) -> io::Result<()> {
        mark(
            &self.0,
            libc::FAN_MARK_FLUSH,
            rustix::fs::CWD,
            Path::new("/"),
            0,
        )
    }

    /// Whoever waits for something to read finds [`io::ErrorKind::WouldBlock`] here if somebody else was faster.
    pub fn read(&self) -> io::Result<Vec<Opening>> {
        let mut bytes = Aligned([0; ROOM]);
        let length = rustix::io::read(&self.0, &mut bytes.0)?;
        Ok(openings(&bytes.0[..length]))
    }

    /// Only one opening, so that another thread can go on with the next one.
    pub fn read_one(&self) -> io::Result<Option<Opening>> {
        let mut bytes = Aligned([0; ONE]);
        let length = rustix::io::read(&self.0, &mut bytes.0)?;
        Ok(openings(&bytes.0[..length]).pop())
    }

    /// Lets the program behind an opening go on. That goes well, too, if the program was ended meanwhile.
    /// [`io::ErrorKind::NotFound`] means that this opening has its answer already.
    pub fn answer(&self, number: RawFd, answer: Answer) -> io::Result<()> {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&number.to_ne_bytes());
        let answer = match answer {
            Answer::Allow => libc::FAN_ALLOW,
            Answer::Refuse => libc::FAN_DENY,
        };
        bytes[4..].copy_from_slice(&answer.to_ne_bytes());
        rustix::io::write(&self.0, &bytes)?;
        Ok(())
    }

    /// Answers what an earlier service has read and never answered, and says how many that were.
    ///
    /// The kernel doesn't show such an opening again. But it knows each one only by the number that the descriptor had in
    /// that service, so the next one can go through all numbers below `end`, the limit for descriptors that both have. It
    /// has to do that before it reads anything itself, or it would answer its own openings.
    pub fn answer_what_was_left(&self, end: RawFd, answer: Answer) -> usize {
        (0..end)
            .filter(|number| self.answer(*number, answer).is_ok())
            .count()
    }
}

impl AsFd for Group {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// The kernel writes numbers of eight bytes into it.
#[repr(align(8))]
struct Aligned<const N: usize>([u8; N]);

fn mark(group: &OwnedFd, how: u32, folder: BorrowedFd, name: &Path, mask: u64) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(name.as_os_str().as_bytes())?;
    let how = match how {
        libc::FAN_MARK_FLUSH => how,
        _ => how | libc::FAN_MARK_DONT_FOLLOW,
    };
    // SAFETY: The name ends with a zero, and both descriptors are open for as long as this takes.
    let done = unsafe {
        libc::fanotify_mark(
            group.as_raw_fd(),
            how,
            mask,
            folder.as_raw_fd(),
            name.as_ptr(),
        )
    };
    match done {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn number<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at + N)?.try_into().ok()
}

/// Takes apart what the kernel has written: for each opening its length, the mask, the file and the process, and then what
/// else was asked for, each with its sort and its length.
fn openings(mut bytes: &[u8]) -> Vec<Opening> {
    let mut found = Vec::new();
    while let Some(length) = number(bytes, 0).map(u32::from_ne_bytes) {
        let length = length as usize;
        if length < 24 || length > bytes.len() {
            break;
        }
        let (one, rest) = bytes.split_at(length);
        bytes = rest;
        let head = usize::from(number(one, 6).map_or(24, u16::from_ne_bytes));
        let file = number(one, 16).map_or(-1, RawFd::from_ne_bytes);
        let pid = number(one, 20).map_or(0, i32::from_ne_bytes);
        let mut process = None;
        let mut more = one.get(head..).unwrap_or_default();
        while let Some(length) = number(more, 2).map(u16::from_ne_bytes) {
            let length = usize::from(length);
            if length < 4 || length > more.len() {
                break;
            }
            if more[0] == libc::FAN_EVENT_INFO_TYPE_PIDFD {
                let fd = number(more, 4).map_or(-1, RawFd::from_ne_bytes);
                // SAFETY: The kernel has just opened it for whoever reads.
                process = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) });
            }
            more = &more[length..];
        }
        if file >= 0 {
            // SAFETY: The same.
            let file = unsafe { OwnedFd::from_raw_fd(file) };
            found.push(Opening { pid, process, file });
        }
    }
    found
}
