//! A new filesystem per launch. Neither a host directory nor a mount
//! supplied by the caller can be substituted for the grant.
use super::denied;
use rustix::{
    fs::{Stat, StatVfsMountFlags as Flags, fstat, fstatfs, fstatvfs},
    mount::{
        FsMountFlags, FsOpenFlags, MountAttrFlags as Mount, fsconfig_create, fsconfig_set_string,
        fsmount, fsopen,
    },
};
use std::{io, os::fd::OwnedFd};

pub(super) fn fresh(uid: u32, gid: u32) -> io::Result<OwnedFd> {
    if matches!(uid, 0 | u32::MAX) || matches!(gid, 0 | u32::MAX) {
        return Err(denied());
    }
    let tree = fsopen(c"tmpfs", FsOpenFlags::FSOPEN_CLOEXEC)?;
    fsconfig_set_string(&tree, c"uid", uid.to_string())?;
    fsconfig_set_string(&tree, c"gid", gid.to_string())?;
    fsconfig_set_string(&tree, c"mode", c"0700")?;
    fsconfig_create(&tree)?;
    let root = fsmount(
        &tree,
        FsMountFlags::FSMOUNT_CLOEXEC,
        Mount::MOUNT_ATTR_NODEV | Mount::MOUNT_ATTR_NOEXEC | Mount::MOUNT_ATTR_NOSUID,
    )?;
    if fstatfs(&root)?.f_type as u64 != libc::TMPFS_MAGIC as u64
        || !private(&fstat(&root)?, fstatvfs(&root)?.f_flag, uid, gid)
    {
        return Err(denied());
    }
    Ok(root)
}

fn private(root: &Stat, flags: Flags, uid: u32, gid: u32) -> bool {
    root.st_uid == uid
        && root.st_gid == gid
        && root.st_mode == libc::S_IFDIR | 0o700
        && flags.contains(Flags::NODEV | Flags::NOEXEC | Flags::NOSUID)
        && !flags.contains(Flags::RDONLY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_mount_requires_private_ownership_and_all_three_limits() -> io::Result<()> {
        for id in [0, u32::MAX] {
            assert!(fresh(id, 100).is_err());
            assert!(fresh(1000, id).is_err());
        }
        let mut root = fstat(std::fs::File::open(".")?)?;
        root.st_uid = 1000;
        root.st_gid = 100;
        root.st_mode = libc::S_IFDIR | 0o700;
        let all = Flags::NODEV | Flags::NOEXEC | Flags::NOSUID;
        assert!(private(&root, all, 1000, 100));
        for wrong in [Flags::NODEV, Flags::NOEXEC, Flags::NOSUID, Flags::RDONLY] {
            assert!(!private(&root, all ^ wrong, 1000, 100));
        }
        assert!(!private(&root, all, 1001, 100));
        assert!(!private(&root, all, 1000, 101));
        for mode in [
            libc::S_IFREG | 0o700,
            libc::S_IFDIR | 0o710,
            libc::S_IFDIR | 0o2700,
        ] {
            root.st_mode = mode;
            assert!(!private(&root, all, 1000, 100));
        }
        Ok(())
    }
}
