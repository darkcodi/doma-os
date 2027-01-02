//! Tables and programs go into the kernel with one call, `bpf(2)`. It takes many numbers, each in its place.

use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

const NEW_TABLE: u32 = 0;
const GET: u32 = 1;
const PUT: u32 = 2;
const REMOVE: u32 = 3;
const NEXT: u32 = 4;
const LOAD: u32 = 5;
const ATTACH: u32 = 17;

/// A program that decides about something in the kernel, and where such a one goes.
const DECIDES: u64 = 29;
const AT_HOOK: u64 = 27;

fn bpf(command: u32, numbers: &[(usize, u64)]) -> io::Result<i32> {
    let mut words = [0_u64; 18];
    for (place, number) in numbers {
        // Numbers of four bytes share a place.
        words[place / 8] |= number << (place % 8 * 8);
    }
    let length = size_of_val(&words);
    // SAFETY: The kernel reads these words and what they point to. All callers keep that until this comes back.
    let done = unsafe { libc::syscall(libc::SYS_bpf, command, words.as_mut_ptr(), length) };
    match done {
        ..0 => Err(io::Error::last_os_error()),
        done => Ok(done as i32),
    }
}

fn new_descriptor(command: u32, numbers: &[(usize, u64)]) -> io::Result<OwnedFd> {
    let fd = bpf(command, numbers)?;
    // SAFETY: The kernel has just opened it, and closes it when another program starts.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn descriptor(fd: impl AsFd) -> u64 {
    fd.as_fd().as_raw_fd() as u64
}

/// What the programs in the kernel and this one have in common.
#[derive(Debug)]
pub struct Table(OwnedFd);

impl Table {
    /// For generating instructions without asking the kernel to install them.
    #[cfg(test)]
    pub fn example() -> Self {
        Self(std::fs::File::open("/dev/null").unwrap().into())
    }

    pub fn try_clone(&self) -> io::Result<Table> {
        self.0.try_clone().map(Table)
    }

    fn new(sort: u64, key: u64, value: u64, most: u64, flags: u64) -> io::Result<Table> {
        let numbers = [(0, sort), (4, key), (8, value), (12, most), (16, flags)];
        new_descriptor(NEW_TABLE, &numbers).map(Table)
    }

    pub fn hash(key: u64, value: u64, most: u64) -> io::Result<Table> {
        Table::new(1, key, value, most, 0)
    }

    pub fn list(most: u64, value: u64) -> io::Result<Table> {
        Table::new(2, 4, value, most, 0)
    }

    /// What comes out in the order in which it was put in.
    pub fn ring(bytes: usize) -> io::Result<Table> {
        Table::new(27, 0, 0, bytes as u64, 0)
    }

    /// Finds the longest entry that a key begins with. An entry says in its first four bytes how many bits of it count.
    pub fn beginnings(key: u64, value: u64, most: u64) -> io::Result<Table> {
        const AS_IT_GROWS: u64 = 1;
        Table::new(11, key, value, most, AS_IT_GROWS)
    }

    pub fn number(&self) -> i32 {
        self.0.as_raw_fd()
    }

    /// Sets the first entry of a list, which has as many bytes as this.
    pub fn set_first(&self, value: &[u64]) -> io::Result<()> {
        self.put(&0_u32, value)
    }

    pub fn put<Key: ?Sized>(&self, key: &Key, value: &[u64]) -> io::Result<()> {
        let places = [
            (0, descriptor(&self.0)),
            (8, std::ptr::from_ref(key).cast::<u8>() as u64),
            (16, value.as_ptr() as u64),
        ];
        bpf(PUT, &places).map(drop)
    }

    /// Nothing happens if it isn't there.
    pub fn remove<Key: ?Sized>(&self, key: &Key) -> io::Result<()> {
        let key = std::ptr::from_ref(key).cast::<u8>() as u64;
        match bpf(REMOVE, &[(0, descriptor(&self.0)), (8, key)]) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

impl Table {
    /// The value of an entry.
    pub fn get<Key: ?Sized, const N: usize>(&self, key: &Key) -> io::Result<[u64; N]> {
        let mut value = [0_u64; N];
        let places = [
            (0, descriptor(&self.0)),
            (8, std::ptr::from_ref(key).cast::<u8>() as u64),
            (16, value.as_mut_ptr() as u64),
        ];
        bpf(GET, &places)?;
        Ok(value)
    }

    /// Every key. What comes or goes meanwhile may be missing.
    pub fn keys<Key: Copy + Default>(&self) -> Vec<Key> {
        let mut found: Vec<Key> = Vec::new();
        let mut next = Key::default();
        loop {
            let last = found.last();
            let places = [
                (0, descriptor(&self.0)),
                (8, last.map_or(0, |key| std::ptr::from_ref(key) as u64)),
                (16, &raw mut next as u64),
            ];
            // The kernel begins anew if the last one is gone.
            if bpf(NEXT, &places).is_err() || found.len() > 1 << 20 {
                return found;
            }
            found.push(next);
        }
    }

    /// The first entry of a list, which has as many bytes as this.
    pub fn first<const N: usize>(&self) -> io::Result<[u64; N]> {
        self.get(&0_u32)
    }
}

impl AsFd for Table {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// The kernel checks the program and says what it doesn't like.
pub fn load(name: &str, code: &[u8], function: u32) -> io::Result<OwnedFd> {
    let mut numbers = vec![
        (0, DECIDES),
        (4, code.len() as u64 / 8),
        (8, code.as_ptr() as u64),
        // Some calls are only for programs that say this. Doma is under the MIT license.
        (16, c"Dual MIT/GPL".as_ptr() as u64),
        (68, AT_HOOK),
        (108, function.into()),
    ];
    new_descriptor(LOAD, &numbers).or_else(|_| {
        // Once more, only to hear why.
        let mut words = vec![0_u8; 1 << 20];
        numbers.extend([
            (24, 1),
            (28, words.len() as u64),
            (32, words.as_mut_ptr() as u64),
        ]);
        new_descriptor(LOAD, &numbers).map_err(|e| {
            let words = String::from_utf8_lossy(&words);
            let words: Vec<&str> = words.trim_end_matches('\0').trim().lines().collect();
            let last = words[words.len().saturating_sub(4)..].join("; ");
            io::Error::new(
                e.kind(),
                format!("the kernel doesn't take {name}: {e}. {last}"),
            )
        })
    })
}

/// From now on the kernel asks this program, until the descriptor that comes back is closed.
pub fn attach(program: &OwnedFd) -> io::Result<OwnedFd> {
    new_descriptor(ATTACH, &[(8, descriptor(program))])
}

/// A link in bpffs keeps its program and maps alive even if the service exits.
#[cfg(feature = "projects")]
pub fn pin(link: &OwnedFd, path: &std::path::Path) -> io::Result<()> {
    const OBJ_PIN: u32 = 6;
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    bpf(OBJ_PIN, &[(0, path.as_ptr() as u64), (8, descriptor(link))]).map(drop)
}
