//! The kernel writes its decisions into rings that both sides have in memory. Each has a reader of its own, so even a program
//! that opens thousands of files a second can't fill the ring for refusals with what it may open.

use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::{Doubt, Hook, Thing, load::Table};

/// For more than a hundred of them. What doesn't fit is refused without a note.
pub const ROOM: usize = 1 << 17;

/// One note: the thing, the hook, why it was no clear case, then processes, each with its beginning, its number
/// and its name, then a file, and the program of the first process.
pub const SIZE: usize = PROGRAM + FILE_ROOM;
/// The second ring adds the reason the kernel let it through.
pub const ACCESS_SIZE: usize = SIZE + 8;
pub const DOUBT: usize = 16;
pub const CHAIN: usize = 24;
pub const PROCESS: usize = 32;
pub const PROCESSES: usize = 10;
pub const FILE: usize = CHAIN + PROCESS * PROCESSES;
pub const FILE_ROOM: usize = 256;
pub const PROGRAM: usize = FILE + FILE_ROOM;

/// A note begins with its length. These two bits in it mean that it isn't finished, and that it doesn't count.
const UNFINISHED: u32 = 1 << 31;
const NOTHING: u32 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// 0 for the hooks about code and control, which aren't about a file.
    pub thing: Thing,
    pub what: Hook,
    /// Whether it could be the right program all the same.
    pub doubt: Doubt,
    /// The process itself, then the one that started it, and so on, up to the first one of the computer at most.
    pub processes: Vec<Process>,
    /// The whole way to the file as that process sees it, or for some hooks only its name. It can be cut off, and it is text
    /// of a stranger.
    pub file: PathBuf,
    /// The file that the first process runs, as that process sees it. So in a room of its own, it is what somebody wants it to be. Empty if
    /// the kernel doesn't say it.
    pub program: PathBuf,
}

/// The kernel allowed this operation. The filesystem can still fail it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub note: Refusal,
    pub by: AllowedBy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AllowedBy {
    /// The executable was on the list.
    Program = 1,
    /// A process was allowed, possibly one of the parents.
    Process = 2,
}

#[derive(Debug)]
pub(crate) struct Audit {
    pub ring: Table,
    pub missed: Table,
}

impl Audit {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            ring: Table::ring(ROOM)?,
            missed: Table::list(1, 8)?,
        })
    }

    pub fn reader(&self) -> io::Result<Accesses> {
        Ok(Accesses {
            ring: Refusals::new(self.ring.as_fd())?,
            missed: self.missed.try_clone()?,
        })
    }
}

/// Decisions for protected files only. Names left open to everybody and unrestricted access by root aren't among them.
#[derive(Debug)]
pub struct Accesses {
    ring: Refusals,
    missed: Table,
}

impl AsFd for Accesses {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.ring.as_fd()
    }
}

impl Accesses {
    /// At most one ringful, even when a program is opening files faster than this can read.
    pub fn read(&mut self) -> Vec<Access> {
        self.ring.read_with(access, true)
    }

