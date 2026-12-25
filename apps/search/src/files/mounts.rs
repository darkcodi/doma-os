//! What is mounted below the home folder.
//!
//! A kept folder is a mount of its own, and appears over the folder that was there before without a word from inotify. And a
//! network drive must never be touched here: if its server is gone, whoever looks at it waits forever.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};

/// File systems with somebody else at the other end.
const ELSEWHERE: &[&str] = &[
    "9p",
    "afs",
    "autofs",
    "ceph",
    "cifs",
    "coda",
    "davfs",
    "gfs2",
    "glusterfs",
    "ncpfs",
    "nfs",
    "nfs4",
    "ocfs2",
    "smb3",
    "smbfs",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Mount {
    id: String,
    elsewhere: bool,
}

#[derive(Debug)]
pub struct Mounts {
    /// The kernel marks it as urgent when anything is mounted or unmounted.
    table: Option<File>,
    home: PathBuf,
    below: BTreeMap<PathBuf, Mount>,
}

impl Mounts {
    pub fn new(home: PathBuf) -> Mounts {
        let mut mounts = Mounts {
            table: File::open("/proc/self/mountinfo")
                .inspect_err(|e| tracing::warn!("the list of mounts can't be read: {e}"))
                .ok(),
            home,
            below: BTreeMap::new(),
        };
        mounts.changed();
        mounts
    }

    /// What to wait on.
    pub fn as_fd(&self) -> Option<BorrowedFd<'_>> {
        self.table.as_ref().map(AsFd::as_fd)
    }

    /// Reads the list again. Returns the folders where something else is mounted now.
    pub fn changed(&mut self) -> Vec<PathBuf> {
        let Some(table) = &mut self.table else {
            return Vec::new();
        };
        let mut text = Vec::new();
        let read = |table: &mut File, text: &mut Vec<u8>| -> io::Result<()> {
            table.seek(SeekFrom::Start(0))?;
            table.read_to_end(text).map(drop)
        };
        if let Err(e) = read(table, &mut text) {
            tracing::warn!("the list of mounts can't be read: {e}");
            self.table = None;
            return Vec::new();
        }
        self.update(parse(&String::from_utf8_lossy(&text), &self.home))
    }

    fn update(&mut self, now: BTreeMap<PathBuf, Mount>) -> Vec<PathBuf> {
        let before = std::mem::replace(&mut self.below, now);
        let mut different: Vec<PathBuf> = before
            .iter()
            .filter(|(path, mount)| self.below.get(*path) != Some(mount))
            .chain(
                self.below
                    .iter()
                    .filter(|(path, _)| !before.contains_key(*path)),
            )
            .map(|(path, _)| path.clone())
            .collect();
        different.sort();
        different
    }

    /// Whether something is mounted exactly here.
    pub fn is_mount(&self, path: &Path) -> bool {
        self.below.contains_key(path)
    }

    /// Whether this is on another computer, or on a drive that a program pretends to be.
    pub fn is_elsewhere(&self, path: &Path) -> bool {
        !self.below.is_empty()
            && path
                .ancestors()
                .find_map(|p| self.below.get(p))
                .is_some_and(|mount| mount.elsewhere)
    }
}

/// `36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue`
fn parse(table: &str, home: &Path) -> BTreeMap<PathBuf, Mount> {
    table
        .lines()
        .filter_map(|line| {
            let (mount, file_system) = line.split_once(" - ")?;
            let mut fields = mount.split(' ');
            let id = fields.next()?;
            let path = PathBuf::from(unescape(fields.nth(3)?));
            let kind = file_system.split(' ').next()?;
            let below = path.starts_with(home) && path != home;
            below.then(|| {
                let elsewhere = ELSEWHERE.contains(&kind) || kind.starts_with("fuse");
                (
                    path,
                    Mount {
                        id: id.into(),
                        elsewhere,
                    },
                )
            })
        })
        .collect()
}

/// Spaces and a few others are written as `\040`.
fn unescape(path: &str) -> String {
    let mut text = path.to_string();
    for (code, plain) in [
        ("\\040", " "),
        ("\\011", "\t"),
        ("\\012", "\n"),
        ("\\134", "\\"),
    ] {
        text = text.replace(code, plain);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "\
22 1 0:20 / / rw shared:1 - btrfs /dev/sda2 rw
31 22 0:20 /home/amber/Projects /home/amber/Projects rw - btrfs /dev/sda2 rw
32 22 0:55 / /home/amber/Big\\040drive rw - nfs4 server:/ rw
33 22 0:56 / /home/amber/.phone rw - fuse.sshfs me@phone rw
34 22 0:57 / /home/amberella/Projects rw - nfs4 server:/ rw
broken line
";

    fn mounts() -> Mounts {
        let home = PathBuf::from("/home/amber");
        Mounts {
            table: None,
            below: parse(TABLE, &home),
            home,
        }
    }

    #[test]
    fn drives_elsewhere_are_known() {
        let mounts = mounts();
        let elsewhere = |path| mounts.is_elsewhere(Path::new(path));
        assert_eq!(mounts.below.len(), 3);
        assert!(mounts.is_mount(Path::new("/home/amber/Projects")));
        assert!(!elsewhere("/home/amber/Projects/film"));
        assert!(elsewhere("/home/amber/Big drive/films"));
        assert!(elsewhere("/home/amber/.phone"));
        assert!(!elsewhere("/home/amber/Documents"));
    }

    #[test]
    fn a_new_mount_is_noticed() {
        let mut mounts = mounts();
        assert!(mounts.update(parse(TABLE, &mounts.home)).is_empty());
        let kept = "40 22 0:20 /s /home/amber/Scratch rw - btrfs /dev/sda2 rw";
        let now = TABLE.replace("31 22", "41 22") + kept;
        assert_eq!(
            mounts.update(parse(&now, &mounts.home)),
            ["/home/amber/Projects", "/home/amber/Scratch"].map(PathBuf::from)
        );
        assert_eq!(mounts.update(BTreeMap::new()).len(), 4);
    }

    #[test]
    fn the_real_list_can_be_read() {
        let mut mounts = Mounts::new("/".into());
        assert!(mounts.as_fd().is_some());
        assert!(mounts.changed().is_empty());
        assert!(mounts.is_mount(Path::new("/proc")));
    }
}
