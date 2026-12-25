//! Showing a folder in another place. Behind a trait, so that every move can be tested without being root.

use rustix::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use rustix::fs::{CWD, OFlags, StatVfsMountFlags};
use rustix::io::{self, Errno};
use rustix::mount::{MoveMountFlags, OpenTreeFlags, UnmountFlags};

/// Puts folders in place of others. Works on open folders only: a path could lead somewhere else a moment later.
pub trait Mounter: Send + Sync {
    /// Shows `copy` where `place` is, for every program. Returns the mounted folder, for [`Mounter::unmount`].
    fn mount(&self, copy: BorrowedFd<'_>, place: BorrowedFd<'_>) -> io::Result<OwnedFd>;

    /// Takes back what [`Mounter::mount`] has just done.
    fn unmount(&self, mounted: OwnedFd) -> io::Result<()>;

    /// What programs see at a folder that was opened by its path. The kernel has gone through all mounts by then.
    fn seen(&self, place: OwnedFd) -> io::Result<OwnedFd> {
        Ok(place)
    }

    /// A view of a folder in which nothing is mounted, for the helper alone. Shows what mounts hide.
    fn without_mounts(&self, folder: BorrowedFd<'_>) -> io::Result<OwnedFd> {
        folder.try_clone_to_owned().map_err(crate::disk::errno)
    }

    /// A view of a folder that can be written to, for the helper alone. The previous roots are mounted read-only, so
    /// that nothing else changes them.
    fn writable(&self, folder: OwnedFd) -> io::Result<OwnedFd> {
        Ok(folder)
    }
}

/// The real thing. Needs to run in the mount namespace of the whole system, or nobody else sees the folders.
pub struct Kernel;

impl Mounter for Kernel {
    fn mount(&self, copy: BorrowedFd<'_>, place: BorrowedFd<'_>) -> io::Result<OwnedFd> {
        let tree = detached(copy)?;
        rustix::mount::move_mount(
            &tree,
            c"",
            place,
            c"",
            MoveMountFlags::MOVE_MOUNT_F_EMPTY_PATH | MoveMountFlags::MOVE_MOUNT_T_EMPTY_PATH,
        )?;
        Ok(tree)
    }

    fn unmount(&self, mounted: OwnedFd) -> io::Result<()> {
        let path = format!("/proc/self/fd/{}", mounted.as_raw_fd());
        rustix::mount::unmount(path, UnmountFlags::DETACH)
    }

    fn without_mounts(&self, folder: BorrowedFd<'_>) -> io::Result<OwnedFd> {
        detached(folder)
    }

    fn writable(&self, folder: OwnedFd) -> io::Result<OwnedFd> {
        let flags = rustix::fs::fstatvfs(&folder)?.f_flag;
        if !flags.contains(StatVfsMountFlags::RDONLY) {
            return Ok(folder);
        }
        let tree = detached(folder.as_fd())?;
        allow_writing(tree.as_fd())?;
        // The first descriptor only names the place. This one can also be read.
        crate::disk::open_folder(&tree, b"", crate::disk::Mounts::Cross)
    }
}

/// A second view of a folder that is mounted nowhere yet.
fn detached(folder: BorrowedFd<'_>) -> io::Result<OwnedFd> {
    rustix::mount::open_tree(
        folder,
        c"",
        OpenTreeFlags::OPEN_TREE_CLONE
            | OpenTreeFlags::OPEN_TREE_CLOEXEC
            | OpenTreeFlags::AT_EMPTY_PATH,
    )
}

/// `struct mount_attr`.
#[repr(C)]
struct MountAttr {
    set: u64,
    clear: u64,
    propagation: u64,
    userns_fd: u64,
}

fn allow_writing(tree: BorrowedFd<'_>) -> io::Result<()> {
    const MOUNT_ATTR_RDONLY: u64 = 1;
    let attr = MountAttr {
        set: 0,
        clear: MOUNT_ATTR_RDONLY,
        propagation: 0,
        userns_fd: 0,
    };
    // SAFETY: mount_setattr reads an empty string and a `mount_attr` of the given size, and keeps neither.
    let result = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            tree.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            &raw const attr,
            size_of::<MountAttr>(),
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(io::Errno::from_io_error(&std::io::Error::last_os_error()).unwrap_or(Errno::IO)),
    }
}

/// Whether this process and the system's first one see the same mounts. A service with a private file system would
/// mount folders that nobody else sees.
pub fn sees_all_mounts() -> io::Result<bool> {
    let namespace = |process: &str| {
        let path = format!("/proc/{process}/ns/mnt");
        rustix::fs::openat(
            CWD,
            path,
            OFlags::RDONLY | OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .and_then(crate::disk::stat_open)
    };
    Ok(namespace("self")?.same_place(&namespace("1")?))
}
