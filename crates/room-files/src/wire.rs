//! The language of `/dev/fuse`, as in `linux/fuse.h`: only what the kernel sends to us and what we answer.
//!
//! Done here and not by a library, because nobody else passes on that an app has been killed while it waits for an answer.

use rustix::io::Errno;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

/// The largest read and write.
pub const MOST: usize = 1 << 20;
pub const IN_HEADER: usize = 40;
pub const OUT_HEADER: usize = 16;

pub mod op {
    pub const LOOKUP: u32 = 1;
    pub const FORGET: u32 = 2;
    pub const GETATTR: u32 = 3;
    pub const SETATTR: u32 = 4;
    pub const READLINK: u32 = 5;
    pub const SYMLINK: u32 = 6;
    pub const MKNOD: u32 = 8;
    pub const MKDIR: u32 = 9;
    pub const UNLINK: u32 = 10;
    pub const RMDIR: u32 = 11;
    pub const RENAME: u32 = 12;
    pub const LINK: u32 = 13;
    pub const OPEN: u32 = 14;
    pub const READ: u32 = 15;
    pub const WRITE: u32 = 16;
    pub const STATFS: u32 = 17;
    pub const RELEASE: u32 = 18;
    pub const FSYNC: u32 = 20;
    pub const SETXATTR: u32 = 21;
    pub const GETXATTR: u32 = 22;
    pub const LISTXATTR: u32 = 23;
    pub const REMOVEXATTR: u32 = 24;
    pub const FLUSH: u32 = 25;
    pub const INIT: u32 = 26;
    pub const OPENDIR: u32 = 27;
    pub const READDIR: u32 = 28;
    pub const RELEASEDIR: u32 = 29;
    pub const FSYNCDIR: u32 = 30;
    pub const GETLK: u32 = 31;
    pub const SETLK: u32 = 32;
    pub const SETLKW: u32 = 33;
    pub const ACCESS: u32 = 34;
    pub const CREATE: u32 = 35;
    pub const INTERRUPT: u32 = 36;
    pub const DESTROY: u32 = 38;
    pub const IOCTL: u32 = 39;
    pub const BATCH_FORGET: u32 = 42;
    pub const FALLOCATE: u32 = 43;
    pub const READDIRPLUS: u32 = 44;
    pub const RENAME2: u32 = 45;
    pub const LSEEK: u32 = 46;
    pub const COPY_FILE_RANGE: u32 = 47;
}

/// What we ask for at the start, if the kernel has it.
///
/// Not the cache for writing (`WRITEBACK_CACHE`): with it, the kernel believes only its own size of a file, and an app would
/// never see what another program has added to it.
pub mod init {
    pub const ASYNC_READ: u32 = 1 << 0;
    pub const POSIX_LOCKS: u32 = 1 << 1;
    pub const ATOMIC_O_TRUNC: u32 = 1 << 3;
    pub const BIG_WRITES: u32 = 1 << 5;
    pub const FLOCK_LOCKS: u32 = 1 << 10;
    pub const AUTO_INVAL_DATA: u32 = 1 << 12;
    pub const DO_READDIRPLUS: u32 = 1 << 13;
    pub const READDIRPLUS_AUTO: u32 = 1 << 14;
    pub const ASYNC_DIO: u32 = 1 << 15;
    pub const PARALLEL_DIROPS: u32 = 1 << 18;
    pub const MAX_PAGES: u32 = 1 << 22;
    pub const HANDLE_KILLPRIV_V2: u32 = 1 << 28;

    pub const WANTED: u32 = ASYNC_READ
        | POSIX_LOCKS
        | ATOMIC_O_TRUNC
        | BIG_WRITES
        | FLOCK_LOCKS
        | AUTO_INVAL_DATA
        | DO_READDIRPLUS
        | READDIRPLUS_AUTO
        | ASYNC_DIO
        | PARALLEL_DIROPS
        | MAX_PAGES
        | HANDLE_KILLPRIV_V2;
}

/// What a `SETATTR` changes.
pub mod set {
    pub const MODE: u32 = 1 << 0;
    pub const UID: u32 = 1 << 1;
    pub const GID: u32 = 1 << 2;
    pub const SIZE: u32 = 1 << 3;
    pub const ATIME: u32 = 1 << 4;
    pub const MTIME: u32 = 1 << 5;
    pub const FH: u32 = 1 << 6;
    pub const ATIME_NOW: u32 = 1 << 7;
    pub const MTIME_NOW: u32 = 1 << 8;
}

