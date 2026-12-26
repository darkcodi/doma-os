//! USB drives that an image can be written to. Never one that the system runs from.

use doma_bus::types::Drive;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Where the kernel says what is there. Tests bring folders of their own.
#[derive(Debug, Clone)]
pub struct Look {
    /// `/sys/block`
    pub blocks: PathBuf,
    /// `/dev/disk/by-id`
    pub names: PathBuf,
    /// `/proc/self/mountinfo`
    pub mounts: PathBuf,
    /// `/proc/swaps`
    pub swaps: PathBuf,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            blocks: "/sys/block".into(),
            names: "/dev/disk/by-id".into(),
            mounts: "/proc/self/mountinfo".into(),
            swaps: "/proc/swaps".into(),
        }
    }
}

fn text(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.trim().to_owned()
}

fn names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

impl Look {
    /// The drives that are plugged in now, sorted by name.
    pub fn drives(&self) -> Vec<Drive> {
        let in_use = self.in_use();
        let mut drives = Vec::new();
        for name in names(&self.blocks) {
            let folder = self.blocks.join(&name);
            if in_use.contains(&name) || !is_usb(&folder) {
                continue;
            }
            // In units of 512 bytes, whatever the drive itself uses. A card reader without a card has none.
            let size = text(&folder.join("size")).parse::<u64>().unwrap_or(0) * 512;
            let read_only = text(&folder.join("ro")) == "1";
            if size == 0 || read_only {
                continue;
            }
            let Some(id) = self.id_of(&name) else {
                continue;
            };
            let model = ["vendor", "model"].map(|part| text(&folder.join("device").join(part)));
            let model = model
                .join(" ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            drives.push(Drive {
                id,
                model: if model.is_empty() {
                    "USB drive".into()
                } else {
                    model
                },
                size,
            });
        }
        drives
    }

    /// The device behind an ID, if that very drive is still there.
    pub fn device(&self, id: &str) -> Option<PathBuf> {
        let there = self.drives().iter().any(|drive| drive.id == id);
        there.then(|| self.names.join(id))
    }

    /// A name with the drive's serial number in it, so that another drive in the same port has another one.
    fn id_of(&self, device: &str) -> Option<String> {
        names(&self.names).into_iter().find(|name| {
            let target = std::fs::read_link(self.names.join(name)).unwrap_or_default();
            target.file_name().is_some_and(|target| target == device)
        })
    }

    /// Drives with anything on them that is mounted, used as memory, or belongs to something that is.
    fn in_use(&self) -> BTreeSet<String> {
        let mounts = text(&self.mounts);
        // `36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue`
        let sources = mounts.lines().filter_map(|line| {
            let (before, after) = line.split_once(" - ")?;
            let place = before.split(' ').nth(4)?;
            // What the owner has open in Explorer is on the drive they want to write to, and only gets unmounted.
            let elsewhere = ["/run/media/", "/media/", "/mnt/"];
            if elsewhere.iter().any(|folder| place.starts_with(folder)) {
                return None;
            }
            after.split(' ').nth(1)
        });
        let swaps = text(&self.swaps);
        let swaps = swaps
            .lines()
            .skip(1)
            .filter_map(|line| line.split_whitespace().next());
        let mut found = BTreeSet::new();
        for source in sources
            .chain(swaps)
            .filter(|source| source.starts_with("/dev/"))
        {
            // `/dev/mapper/doma` is a link to `../dm-0`.
            let device = std::fs::canonicalize(source).unwrap_or_else(|_| source.into());
            if let Some(name) = device.file_name().and_then(|name| name.to_str()) {
                self.below(name, &mut found);
            }
        }
        found
    }

    /// The drives that a device is made of: the one a partition is on, and those under an encrypted disk.
    fn below(&self, device: &str, found: &mut BTreeSet<String>) {
        let drive = if self.blocks.join(device).exists() {
            device.to_owned()
        } else {
            let all = names(&self.blocks);
            match all
                .into_iter()
                .find(|drive| self.blocks.join(drive).join(device).exists())
            {
                Some(drive) => drive,
                None => return,
            }
        };
        if found.insert(drive.clone()) {
            for slave in names(&self.blocks.join(&drive).join("slaves")) {
                self.below(&slave, found);
            }
        }
    }
}

/// Entries of `/sys/block` are links into the tree of devices, where the way to a drive shows what it is plugged into.
fn is_usb(folder: &Path) -> bool {
    let device = std::fs::canonicalize(folder).unwrap_or_default();
    device.components().any(|part| {
        let part = part.as_os_str().to_string_lossy();
        part.strip_prefix("usb")
            .is_some_and(|rest| rest.parse::<u32>().is_ok())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A computer with an encrypted system drive, two USB drives and an empty card reader.
    fn computer() -> (tempfile::TempDir, Look) {
        let root = tempfile::tempdir().unwrap();
        let at = |path: &str| root.path().join(path);
        let write = |path: &str, text: &str| {
            std::fs::create_dir_all(at(path).parent().unwrap()).unwrap();
            std::fs::write(at(path), text).unwrap();
        };
        std::fs::create_dir_all(at("block")).unwrap();
        std::fs::create_dir_all(at("by-id")).unwrap();
        let drive = |name: &str, bus: &str, size: &str, model: &str| {
            let device = format!("devices/{bus}/block/{name}");
            write(&format!("{device}/size"), size);
            write(&format!("{device}/ro"), "0\n");
            write(&format!("{device}/device/vendor"), "Kingston ");
            write(&format!("{device}/device/model"), model);
            write(&format!("{device}/{name}1/partition"), "1");
            symlink(at(&device), at(&format!("block/{name}"))).unwrap();
            symlink(format!("../../{name}"), at(&format!("by-id/id-{name}-0:0"))).unwrap();
            symlink(
                format!("../../{name}1"),
                at(&format!("by-id/id-{name}-0:0-part1")),
            )
            .unwrap();
        };
        drive("nvme0n1", "pci0000:00", "1000", "SSD");
        drive(
            "sda",
            "pci0000:00/usb2/2-1",
            "125829120\n",
            "DataTraveler  3.0 ",
        );
        drive("sdb", "pci0000:00/usb2/2-2", "0", "Card reader");
        drive("sdc", "pci0000:00/usb2/2-3", "2000", "Backup");
        write("block/dm-0/slaves/sdc1", "");
        write("block/dm-0/size", "9");
        write(
            "mountinfo",
            "1 0 0:30 /root / rw - btrfs /dev/dm-0 rw\n2 1 8:1 / /run/media/amber/STICK rw - vfat /dev/sda1 rw\n",
        );
        write(
            "swaps",
            "Filename Type Size Used Priority\n/dev/nvme0n1p1 partition 1 0 -2\n",
        );
        let look = Look {
            blocks: at("block"),
            names: at("by-id"),
            mounts: at("mountinfo"),
            swaps: at("swaps"),
        };
        (root, look)
    }

    #[test]
    fn only_usb_drives_that_nothing_runs_from() {
        let (_root, look) = computer();
        let drives = look.drives();
        assert_eq!(drives.len(), 1, "{drives:?}");
        assert_eq!(drives[0].model, "Kingston DataTraveler 3.0");
        assert_eq!(drives[0].size, 64_424_509_440);
        assert_eq!(drives[0].id, "id-sda-0:0");
        assert!(look.device("id-sda-0:0").is_some());
        // The system is on an encrypted USB drive.
        assert!(look.device("id-sdc-0:0").is_none());
    }
}
