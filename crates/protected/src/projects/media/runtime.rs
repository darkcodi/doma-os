//! A new filesystem per launch. Neither a host directory nor a mount
//! supplied by the caller can be substituted for the grant.
use super::{Mode, OFlags, ResolveFlags, denied, hold, name, openat2};
use rustix::{
    fs::{Stat, StatVfsMountFlags as Flags, fstat, fstatfs, fstatvfs},
    mount::{
        FsMountFlags, FsOpenFlags, MountAttrFlags as Mount, fsconfig_create, fsconfig_set_string,
        fsmount, fsopen,
    },
};
use std::{
    io,
    os::fd::{BorrowedFd, OwnedFd},
    path::Path,
};

// The session manager binds the direct socket inside doma. The standalone
// compositor binds it at the top level. Neither layout accepts a different
// ancestor just because it also contains a socket of the right name.
fn layout<'a>(direct: &Path, desktop: &'a Path, uid: u32) -> io::Result<(&'a Path, &'static str)> {
    let root = desktop.parent().and_then(Path::parent).ok_or_else(denied)?;
    if !root.is_absolute() || !desktop.ends_with("doma/desktop.sock") {
        return Err(denied());
    }
    if direct == root.join("wayland-direct") {
        return Ok((root, "wayland-direct"));
    }
    if root == Path::new(&format!("/run/user/{uid}")) && direct == root.join("doma/wayland-direct")
    {
        return Ok((root, "doma/wayland-direct"));
    }
    Err(denied())
}

pub(super) fn keymap_dir(nodes: [BorrowedFd<'_>; 2], uid: u32) -> io::Result<OwnedFd> {
    let desktop = name(nodes[1])?;
    let (path, direct) = layout(&name(nodes[0])?, &desktop, uid)?;
    let dir = hold(path)?;
    let root = fstat(&dir)?;
    if root.st_mode != libc::S_IFDIR | 0o700
        || root.st_uid != uid
        || fstatfs(&dir)?.f_type as u64 != libc::TMPFS_MAGIC as u64
    {
        return Err(denied());
    }
    for (pin, relative) in nodes.into_iter().zip([direct, "doma/desktop.sock"]) {
        let held = fstat(pin)?;
        let now = fstat(openat2(
            &dir,
            relative,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
        )?)?;
        if held.st_mode & libc::S_IFMT != libc::S_IFSOCK
            || held.st_uid != uid
            || held.st_nlink != 1
            || (now.st_dev, now.st_ino) != (held.st_dev, held.st_ino)
        {
            return Err(denied());
        }
    }
    Ok(dir)
}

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
    fn only_the_two_known_socket_layouts_identify_the_keymap_directory() {
        let direct = Path::new("/run/user/7/doma/wayland-direct");
        let desktop = Path::new("/run/user/7/doma/desktop.sock");
        assert_eq!(
            layout(direct, desktop, 7).unwrap().0,
            Path::new("/run/user/7")
        );
        assert!(layout(direct, desktop, 8).is_err());
        assert!(layout(direct, Path::new("/run/user/8/doma/desktop.sock"), 7).is_err());
        let standalone = Path::new("/tmp/test/doma/desktop.sock");
        assert_eq!(
            layout(Path::new("/tmp/test/wayland-direct"), standalone, 7)
                .unwrap()
                .0,
            Path::new("/tmp/test")
        );
        for path in [
            "/tmp/test/doma/wayland-direct",
            "/tmp/wayland-direct",
            "/tmp/test/wayland",
        ] {
            assert!(layout(Path::new(path), standalone, 7).is_err());
        }
    }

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