pub const FOPEN_KEEP_CACHE: u32 = 1 << 1;
pub const FOPEN_NOFLUSH: u32 = 1 << 5;
/// In a lock: it is one of `flock`, and not of `fcntl`.
pub const LK_FLOCK: u32 = 1;

/// One request, as it came.
#[derive(Debug, Clone, Copy)]
pub struct Header {
    pub opcode: u32,
    pub unique: u64,
    pub node: u64,
    /// The thread that waits, or 0.
    pub thread: u32,
}

/// Reads the pieces of a request one after the other.
#[derive(Clone, Copy)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn header(&mut self) -> Result<Header, Errno> {
        let _length = self.u32()?;
        let opcode = self.u32()?;
        let unique = self.u64()?;
        let node = self.u64()?;
        let (_uid, _gid) = (self.u32()?, self.u32()?);
        let thread = self.u32()?;
        self.u32()?;
        Ok(Header {
            opcode,
            unique,
            node,
            thread,
        })
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Errno> {
        let (first, rest) = self.0.split_at_checked(n).ok_or(Errno::INVAL)?;
        self.0 = rest;
        Ok(first)
    }

    pub fn u32(&mut self) -> Result<u32, Errno> {
        let bytes = self.take(4)?;
        Ok(u32::from_ne_bytes(bytes.try_into().unwrap()))
    }

    pub fn u64(&mut self) -> Result<u64, Errno> {
        let bytes = self.take(8)?;
        Ok(u64::from_ne_bytes(bytes.try_into().unwrap()))
    }

    /// Text up to a zero.
    pub fn text(&mut self) -> Result<&'a OsStr, Errno> {
        let end = self.0.iter().position(|b| *b == 0).ok_or(Errno::INVAL)?;
        let text = self.take(end)?;
        self.take(1)?;
        Ok(OsStr::from_bytes(text))
    }

    /// The name of something in a folder, never a way out of it.
    pub fn name(&mut self) -> Result<&'a OsStr, Errno> {
        let name = self.text()?;
        match name.as_bytes() {
            b"" | b"." | b".." => Err(Errno::INVAL),
            bytes if bytes.contains(&b'/') => Err(Errno::INVAL),
            _ => Ok(name),
        }
    }
}

/// An answer in the making. The room for the header is in front.
pub struct Answer {
    bytes: Vec<u8>,
    length: usize,
}

impl Default for Answer {
    fn default() -> Answer {
        Answer {
            bytes: vec![0; OUT_HEADER + MOST + 4096],
            length: OUT_HEADER,
        }
    }
}

impl Answer {
    pub fn clear(&mut self) {
        self.length = OUT_HEADER;
    }

    /// How much is in it, without the header.
    pub fn len(&self) -> usize {
        self.length - OUT_HEADER
    }

    pub fn put(&mut self, bytes: &[u8]) {
        self.bytes[self.length..self.length + bytes.len()].copy_from_slice(bytes);
        self.length += bytes.len();
    }

    pub fn u32s<const N: usize>(&mut self, all: [u32; N]) {
        all.iter().for_each(|n| self.put(&n.to_ne_bytes()));
    }

    pub fn u64s<const N: usize>(&mut self, all: [u64; N]) {
        all.iter().for_each(|n| self.put(&n.to_ne_bytes()));
    }

    /// Room for `n` bytes that somebody else fills in, and then says how many with [`Answer::filled`].
    pub fn space(&mut self, n: usize) -> &mut [u8] {
        let n = n.min(MOST);
        &mut self.bytes[self.length..self.length + n]
    }

    pub fn filled(&mut self, n: usize) {
        self.length += n;
    }

    /// Takes back what was put in after it had this length.
    pub fn back_to(&mut self, length: usize) {
        self.length = OUT_HEADER + length;
    }

    pub fn finish(&mut self, unique: u64, result: Result<(), Errno>) -> &[u8] {
        let error = match result {
            Ok(()) => 0,
            Err(e) => {
                self.clear();
                -e.raw_os_error()
            }
        };
        self.bytes[0..4].copy_from_slice(&(self.length as u32).to_ne_bytes());
        self.bytes[4..8].copy_from_slice(&error.to_ne_bytes());
        self.bytes[8..16].copy_from_slice(&unique.to_ne_bytes());
        &self.bytes[..self.length]
    }
}
