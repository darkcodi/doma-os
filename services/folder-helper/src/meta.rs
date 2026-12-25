//! Everything about a file besides its content: owner, mode, times, attributes and access lists.

use crate::disk::Stat;
use rustix::buffer::spare_capacity;
use rustix::fd::{AsFd, AsRawFd, BorrowedFd};
use rustix::fs::{AtFlags, Gid, IFlags, Mode, Timespec, Timestamps, Uid, XattrFlags};
use rustix::io::{self, Errno};
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};

/// A file to read from or to write to.
#[derive(Clone, Copy)]
pub enum Thing<'a> {
    /// A file or folder that is open.
    Open(BorrowedFd<'a>),
    /// Something that can't be opened without side effects, such as a link, a pipe or a socket. Named by its folder.
    Named(BorrowedFd<'a>, &'a CStr),
}

/// The marks that decide how Btrfs stores a file, and a few harmless ones. `immutable` and `append-only` aren't here:
/// only root can set them, and nothing could be moved into place afterwards.
const MARKS: IFlags = IFlags::NOCOW
    .union(IFlags::COMPRESSED)
    .union(IFlags::NODUMP)
    .union(IFlags::NOATIME)
    .union(IFlags::SYNC);

/// Belongs to the place and not to the file, so the system sets it itself.
const LABEL: &[u8] = b"security.selinux";

