//! Puts more of the Nix store into a room that runs already.
//!
//! Nothing here is root. The room's view of the disk belongs to a user namespace that the owner has made, so he may change it from
//! outside. But from in there, the rest of the store can't be seen, and from out here, nothing may be mounted. So a child gets rights of
//! its own, picks the paths up as open files, and this process goes into the room with them.

use rustix::fs::{CWD, Mode, OFlags};
use rustix::mount::{MoveMountFlags, OpenTreeFlags, move_mount, open_tree};
use rustix::thread::{UnshareFlags, unshare_unsafe};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};

/// Only the program `doma-room-bring` calls this: it needs a process with one thread, which stays in the room afterwards.
pub fn into_room_of(pid: u32, paths: &[PathBuf]) -> io::Result<()> {
    if !paths
        .iter()
        .all(|path| crate::store::item(path).as_ref() == Some(path))
    {
        return Err(io::Error::other(
            "Only whole paths of the store can be brought into a room",
        ));
    }
    // What a program needs can be a thousand paths, and each is an open file for a moment.
    let _ = rustix::process::setrlimit(rustix::process::Resource::Nofile, {
        let limit = rustix::process::getrlimit(rustix::process::Resource::Nofile);
        rustix::process::Rlimit {
            current: limit.maximum,
            ..limit
        }
    });
    let namespace = File::open(format!("/proc/{pid}/ns/mnt"))?;
    // SAFETY: takes a namespace and returns a new descriptor.
    let owner = unsafe { libc::ioctl(namespace.as_raw_fd(), libc::NS_GET_USERNS) };
    if owner < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    let owner = unsafe { OwnedFd::from_raw_fd(owner) };
    let trees = pick_up(paths)?;
    for (space, kind) in [
        (owner.as_raw_fd(), libc::CLONE_NEWUSER),
        (namespace.as_raw_fd(), libc::CLONE_NEWNS),
    ] {
        // SAFETY: takes a descriptor and a number. This process has one thread.
        if unsafe { libc::setns(space, kind) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let store = Path::new(crate::store::STORE);
    std::fs::create_dir_all(store)?;
    let missing = paths.iter().zip(trees);
    let missing: Vec<_> = missing
        .filter(|(path, _)| path.symlink_metadata().is_err())
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    // The room may have it read-only, which only this mount says and no disk.
    let is_locked = rustix::fs::statvfs(store)?
        .f_flag
        .contains(rustix::fs::StatVfsMountFlags::RDONLY);
    if is_locked {
        protect(store, false)?;
    }
    let result = missing.iter().try_for_each(|(path, tree)| put(path, tree));
    if is_locked {
        protect(store, true)?;
    }
    result
}

fn put(path: &Path, tree: &Tree) -> io::Result<()> {
    match tree {
        Tree::Link(target) => return std::os::unix::fs::symlink(target, path),
        Tree::Open {
            is_folder: true, ..
        } => std::fs::create_dir(path)?,
        Tree::Open { .. } => drop(File::create(path)?),
    }
    if let Tree::Open { file, .. } = tree {
        move_mount(file, "", CWD, path, MoveMountFlags::MOVE_MOUNT_F_EMPTY_PATH)?;
    }
    Ok(())
}

enum Tree {
    Open {
        file: OwnedFd,
        is_folder: bool,
    },
    /// A path in the store can be a link itself. Those are made again.
    Link(PathBuf),
}

/// A copy of each mount, in open files. A child with rights over a view of its own makes them, and shares its files with this process.
fn pick_up(paths: &[PathBuf]) -> io::Result<Vec<Tree>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let (mut from_child, to_parent) = io::pipe()?;
    // SAFETY: this process has one thread, so the child can do whatever this one could. It ends below and never returns.
    let child = unsafe {
        let flags = libc::CLONE_FILES | libc::SIGCHLD;
        libc::syscall(libc::SYS_clone, flags, 0, 0, 0, 0)
    };
    match child {
        -1 => return Err(io::Error::last_os_error()),
        0 => {
            let result = pick_up_all(paths);
            let mut answer = Vec::new();
            match &result {
                Ok(files) => files
                    .iter()
                    .for_each(|file| answer.extend(file.to_ne_bytes())),
                Err(e) => answer.extend((-e.raw_os_error().unwrap_or(libc::EIO)).to_ne_bytes()),
            }
            let is_told = (&to_parent).write_all(&answer).is_ok();
            // SAFETY: ends at once. What is open belongs to the parent.
            unsafe { libc::_exit(!is_told as i32) }
        }
        _ => {}
    }
    let mut status = 0;
    // SAFETY: waits for the child from above. What it writes fits into the pipe, so it never waits for this process.
    unsafe { libc::waitpid(child as i32, &raw mut status, 0) };
    if status != 0 {
        return Err(io::Error::other("The paths of the store can't be opened"));
    }
    let mut first = [0; 4];
    from_child.read_exact(&mut first)?;
    if i32::from_ne_bytes(first) < 0 {
        return Err(io::Error::from_raw_os_error(-i32::from_ne_bytes(first)));
    }
    let mut answer = vec![0; paths.len() * 4];
    answer[..4].copy_from_slice(&first);
    from_child.read_exact(&mut answer[4..])?;
    let numbers = answer
        .chunks_exact(4)
        .map(|number| i32::from_ne_bytes(number.try_into().unwrap()));
    let trees = paths.iter().zip(numbers).map(|(path, number)| {
        if number == 0 {
            return std::fs::read_link(path).map(Tree::Link);
        }
        // SAFETY: the child has opened it for this process, and is gone.
        let file = unsafe { OwnedFd::from_raw_fd(number) };
        let is_folder = path.is_dir();
        Ok(Tree::Open { file, is_folder })
    });
    trees.collect()
}

/// In the child. `0` stands for a link.
fn pick_up_all(paths: &[PathBuf]) -> io::Result<Vec<i32>> {
    // SAFETY: the open files stay shared, which is what this is for.
    unsafe { unshare_unsafe(UnshareFlags::NEWUSER | UnshareFlags::NEWNS)? };
    let pick = |path: &PathBuf| {
        if path.is_symlink() {
            return Ok(0);
        }
        let flags = OpenTreeFlags::OPEN_TREE_CLONE | OpenTreeFlags::OPEN_TREE_CLOEXEC;
        let tree = open_tree(CWD, path, flags)?;
        set(&tree, READ_ONLY | NO_SETUID | NO_DEVICES, 0)?;
        Ok(std::os::fd::IntoRawFd::into_raw_fd(tree))
    };
    paths.iter().map(pick).collect()
}

const READ_ONLY: u64 = 1;
const NO_SETUID: u64 = 2;
const NO_DEVICES: u64 = 4;

fn protect(folder: &Path, on: bool) -> io::Result<()> {
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let folder = rustix::fs::openat(CWD, folder, flags, Mode::empty())?;
    let (on, off) = if on { (READ_ONLY, 0) } else { (0, READ_ONLY) };
    set(&folder, on, off)
}

fn set(mount: &OwnedFd, set: u64, clear: u64) -> io::Result<()> {
    #[repr(C)]
    struct MountAttr {
        set: u64,
        clear: u64,
        propagation: u64,
        userns_fd: u64,
    }
    let attr = MountAttr {
        set,
        clear,
        propagation: 0,
        userns_fd: 0,
    };
    // SAFETY: mount_setattr reads an empty text and a struct of the given size, and keeps neither.
    let result = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            mount.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            &raw const attr,
            size_of::<MountAttr>(),
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