    /// How many didn't fit since this protection began.
    pub fn missed(&self) -> io::Result<u64> {
        self.missed.first().map(|[count]| count)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Process {
    pub id: i32,
    /// When it began, in hundredths of a second since the computer started, as `/proc/PID/stat` has it. With this, nobody takes a later
    /// process for it.
    pub since: u64,
    /// At most 15 bytes, and every process can change its own.
    pub name: String,
}

impl Process {
    /// Without a thing.
    pub(crate) fn by_itself(&self) -> [u64; 2] {
        [self.since, self.id as u64]
    }

    /// As the programs in the kernel look for it.
    pub(crate) fn key(&self, thing: Thing) -> [u64; 2] {
        [self.since, u64::from(thing) | (self.id as u64) << 32]
    }
}

#[derive(Debug)]
pub struct Refusals {
    ring: OwnedFd,
    /// How far this side has read, in a page of its own.
    read: *mut AtomicU64,
    /// How far the kernel has written, in a page of its own, and then the notes, twice in a row, so that none is ever cut.
    written: *mut AtomicU64,
    page: usize,
}

// SAFETY: Both places belong to this alone, and it reads them with atomic operations.
unsafe impl Send for Refusals {}

impl Refusals {
    pub(crate) fn new(ring: BorrowedFd) -> io::Result<Refusals> {
        let ring = ring.try_clone_to_owned()?;
        // SAFETY: It only asks for a number.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let map = |length, rights, from| {
            let shared = libc::MAP_SHARED;
            let fd = ring.as_raw_fd();
            // SAFETY: A new place in memory, which the kernel chooses.
            match unsafe { libc::mmap(std::ptr::null_mut(), length, rights, shared, fd, from) } {
                libc::MAP_FAILED => Err(io::Error::last_os_error()),
                place => Ok(place.cast::<AtomicU64>()),
            }
        };
        let read = map(page, libc::PROT_READ | libc::PROT_WRITE, 0)?;
        let written = map(page + 2 * ROOM, libc::PROT_READ, page as i64).inspect_err(|_| {
            // SAFETY: Nobody knows of this place yet.
            _ = unsafe { libc::munmap(read.cast(), page) };
        })?;
        Ok(Refusals {
            ring,
            read,
            written,
            page,
        })
    }

    /// Everything that has come since the last time. This never waits: whoever wants to waits until there is something to read
    /// in [`Refusals::as_fd`].
    pub fn read(&mut self) -> Vec<Refusal> {
        self.read_with(refusal, false)
    }

    fn read_with<T>(&mut self, decode: fn(&[u8]) -> Option<T>, bounded: bool) -> Vec<T> {
        let mut found = Vec::new();
        // SAFETY: Both are in memory for as long as this lives. Each note is finished once its length says so, which is asked
        // first, and it isn't overwritten before `read` has gone past it.
        unsafe {
            let mut at = (*self.read).load(Ordering::Acquire);
            let end = bounded.then(|| (*self.written).load(Ordering::Acquire));
            while at < end.unwrap_or_else(|| (*self.written).load(Ordering::Acquire)) {
                let place = self.page + (at as usize & (ROOM - 1));
                let note = self.written.cast::<u8>().add(place);
                let length = (*note.cast::<AtomicU32>()).load(Ordering::Acquire);
                if length & UNFINISHED != 0 {
                    break;
                }
                let size = (length & !NOTHING) as usize;
                if length & NOTHING == 0 {
                    found.extend(decode(std::slice::from_raw_parts(note.add(8), size)));
                }
                at += (size as u64 + 8).next_multiple_of(8);
                (*self.read).store(at, Ordering::Release);
            }
        }
        found
    }
}

impl Drop for Refusals {
    fn drop(&mut self) {
        // SAFETY: Nobody else has these places.
        unsafe {
            libc::munmap(self.read.cast(), self.page);
            libc::munmap(self.written.cast(), self.page + 2 * ROOM);
        }
    }
}

impl AsFd for Refusals {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.ring.as_fd()
    }
}

fn number(note: &[u8], at: usize) -> Option<u64> {
    let bytes = note.get(at..at + 8)?.try_into().ok()?;
    Some(u64::from_ne_bytes(bytes))
}

fn text(bytes: &[u8]) -> &[u8] {
    bytes.split(|byte| *byte == 0).next().unwrap_or_default()
}

