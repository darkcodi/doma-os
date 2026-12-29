//! Locks on files, passed on to the real ones. So two apps in rooms of their own, and one that has no room, see each other's locks.
//! A database that two of them open would be broken otherwise.

use crate::disk::path_of;
use crate::wire::LK_FLOCK;
use rustix::fs::{FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::{Arc, Mutex};

/// A lock as the kernel writes it.
#[derive(Debug, Clone, Copy)]
pub struct Lock {
    pub start: u64,
    pub end: u64,
    /// `F_RDLCK`, `F_WRLCK` or `F_UNLCK`.
    pub kind: u32,
}

impl Lock {
    fn raw(&self) -> libc::flock {
        let to_the_end = self.end >= i64::MAX as u64;
        libc::flock {
            l_type: self.kind as libc::c_short,
            l_whence: libc::SEEK_SET as libc::c_short,
            l_start: self.start as i64,
            l_len: match to_the_end {
                true => 0,
                false => (self.end - self.start + 1) as i64,
            },
            l_pid: 0,
        }
    }

    fn call(&self, file: &OwnedFd, command: libc::c_int) -> Result<Lock, Errno> {
        let mut raw = self.raw();
        // SAFETY: the descriptor is open, and `raw` is a whole `flock` that lives as long as the call.
        let result = unsafe { libc::fcntl(file.as_raw_fd(), command, &mut raw) };
        if result < 0 {
            let error = std::io::Error::last_os_error();
            return Err(Errno::from_io_error(&error).unwrap_or(Errno::IO));
        }
        Ok(Lock {
            start: raw.l_start as u64,
            end: match raw.l_len {
                0 => i64::MAX as u64,
                length => (raw.l_start + length - 1) as u64,
            },
            kind: raw.l_type as u32,
        })
    }
}

/// The locks of `fcntl`. They belong to a process and not to a descriptor, so each process has one descriptor of ours for a file, and
/// loses all of its locks there together.
#[derive(Default)]
pub struct Locks {
    owners: Mutex<HashMap<(u64, u64), Arc<OwnedFd>>>,
}

impl Locks {
    pub fn set(
        &self,
        file: &OwnedFd,
        node: u64,
        owner: u64,
        lock: Lock,
        flags: u32,
        waits: bool,
    ) -> Result<(), crate::fs::Stop> {
        if flags & LK_FLOCK != 0 {
            let how = match lock.kind as i32 {
                libc::F_RDLCK => FlockOperation::NonBlockingLockShared,
                libc::F_WRLCK => FlockOperation::NonBlockingLockExclusive,
                _ => FlockOperation::NonBlockingUnlock,
            };
            return match rustix::fs::flock(file, how) {
                Err(Errno::WOULDBLOCK) if waits => {
                    let file = again(file)?;
                    Err(crate::fs::Stop::Locked(Wait { file, lock, flags }))
                }
                other => Ok(other?),
            };
        }
        let known = self.owners.lock().unwrap().get(&(node, owner)).cloned();
        let ours = match known {
            Some(ours) => ours,
            None if lock.kind as i32 == libc::F_UNLCK => return Ok(()),
            None => {
                let ours = Arc::new(again(file)?);
                let mut owners = self.owners.lock().unwrap();
                owners.entry((node, owner)).or_insert(ours).clone()
            }
        };
        match lock.call(&ours, libc::F_OFD_SETLK) {
            Err(Errno::AGAIN | Errno::ACCESS) if waits => {
                let file = again(file)?;
                Err(crate::fs::Stop::Locked(Wait { file, lock, flags }))
            }
            other => {
                other?;
                Ok(())
            }
        }
    }

    /// Who would be in the way.
    pub fn get(&self, file: &OwnedFd, node: u64, owner: u64, lock: Lock) -> Result<Lock, Errno> {
        let ours = self.owners.lock().unwrap().get(&(node, owner)).cloned();
        match ours {
            Some(ours) => lock.call(&ours, libc::F_OFD_GETLK),
            None => lock.call(file, libc::F_OFD_GETLK),
        }
    }

    /// A process has closed the file, and with that all of its locks are gone.
    pub fn leave(&self, node: u64, owner: u64) {
        let ours = self.owners.lock().unwrap().remove(&(node, owner));
        drop(ours);
    }
}

/// The same file opened once more, with a lock of its own.
fn again(file: impl AsFd) -> Result<OwnedFd, Errno> {
    let path = path_of(&file);
    let open = |how| {
        rustix::fs::open(
            &path,
            how | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
    };
    open(OFlags::RDWR).or_else(|_| open(OFlags::RDONLY))
}

/// Somebody else has the lock.
pub struct Wait {
    file: OwnedFd,
    lock: Lock,
    flags: u32,
}

impl Wait {
    /// Blocks until the lock was free for a moment. Has a descriptor of its own, so whoever gives up waiting has nothing to undo.
    pub fn block(self) -> Result<(), Errno> {
        if self.flags & LK_FLOCK == 0 {
            return self.lock.call(&self.file, libc::F_OFD_SETLKW).map(|_| ());
        }
        let how = match self.lock.kind as i32 {
            libc::F_RDLCK => FlockOperation::LockShared,
            _ => FlockOperation::LockExclusive,
        };
        rustix::fs::flock(&self.file, how)
    }
}
