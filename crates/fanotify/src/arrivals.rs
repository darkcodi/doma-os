//! Tells what is new in a folder, so that it gets a mark of its own.
//!
//! This is a second listener, because one that may refuse is told no names. It hears of a new file after the fact, and nobody
//! waits for it.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::{Aligned, ROOM, mark, number};

/// Made in the folder, linked into it or moved there.
const NEW: u64 = libc::FAN_CREATE | libc::FAN_MOVED_TO | libc::FAN_ONDIR;

#[derive(Debug)]
pub struct Arrivals {
    group: OwnedFd,
    /// Something in the file system with the folders. The kernel names a folder by a number that only this makes readable.
    place: OwnedFd,
}

#[derive(Debug)]
pub struct Arrival {
    pub folder: OwnedFd,
    pub name: OsString,
}

impl Arrivals {
    /// `place` is a folder in the file system that all watched folders are in.
    pub fn new(place: OwnedFd) -> io::Result<Arrivals> {
        let flags = libc::FAN_CLASS_NOTIF
            | libc::FAN_CLOEXEC
            | libc::FAN_NONBLOCK
            | libc::FAN_REPORT_DFID_NAME
            | libc::FAN_UNLIMITED_QUEUE
            | libc::FAN_UNLIMITED_MARKS;
        // SAFETY: Two numbers go in, and a new descriptor or an error comes out.
        let fd = unsafe { libc::fanotify_init(flags, libc::O_RDONLY as _) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Nobody else has this descriptor.
        let group = unsafe { OwnedFd::from_raw_fd(fd) };
        Ok(Arrivals { group, place })
    }

    pub fn watch(&self, folder: impl AsFd) -> io::Result<()> {
        mark(
            &self.group,
            libc::FAN_MARK_ADD,
            folder.as_fd(),
            Path::new("."),
            NEW,
        )
    }

    /// What has come, without what was gone again before anybody looked.
    pub fn read(&self) -> io::Result<Vec<Arrival>> {
        let mut bytes = Aligned([0; ROOM]);
        let length = rustix::io::read(&self.group, &mut bytes.0)?;
        let mut bytes = &bytes.0[..length];
        let mut found = Vec::new();
        while let Some(length) = number(bytes, 0).map(u32::from_ne_bytes) {
            let length = length as usize;
            if length < 24 || length > bytes.len() {
                break;
            }
            let (one, rest) = bytes.split_at(length);
            bytes = rest;
            let head = usize::from(number(one, 6).map_or(24, u16::from_ne_bytes));
            found.extend(one.get(head..).and_then(|more| self.arrival(more)));
        }
        Ok(found)
    }

    /// Four bytes with the sort and the length, eight with the number of the file system, then the handle of the folder: its
    /// length, its sort and its bytes. The name follows, up to a zero.
    fn arrival(&self, more: &[u8]) -> Option<Arrival> {
        if *more.first()? != libc::FAN_EVENT_INFO_TYPE_DFID_NAME {
            return None;
        }
        let end = usize::from(number(more, 2).map(u16::from_ne_bytes)?);
        let handle = more.get(12..end)?;
        let length = number(handle, 0).map(u32::from_ne_bytes)? as usize;
        let name = handle.get(8 + length..)?.split(|byte| *byte == 0).next()?;
        let mut aligned = Aligned([0; ROOM]);
        aligned
            .0
            .get_mut(..8 + length)?
            .copy_from_slice(handle.get(..8 + length)?);
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
        // SAFETY: The handle is as long as it says, and the memory is large enough for its numbers of four bytes.
        let fd = unsafe {
            libc::open_by_handle_at(self.place.as_raw_fd(), aligned.0.as_mut_ptr().cast(), flags)
        };
        // SAFETY: Nobody else has this descriptor.
        let folder = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd as RawFd) })?;
        Some(Arrival {
            folder,
            name: OsStr::from_bytes(name).to_owned(),
        })
    }
}

impl AsFd for Arrivals {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.group.as_fd()
    }
}
