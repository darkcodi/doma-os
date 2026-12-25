//! Where everything is while the installer runs. Tests put all of it into a temporary folder.

use std::path::{Path, PathBuf};

/// Folders of the live system that the installer reads and writes.
#[derive(Debug, Clone)]
pub struct Places {
    pub sys: PathBuf,
    pub proc: PathBuf,
    pub dev: PathBuf,
    /// What udev knows about each device.
    pub udev: PathBuf,
    /// The content of the drive that Doma was started from.
    pub drive: PathBuf,
    /// The root of the live system, for what its desktop gets.
    pub live: PathBuf,
    /// The installer's own folder. In memory, for root only.
    pub work: PathBuf,
    /// Where the new disk is mounted. Everybody has to be able to pass through the folders above it, or `nixos-install`
    /// refuses.
    pub target: PathBuf,
    /// The folder with the programs that are run. `None`: wherever `PATH` finds them.
    pub programs: Option<PathBuf>,
    pub devices: Devices,
    /// The first person on a new system, as NixOS counts: user 1000 in the group `users`.
    pub owner: Owner,
}

/// What counts as a disk.
///
/// A test works on ordinary files and can't touch a disk by mistake, whatever else goes wrong in it. And the real
/// installer never takes a file for a disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Devices {
    /// Only block devices.
    Real,
    /// Only ordinary files.
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
}

impl Default for Places {
    /// The places on Doma's live system.
    fn default() -> Places {
        Places {
            sys: "/sys".into(),
            proc: "/proc".into(),
            dev: "/dev".into(),
            udev: "/run/udev/data".into(),
            drive: "/iso".into(),
            live: "/".into(),
            work: "/run/doma-installer".into(),
            // Not /mnt, where the owner may have mounted something in the live session.
            target: "/run/doma-target".into(),
            programs: None,
            devices: Devices::Real,
            owner: Owner {
                uid: 1000,
                gid: 100,
            },
        }
    }
}

impl Places {
    /// All of them inside one folder, with files instead of disks. For tests.
    pub fn inside(folder: &Path) -> Places {
        Places {
            sys: folder.join("sys"),
            proc: folder.join("proc"),
            dev: folder.join("dev"),
            udev: folder.join("udev"),
            drive: folder.join("iso"),
            live: folder.join("live"),
            work: folder.join("work"),
            target: folder.join("target"),
            programs: Some(folder.join("bin")),
            devices: Devices::Files,
            owner: Owner {
                uid: rustix::process::geteuid().as_raw(),
                gid: rustix::process::getegid().as_raw(),
            },
        }
    }

    /// A path such as `/dev/disk/by-id/x`, where it is here.
    pub(crate) fn device(&self, path: &str) -> PathBuf {
        match path.strip_prefix("/dev/") {
            Some(rest) => self.dev.join(rest),
            None => PathBuf::from(path),
        }
    }

    pub(crate) fn persistent(&self) -> PathBuf {
        self.target.join("persistent")
    }
}