/// Names and values of the extended attributes. POSIX access lists are among them, as `system.posix_acl_…`.
pub fn attributes(thing: Thing<'_>) -> io::Result<BTreeMap<CString, Vec<u8>>> {
    let mut found = BTreeMap::new();
    let list = match read_all(|buffer| list(thing, buffer)) {
        Ok(list) => list,
        Err(Errno::OPNOTSUPP) => return Ok(found),
        Err(e) => return Err(e),
    };
    for name in list.split_inclusive(|b| *b == 0) {
        let Ok(name) = CStr::from_bytes_with_nul(name) else {
            continue;
        };
        if name.to_bytes() == LABEL {
            continue;
        }
        match read_all(|buffer| get(thing, name, buffer)) {
            Ok(value) => {
                found.insert(name.to_owned(), value);
            }
            // Gone in between.
            Err(Errno::NODATA) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// Asks with a growing buffer, because the answer can grow between two calls.
fn read_all(ask: impl Fn(&mut Vec<u8>) -> io::Result<usize>) -> io::Result<Vec<u8>> {
    let mut buffer: Vec<u8> = Vec::with_capacity(1024);
    loop {
        buffer.clear();
        match ask(&mut buffer) {
            Ok(_) => return Ok(buffer),
            // The kernel allows 64 KiB for either.
            Err(Errno::RANGE) if buffer.capacity() < 1 << 20 => {
                buffer.reserve(buffer.capacity() * 2)
            }
            Err(e) => return Err(e),
        }
    }
}

/// The path of something in a folder, through the open folder. The last part isn't followed by the `l…` calls.
fn proc_path(folder: BorrowedFd<'_>, name: &CStr) -> io::Result<CString> {
    let mut path = format!("/proc/self/fd/{}/", folder.as_raw_fd()).into_bytes();
    path.extend_from_slice(name.to_bytes());
    CString::new(path).map_err(|_| Errno::INVAL)
}

fn list(thing: Thing<'_>, buffer: &mut Vec<u8>) -> io::Result<usize> {
    match thing {
        Thing::Open(fd) => rustix::fs::flistxattr(fd, spare_capacity(buffer)),
        Thing::Named(folder, name) => {
            rustix::fs::llistxattr(&*proc_path(folder, name)?, spare_capacity(buffer))
        }
    }
}

fn get(thing: Thing<'_>, attribute: &CStr, buffer: &mut Vec<u8>) -> io::Result<usize> {
    match thing {
        Thing::Open(fd) => rustix::fs::fgetxattr(fd, attribute, spare_capacity(buffer)),
        Thing::Named(folder, name) => rustix::fs::lgetxattr(
            &*proc_path(folder, name)?,
            attribute,
            spare_capacity(buffer),
        ),
    }
}

fn set(thing: Thing<'_>, attribute: &CStr, value: &[u8]) -> io::Result<()> {
    match thing {
        Thing::Open(fd) => rustix::fs::fsetxattr(fd, attribute, value, XattrFlags::empty()),
        Thing::Named(folder, name) => rustix::fs::lsetxattr(
            &*proc_path(folder, name)?,
            attribute,
            value,
            XattrFlags::empty(),
        ),
    }
}

fn unset(thing: Thing<'_>, attribute: &CStr) -> io::Result<()> {
    match thing {
        Thing::Open(fd) => rustix::fs::fremovexattr(fd, attribute),
        Thing::Named(folder, name) => {
            rustix::fs::lremovexattr(&*proc_path(folder, name)?, attribute)
        }
    }
}

/// Gives `to` the owner, mode, attributes and times of `from`. `stat` is what `from` looked like.
///
/// The order matters: a new owner clears setuid and file capabilities, and an access list changes the mode.
pub fn copy(from: Thing<'_>, to: Thing<'_>, stat: &Stat) -> io::Result<()> {
    let (uid, gid) = (Uid::from_raw(stat.uid), Gid::from_raw(stat.gid));
    match to {
        Thing::Open(fd) => rustix::fs::fchown(fd, Some(uid), Some(gid))?,
        Thing::Named(folder, name) => rustix::fs::chownat(
            folder,
            name,
            Some(uid),
            Some(gid),
            AtFlags::SYMLINK_NOFOLLOW,
        )?,
    }
    let wanted = attributes(from)?;
    let present = attributes(to)?;
    for name in present.keys().filter(|name| !wanted.contains_key(*name)) {
        unset(to, name)?;
    }
    for (name, value) in &wanted {
        if present.get(name) != Some(value) {
            set(to, name, value)?;
        }
    }
    let mode = Mode::from_raw_mode(stat.mode);
    match to {
        Thing::Open(fd) => rustix::fs::fchmod(fd, mode)?,
        // A link has no mode of its own. Everything else here was made by us in a folder only we can reach.
        Thing::Named(_, _) if stat.kind == rustix::fs::FileType::Symlink => {}
        Thing::Named(folder, name) => rustix::fs::chmodat(folder, name, mode, AtFlags::empty())?,
    }
    let time = |(seconds, nanoseconds): (i64, u32)| Timespec {
        tv_sec: seconds,
        tv_nsec: nanoseconds.into(),
    };
    let times = Timestamps {
        last_access: time(stat.accessed),
        last_modification: time(stat.modified),
    };
    match to {
        Thing::Open(fd) => rustix::fs::futimens(fd, &times),
        Thing::Named(folder, name) => {
            rustix::fs::utimensat(folder, name, &times, AtFlags::SYMLINK_NOFOLLOW)
        }
    }
}

/// Carries over the marks that change how data is stored. Has to happen while a file is empty: Btrfs shares data only
/// between files that agree on them.
pub fn copy_marks(from: impl AsFd, to: impl AsFd) -> io::Result<()> {
    let (Ok(wanted), Ok(present)) = (
        rustix::fs::ioctl_getflags(from),
        rustix::fs::ioctl_getflags(&to),
    ) else {
        // This file system has none.
        return Ok(());
    };
    let new = (present - MARKS) | (wanted & MARKS);
    if new == present {
        return Ok(());
    }
    match rustix::fs::ioctl_setflags(to, new) {
        // A file system may know fewer marks than the other. The content doesn't depend on them.
        Err(Errno::OPNOTSUPP | Errno::INVAL | Errno::NOTTY) => Ok(()),
        other => other,
    }
}

/// Whether both have the same owner, mode and attributes.
pub fn same(a: (Thing<'_>, &Stat), b: (Thing<'_>, &Stat)) -> io::Result<bool> {
    Ok(a.1.uid == b.1.uid
        && a.1.gid == b.1.gid
        && a.1.mode == b.1.mode
        && attributes(a.0)? == attributes(b.0)?)
}
