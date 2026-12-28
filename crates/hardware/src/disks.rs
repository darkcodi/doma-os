//! The disks that are built in, and how much is free on them.

use crate::files::{Files, last};
use crate::is_on_usb;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Disk {
    /// As its maker calls it. Empty for one that says nothing.
    pub name: String,
    pub size: u64,
    /// On the largest part of it that is in use. `None` if none is.
    pub free: Option<u64>,
}

/// How large a file system is, in bytes, and how much of it is free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Space {
    pub whole: u64,
    pub free: u64,
}

/// What the kernel says about the one that this folder is on.
pub(crate) fn space(folder: &Path) -> Option<Space> {
    let disk = rustix::fs::statvfs(folder).ok()?;
    Some(Space {
        whole: disk.f_blocks.saturating_mul(disk.f_frsize),
        free: disk.f_bavail.saturating_mul(disk.f_frsize),
    })
}

/// Whether it is a disk, and not something that the kernel or a program made up.
pub(crate) fn is_real(name: &str) -> bool {
    let made_up = ["zram", "loop", "ram", "dm-", "md", "sr", "fd", "nbd"];
    !made_up.iter().any(|start| name.starts_with(start))
}

/// As its maker calls it.
pub(crate) fn model(files: &Files, name: &str) -> String {
    let at = format!("sys/block/{name}");
    let short = files.read(format!("{at}/device/model")).unwrap_or_default();
    // Of a longer name, the kernel has only 16 letters for some disks. udev has asked for all of them.
    let numbers = files.read(format!("{at}/dev")).unwrap_or_default();
    let long = files.notes(&format!("b{numbers}")).remove("ID_MODEL");
    let long = long.map(|long| long.replace('_', " "));
    long.filter(|long| long.starts_with(&short))
        .unwrap_or(short)
}

pub(crate) fn all(files: &Files, space: &dyn Fn(&Path) -> Option<Space>) -> Vec<Disk> {
    let used = used(files, space);
    let mut list = Vec::new();
    for name in files.names("sys/block") {
        let at = format!("sys/block/{name}");
        let sectors = files.number(format!("{at}/size")).unwrap_or(0);
        if !is_real(&name) || sectors == 0 || is_on_usb(&files.place(&at)) {
            continue;
        }
        list.push(Disk {
            name: model(files, &name),
            size: sectors * 512,
            free: used.get(&name).map(|space| space.free),
        });
    }
    list
}

/// The disk below a folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Behind {
    /// The kernel's name for it, such as `nvme0n1`.
    pub id: String,
    /// As its maker calls it. Empty for one that says nothing.
    pub name: String,
}

/// Which disk a folder is on, through whatever encrypts it. `None` if there is no disk below it, as in memory.
pub fn disk_behind(files: &Files, folder: &Path) -> Option<Behind> {
    let above = mounted(files).into_iter().enumerate();
    let above = above.filter(|(_, (place, _))| folder.starts_with(place));
    // The last one hides those that were at the same place before.
    let (_, (_, device)) = above.max_by_key(|(at, (place, _))| (place.len(), *at))?;
    if !device.starts_with("/dev/") {
        return None;
    }
    let mut disks = behind(files, &device).into_iter();
    let id = disks.find(|disk| is_real(disk))?;
    Some(Behind {
        name: model(files, &id),
        id,
    })
}

/// Every mount: where it is, and what is there.
fn mounted(files: &Files) -> Vec<(String, String)> {
    let mounts = files.read("proc/self/mountinfo").unwrap_or_default();
    let mounts = mounts.lines().filter_map(|line| {
        // 48 1 0:39 /root / rw,relatime shared:1 - btrfs /dev/mapper/system rw,…
        let (left, right) = line.split_once(" - ")?;
        let folder = left.split(' ').nth(4)?.replace("\\040", " ");
        Some((folder, right.split(' ').nth(1)?.to_owned()))
    });
    mounts.collect()
}

/// The largest file system in use on each disk.
fn used(files: &Files, space: &dyn Fn(&Path) -> Option<Space>) -> BTreeMap<String, Space> {
    let mut used: BTreeMap<String, Space> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (folder, device) in mounted(files) {
        if !device.starts_with("/dev/") || !seen.insert(device.clone()) {
            continue;
        }
        let Some(space) = space(Path::new(&folder)) else {
            continue;
        };
        for disk in behind(files, &device) {
            let best = used.entry(disk).or_default();
            *best = (*best).max(space);
        }
    }
    used
}

/// The disks behind a device such as `/dev/mapper/system`, which can be encrypted and joined on the way.
fn behind(files: &Files, device: &str) -> Vec<String> {
    let mut open = vec![last(&files.place(&device[1..])).to_string()];
    let mut found = Vec::new();
    while let Some(name) = open.pop() {
        let at = format!("sys/class/block/{name}");
        let below = files.names(format!("{at}/slaves"));
        if !below.is_empty() {
            open.extend(below);
        } else if files.has(format!("{at}/partition")) {
            let place = files.place(&at);
            found.push(place.parent().map(last).unwrap_or_default().to_string());
        } else {
            found.push(name);
        }
    }
    found
}
