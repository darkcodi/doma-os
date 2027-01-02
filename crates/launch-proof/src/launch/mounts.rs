//! A bind through an inherited /proc/self/fd path still names a mount
//! in the old namespace. Clone the held inode before unsharing, then
//! attach the detached mount only in the new, private tree.
use rustix::mount::{MoveMountFlags, OpenTreeFlags, move_mount, open_tree};
use std::{
    ffi::CStr,
    io,
    os::fd::{BorrowedFd, OwnedFd},
};

pub(super) struct Detached(pub(super) OwnedFd);

impl Detached {
    pub(super) fn new(file: BorrowedFd<'_>) -> io::Result<Self> {
        Ok(Self(open_tree(
            file,
            c"",
            OpenTreeFlags::OPEN_TREE_CLONE
                | OpenTreeFlags::OPEN_TREE_CLOEXEC
                | OpenTreeFlags::AT_EMPTY_PATH,
        )?))
    }

    // Between clone and exec. Both strings are already terminated.
    pub(super) fn attach(&self, target: &CStr) -> bool {
        move_mount(
            &self.0,
            c"",
            rustix::fs::CWD,
            target,
            MoveMountFlags::MOVE_MOUNT_F_EMPTY_PATH,
        )
        .is_ok()
    }
}

/// Only in the child, before dropping root. Make every mount private before
/// the first bind, even when the parent's root is shared. Any error aborts exec.
pub(super) fn private_mounts() -> bool {
    let none = std::ptr::null::<libc::c_char>();
    // SAFETY: only raw syscalls with precomputed, live C strings. No allocation
    // or changes to the launcher's own mount namespace.
    unsafe {
        libc::syscall(libc::SYS_unshare, libc::CLONE_NEWNS) == 0
            && libc::syscall(
                libc::SYS_mount,
                none,
                c"/".as_ptr(),
                none,
                libc::MS_REC | libc::MS_PRIVATE,
                none,
            ) == 0
    }
}
