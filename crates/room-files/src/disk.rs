//! Files on the disk, always reached from the descriptor of a folder and never through a link.

use rustix::fs::{AtFlags, FileType, Mode, OFlags, ResolveFlags, Statx, StatxFlags};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::Path;

/// Opens something below a folder. A link on the way is an error, `ELOOP`, so nobody gets out by swapping a folder for a link. A link
/// at the end can be opened with `PATH | NOFOLLOW`.
pub fn beneath(root: impl AsFd, rel: &Path, flags: OFlags, mode: Mode) -> Result<OwnedFd, Errno> {
    let rel = match rel.as_os_str().is_empty() {
        true => Path::new("."),
        false => rel,
    };
    let rules = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS;
    loop {
        // The kernel says `EAGAIN` if somebody renamed a folder at the same moment.
        match rustix::fs::openat2(&root, rel, flags | OFlags::CLOEXEC, mode, rules) {
            Err(Errno::AGAIN | Errno::INTR) => continue,
            other => return other,
        }
    }
}

/// The way to something that is open, for calls that take only a path.
pub fn path_of(fd: impl AsFd) -> String {
    format!("/proc/self/fd/{}", fd.as_fd().as_raw_fd())
}

/// Says that two files are the same one. The time it was born is in it, because a disk uses the number of a deleted file again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Identity {
    pub dev: (u32, u32),
    pub ino: u64,
    pub born: (i64, u32),
}

#[derive(Debug, Clone, Copy)]
pub struct Stat {
    pub id: Identity,
    pub mode: u32,
    pub nlink: u32,
    pub uid: u32,
    pub rdev: u32,
    pub blksize: u32,
    pub size: u64,
    pub blocks: u64,
    pub atime: (i64, u32),
    pub mtime: (i64, u32),
    pub ctime: (i64, u32),
}

impl Stat {
    pub fn kind(&self) -> FileType {
        FileType::from_raw_mode(self.mode)
    }

    pub fn is_folder(&self) -> bool {
        self.kind() == FileType::Directory
    }

    pub fn is_link(&self) -> bool {
        self.kind() == FileType::Symlink
    }

    pub fn is_file(&self) -> bool {
        self.kind() == FileType::RegularFile
    }

    fn new(s: Statx) -> Stat {
        Stat {
            id: Identity {
                dev: (s.stx_dev_major, s.stx_dev_minor),
                ino: s.stx_ino,
                born: (s.stx_btime.tv_sec, s.stx_btime.tv_nsec),
            },
            mode: s.stx_mode.into(),
            nlink: s.stx_nlink,
            uid: s.stx_uid,
            rdev: rustix::fs::makedev(s.stx_rdev_major, s.stx_rdev_minor) as u32,
            blksize: s.stx_blksize,
            size: s.stx_size,
            blocks: s.stx_blocks,
            atime: (s.stx_atime.tv_sec, s.stx_atime.tv_nsec),
            mtime: (s.stx_mtime.tv_sec, s.stx_mtime.tv_nsec),
            ctime: (s.stx_ctime.tv_sec, s.stx_ctime.tv_nsec),
        }
    }
}

/// What is known about a name in an open folder, or with an empty name about what is open itself. Never follows a link.
pub fn stat(folder: impl AsFd, name: &OsStr) -> Result<Stat, Errno> {
    let flags = match name.is_empty() {
        true => AtFlags::EMPTY_PATH,
        false => AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
    };
    let what = StatxFlags::BASIC_STATS | StatxFlags::BTIME;
    rustix::fs::statx(folder, name, flags, what).map(Stat::new)
}

/// The names in a folder with their numbers and kinds, without `.` and `..`.
pub fn names(folder: OwnedFd) -> Result<Vec<(std::ffi::OsString, u64, FileType)>, Errno> {
    use std::os::unix::ffi::OsStrExt;
    let mut all = Vec::new();
    for entry in rustix::fs::Dir::new(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if name != b"." && name != b".." {
            all.push((
                OsStr::from_bytes(name).to_owned(),
                entry.ino(),
                entry.file_type(),
            ));
        }
    }
    Ok(all)
}

/// Whether names there are the same in capital and small letters, or have a second, short one. A rule for `private` would then not fit
/// for `PRIVATE`, which is the same folder.
pub fn has_loose_names(folder: impl AsFd) -> bool {
    const LOOSE: [u32; 11] = [
        0x4d44,      // FAT
        0x2011_BAB0, // exFAT
        0x5346_544e, // NTFS
        0x7366_746e, // ntfs3
        0x6573_5546, // FUSE: NTFS and exFAT, and everything else of that kind
        0xFF53_4D42, // CIFS
        0xFE53_4D42, // SMB
        0x4244,      // HFS
        0x482b,      // HFS+
        0x9660,      // CDs
        0x1501_3346, // DVDs
    ];
    // There, somebody can choose it for each folder: ext4, F2FS, tmpfs and bcachefs. Wine and Steam do.
    const SOMETIMES: [u32; 4] = [0xEF53, 0xF2F5_2010, 0x0102_1994, 0xCA45_1A4E];
    const FOLDS: u32 = 0x4000_0000;
    let kind = rustix::fs::fstatfs(&folder).map_or(0, |fs| fs.f_type as u32);
    LOOSE.contains(&kind)
        || SOMETIMES.contains(&kind) && {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY;
            let open = beneath(&folder, Path::new(""), flags, Mode::empty());
            let about = open.and_then(rustix::fs::ioctl_getflags);
            about.is_ok_and(|about| about.bits() & FOLDS != 0)
        }
}