fn refusal(note: &[u8]) -> Option<Refusal> {
    let mut processes: Vec<Process> = Vec::new();
    for step in 0..PROCESSES {
        let at = CHAIN + step * PROCESS;
        let id = number(note, at + 8)? as i32;
        // Above the first process there is only the kernel.
        if id == 0 {
            break;
        }
        processes.push(Process {
            id,
            since: number(note, at)?,
            name: String::from_utf8_lossy(text(note.get(at + 16..at + PROCESS)?)).into_owned(),
        });
    }
    Some(Refusal {
        thing: number(note, 0)? as Thing,
        what: *Hook::ALL.get(number(note, 8)? as usize)?,
        doubt: Doubt::of(number(note, DOUBT)?),
        processes,
        file: OsStr::from_bytes(text(note.get(FILE..PROGRAM)?)).into(),
        program: OsStr::from_bytes(text(note.get(PROGRAM..SIZE)?)).into(),
    })
}

fn access(bytes: &[u8]) -> Option<Access> {
    if bytes.len() != ACCESS_SIZE {
        return None;
    }
    let by = match number(bytes, SIZE)? {
        n if n == AllowedBy::Program as u64 => AllowedBy::Program,
        n if n == AllowedBy::Process as u64 => AllowedBy::Process,
        _ => return None,
    };
    let note = refusal(bytes)?;
    (note.what.is_about_a_file() && note.thing != 0 && !note.processes.is_empty())
        .then_some(Access { note, by })
}

#[test]
fn allowed_access_has_a_file_a_caller_and_a_reason() {
    let mut note = [0_u8; ACCESS_SIZE];
    note[0..8].copy_from_slice(&7_u64.to_ne_bytes());
    note[CHAIN + 8..CHAIN + 16].copy_from_slice(&100_u64.to_ne_bytes());
    note[CHAIN + 16..CHAIN + 18].copy_from_slice(b"gh");
    let parent = CHAIN + PROCESS;
    note[parent + 8..parent + 16].copy_from_slice(&42_u64.to_ne_bytes());
    note[parent + 16..parent + 21].copy_from_slice(b"codex");
    note[FILE..FILE + 9].copy_from_slice(b"hosts.yml");
    assert!(access(&note).is_none());
    for by in [AllowedBy::Program, AllowedBy::Process] {
        note[SIZE..].copy_from_slice(&(by as u64).to_ne_bytes());
        let event = access(&note).unwrap();
        assert_eq!(event.by, by);
        assert_eq!((event.note.thing, event.note.what), (7, Hook::Open));
        assert_eq!(event.note.file, PathBuf::from("hosts.yml"));
        assert_eq!(event.note.processes[0].name, "gh");
        assert_eq!(event.note.processes[1].name, "codex");
    }
    assert!(access(&note[..SIZE]).is_none());
    note[8..16].copy_from_slice(&(Hook::LoadCode as u64).to_ne_bytes());
    assert!(access(&note).is_none());
}

#[test]
fn a_note() {
    let mut note = [0_u8; SIZE];
    note[0] = 7;
    note[8] = 1;
    note[DOUBT] = 2;
    for (step, (id, name)) in [(300, "cargo"), (200, "claude"), (1, "systemd")]
        .into_iter()
        .enumerate()
    {
        let at = CHAIN + step * PROCESS;
        note[at..at + 8].copy_from_slice(&500_u64.to_ne_bytes());
        note[at + 8..at + 16].copy_from_slice(&u64::to_ne_bytes(id));
        note[at + 16..at + 16 + name.len()].copy_from_slice(name.as_bytes());
    }
    note[FILE..FILE + 3].copy_from_slice(b"/id");
    note[PROGRAM..PROGRAM + 4].copy_from_slice(b"/cat");
    let refusal = refusal(&note).unwrap();
    assert_eq!((refusal.thing, refusal.what), (7, Hook::Link));
    assert_eq!(refusal.doubt, Doubt::Code);
    let names: Vec<&str> = refusal
        .processes
        .iter()
        .map(|one| one.name.as_str())
        .collect();
    assert_eq!(names, ["cargo", "claude", "systemd"]);
    assert_eq!(refusal.processes[0].since, 500);
    assert_eq!(
        (refusal.file, refusal.program),
        ("/id".into(), "/cat".into())
    );
    assert!(super::refusals::refusal(&note[..100]).is_none());
}
