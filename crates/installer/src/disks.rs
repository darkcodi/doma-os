//! The disks of this computer: which there are, what is on them, and whether Doma may go there.
//!
//! This only reads what the kernel and udev say. No disk is opened here.

use crate::error::{Error, Kind, Result};
use crate::places::Places;
use crate::udev::{Record, line, names, number, shown};
use crate::words::size;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Doma, a few apps and some room for earlier versions.
pub const LEAST_BYTES: u64 = 40_000_000_000;
/// Less than this between two partitions is only alignment.
const GAP: u64 = 100_000_000;
const SECTOR: u64 = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// A path that stays the same, below `/dev/disk/by-id` if the disk has a name of its own.
    pub id: String,
    /// Such as `Samsung SSD 980`.
    pub model: String,
    pub bytes: u64,
    /// What is on it now.
    pub parts: Vec<Part>,
    /// Why Doma can't go there.
    pub refused: Option<Refusal>,
    /// It can be pulled out.
    pub removable: bool,
    pub identity: Identity,
}

/// Why Doma can't be installed on a disk. Its text goes on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    StartedFromIt,
    WriteProtected,
    TooSmall,
    InUse,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::StartedFromIt => f.write_str("Doma runs from this drive"),
            Refusal::WriteProtected => f.write_str("It is write-protected"),
            Refusal::TooSmall => write!(f, "Too small. Doma needs {}", size(LEAST_BYTES)),
            Refusal::InUse => f.write_str("Something on it is in use"),
        }
    }
}

/// A piece of a disk, now or afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Such as `Windows` or `Doma`.
    pub name: String,
    pub bytes: u64,
    /// Such as `Start files` or `Encrypted. Doma, your apps and your files`. May be empty.
    pub detail: String,
    /// Nothing is there.
    pub free: bool,
}

/// Which disk exactly. All of it is compared again right before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The kernel's name for it, such as `nvme0n1`. Another disk can get the same one later.
    pub name: String,
    /// The number of the device, major and minor.
    pub number: (u32, u32),
    /// The kernel counts every disk that appears. The same drive has another number after it was pulled out.
    pub sequence: u64,
    pub bytes: u64,
    pub model: String,
    pub serial: Option<String>,
}

impl Identity {
    /// The path that leads to this disk and never to another one.
    pub(crate) fn exact_path(&self) -> String {
        format!("/dev/disk/by-diskseq/{}", self.sequence)
    }
}

/// The disks as they are right now, those that Doma can use first.
pub fn list(places: &Places) -> Result<Vec<Disk>> {
    let folder = places.sys.join("block");
    std::fs::read_dir(&folder).map_err(crate::error::at(&folder))?;
    let around = Around::read(places);
    let mut disks: Vec<Disk> = names(&folder)
        .iter()
        .filter_map(|name| read(places, &around, name))
        .collect();
    disks.sort_by_key(|disk| {
        (
            disk.refused.is_some(),
            disk.removable,
            std::cmp::Reverse(disk.bytes),
        )
    });
    Ok(disks)
}

/// The same disk again, as it is now. An error if it is gone or has changed.
pub fn again(places: &Places, known: &Identity) -> Result<Disk> {
    let around = Around::read(places);
    read(places, &around, &known.name)
        .filter(|disk| disk.identity == *known)
        .ok_or_else(|| {
            Error::new(
                Kind::Gone,
                format!(
                    "{} isn't there any more, or another disk has taken its place.",
                    known.model
                ),
                "Look for disks again.",
            )
        })
}

/// The disk that this system was started from.
pub(crate) fn boot_drive(places: &Places) -> Option<Disk> {
    let around = Around::read(places);
    let name = around.started_from.iter().next()?;
    read(places, &around, name)
}

fn read(places: &Places, around: &Around, name: &str) -> Option<Disk> {
    let folder = places.sys.join("block").join(name);
    if !is_disk(&folder, name) {
        return None;
    }
    let bytes = number(&folder.join("size"))?
        .checked_mul(SECTOR)
        .filter(|bytes| *bytes > 0)?;
    let number_text = line(&folder.join("dev"))?;
    let (major, minor) = number_text.split_once(':')?;
    let udev = Record::read(&places.udev, &format!("b{number_text}"));
    let removable = udev.get("ID_BUS") == Some("usb")
        || number(&folder.join("removable")) == Some(1)
        || name.starts_with("mmcblk") && line(&folder.join("device/type")).as_deref() == Some("SD");
    let model = model(&folder, name, &udev);
    let identity = Identity {
        name: name.to_owned(),
        number: (major.parse().ok()?, minor.parse().ok()?),
        sequence: number(&folder.join("diskseq"))?,
        bytes,
        model: model.clone(),
        serial: [
            line(&folder.join("device/serial")),
            line(&folder.join("serial")),
        ]
        .into_iter()
        .flatten()
        .find_map(|serial| shown(&serial))
        .or_else(|| udev.get("ID_SERIAL_SHORT").and_then(shown)),
    };
    let refused = if around.started_from.contains(name) {
        Some(Refusal::StartedFromIt)
    } else if number(&folder.join("ro")) == Some(1) {
        Some(Refusal::WriteProtected)
    } else if around.in_use.contains(name) {
        Some(Refusal::InUse)
    } else {
        (bytes < LEAST_BYTES).then_some(Refusal::TooSmall)
    };
    Some(Disk {
        id: stable_path(&udev, &identity),
        model,
        bytes,
        parts: parts(places, &folder, &udev, bytes),
        refused,
        removable,
        identity,
    })
}

/// Whether this is a disk one can hold in the hand. Everything else is made by the kernel, or is a part of a disk.
fn is_disk(folder: &Path, name: &str) -> bool {
    let kinds = ["nvme", "sd", "vd", "xvd", "hd", "mmcblk", "ufs", "pmem"];
    let real = kinds.iter().any(|kind| name.starts_with(kind));
    // The small partitions of a memory chip that its maker uses.
    let special = name.contains("boot") || name.contains("rpmb") || name.contains("gp");
    let hidden = number(&folder.join("hidden")) == Some(1);
    real && !special && !hidden
}

fn model(folder: &Path, name: &str, udev: &Record) -> String {
    // The kernel cuts the name of SATA and USB drives after 16 characters. udev has all of it.
    let own = line(&folder.join("device/model"))
        .as_deref()
        .and_then(shown);
    let long = udev.decoded("ID_MODEL_ENC").or_else(|| {
        udev.get("ID_MODEL")
            .and_then(|m| shown(&m.replace('_', " ")))
    });
    let model = match name.starts_with("nvme") {
        true => own.or(long),
        false => long.or(own),
    };
    let model = model.or_else(|| line(&folder.join("device/name")).as_deref().and_then(shown));
    let maker = udev.decoded("ID_VENDOR_ENC").or_else(|| {
        line(&folder.join("device/vendor"))
            .as_deref()
            .and_then(shown)
    });
    match (maker, model) {
        // `ATA` is how it is connected, and virtual disks have a number there.
        (Some(maker), Some(model))
            if !model.to_lowercase().starts_with(&maker.to_lowercase())
                && maker != "ATA"
                && !maker.starts_with("0x") =>
        {
            format!("{maker} {model}")
        }
        (_, Some(model)) => model,
        _ if name.starts_with("vd") || name.starts_with("xvd") => "Virtual disk".into(),
        _ if name.starts_with("mmcblk") => "SD card".into(),
        _ => "Disk".into(),
    }
}

fn stable_path(udev: &Record, identity: &Identity) -> String {
    let named = |start: &str| udev.links.iter().find(|link| link.starts_with(start));
    let numbers = [
        "disk/by-id/wwn-",
        "disk/by-id/nvme-eui.",
        "disk/by-id/nvme-nvme.",
    ];
    let readable = udev.links.iter().find(|link| {
        link.starts_with("disk/by-id/") && !numbers.iter().any(|kind| link.starts_with(kind))
    });
    match readable
        .or_else(|| named("disk/by-id/"))
        .or_else(|| named("disk/by-path/"))
    {
        Some(link) => format!("/dev/{link}"),
        // A virtual disk without a serial number.
        None => format!("/dev/{}", identity.name),
    }
}

/// Which partitions there are, in their order, and the free space between them.
fn parts(places: &Places, folder: &Path, udev: &Record, bytes: u64) -> Vec<Part> {
    let mut found: Vec<(u64, Part)> = names(folder)
        .iter()
        .map(|name| folder.join(name))
        .filter(|part| part.join("partition").is_file())
        .filter_map(|part| {
            let (start, sectors) = (number(&part.join("start"))?, number(&part.join("size"))?);
            let record = Record::read(&places.udev, &format!("b{}", line(&part.join("dev"))?));
            let (name, detail) =
                content(&record).unwrap_or_else(|| ("Unknown".into(), String::new()));
            let bytes = sectors.saturating_mul(SECTOR);
            Some((
                start.saturating_mul(SECTOR),
                Part {
                    name,
                    bytes,
                    detail,
                    free: false,
                },
            ))
        })
        .collect();
    if found.is_empty() {
        // Some drives have a file system without any partition.
        return match content(udev) {
            Some((name, detail)) => vec![Part {
                name,
                bytes,
                detail,
                free: false,
            }],
            None => vec![free(bytes)],
        };
    }
    found.sort_by_key(|(start, _)| *start);
    let mut parts = Vec::new();
    let mut end = 0;
    for (start, part) in found {
        let gap = start.saturating_sub(end);
        if gap >= GAP {
            parts.push(free(gap));
        }
        end = end.max(start.saturating_add(part.bytes));
        parts.push(part);
    }
    let rest = bytes.saturating_sub(end);
    if rest >= GAP {
        parts.push(free(rest));
    }
    parts
}

fn free(bytes: u64) -> Part {
    Part {
        name: "Free".into(),
        bytes,
        detail: String::new(),
        free: true,
    }
}

/// What is in a partition, in words that somebody recognizes before it is erased.
fn content(udev: &Record) -> Option<(String, String)> {
    let label = udev.decoded("ID_FS_LABEL_ENC").or_else(|| {
        udev.decoded("ID_PART_ENTRY_NAME")
            .filter(|name| !name.starts_with("primary"))
    });
    let kind = udev.get("ID_FS_TYPE").unwrap_or_default();
    let partition = udev
        .get("ID_PART_ENTRY_TYPE")
        .unwrap_or_default()
        .to_lowercase();
    let plain = match (partition.as_str(), kind) {
        ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", _) => {
            return Some(("Start files".into(), String::new()));
        }
        ("e3c9e316-0b5c-4db8-817d-f92df00215ae", _) => "Windows, reserved",
        ("de94bba4-06d1-4d40-a16a-bfd50179d6ac", _) => "Windows, repair",
        (_, "BitLocker") => "Windows, encrypted",
        (_, "ntfs") => "Windows",
        (_, "crypto_LUKS") => "Encrypted Linux",
        (_, "ext4" | "ext3" | "ext2" | "xfs" | "btrfs" | "f2fs" | "bcachefs") => "Linux",
        (_, "swap") => "Linux, memory",
        (_, "LVM2_member" | "linux_raid_member" | "zfs_member") => "Part of a Linux storage pool",
        (_, "apfs" | "hfsplus") => "macOS",
        (_, "vfat" | "exfat") => "Files",
        (_, "iso9660") => "Image",
        ("", "") => return None,
        _ => "Unknown",
    };
    Some(match label {
        Some(label) if label.to_lowercase() != plain.to_lowercase() => (label, plain.into()),
        _ => (plain.into(), String::new()),
    })
}

/// What the running system uses. Names of whole disks.
#[derive(Debug, Default)]
struct Around {
    started_from: BTreeSet<String>,
    in_use: BTreeSet<String>,
}

impl Around {
    fn read(places: &Places) -> Around {
        let mut around = Around::default();
        let mounts =
            std::fs::read_to_string(places.proc.join("self/mountinfo")).unwrap_or_default();
        for line in mounts.lines() {
            // `36 35 259:1 /root /mnt rw,noatime shared:1 - btrfs /dev/nvme0n1p1 rw`
            let mut fields = line.split(' ');
            let (Some(number), Some(place)) = (fields.nth(2), fields.nth(1)) else {
                continue;
            };
            let place = PathBuf::from(unescaped(place));
            let mut disks = disks_below(places, number);
            // Btrfs has a made-up number there, and names the device at the end.
            let source = line
                .split_once(" - ")
                .and_then(|(_, rest)| rest.split(' ').nth(1));
            if let Some(source) = source.filter(|source| source.starts_with("/dev/")) {
                let device = places.device(&unescaped(source));
                let device = device.canonicalize().unwrap_or(device);
                disks.extend(
                    device
                        .file_name()
                        .and_then(|name| numbered(places, name.to_str()?))
                        .iter()
                        .flat_map(|n| disks_below(places, n)),
                );
            }
            if place == places.drive {
                around.started_from.extend(disks.iter().cloned());
            }
            // What an attempt before this one left behind is ours, and is cleared away before the next one.
            if !place.starts_with(&places.target) && !place.starts_with(&places.work) {
                around.in_use.extend(disks);
            }
        }
        let swaps = std::fs::read_to_string(places.proc.join("swaps")).unwrap_or_default();
        for line in swaps.lines().skip(1) {
            let device = line.split_whitespace().next().unwrap_or_default();
            let name = device.rsplit('/').next().unwrap_or_default();
            if let Some(number) = numbered(places, name) {
                around.in_use.extend(disks_below(places, &number));
            }
        }
        around
    }
}

/// `259:1` for `nvme0n1p1`.
fn numbered(places: &Places, name: &str) -> Option<String> {
    line(&places.sys.join("class/block").join(name).join("dev"))
}

/// The names of the disks that a device such as `253:0` lies on, through encryption, loops and storage pools.
fn disks_below(places: &Places, number: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut open = vec![places.sys.join("dev/block").join(number)];
    let mut seen = BTreeSet::new();
    while let Some(folder) = open.pop() {
        let Ok(folder) = folder.canonicalize() else {
            continue;
        };
        if !seen.insert(folder.clone()) {
            continue;
        }
        let below = names(&folder.join("slaves"));
        open.extend(
            below
                .iter()
                .map(|name| places.sys.join("class/block").join(name)),
        );
        if let Some(file) = line(&folder.join("loop/backing_file"))
            && let Some(name) = file.strip_prefix("/dev/")
        {
            open.push(places.sys.join("class/block").join(name));
        }
        // The folder of a partition is in the folder of its disk.
        let disk = match folder.join("partition").is_file() {
            true => folder.parent(),
            false => Some(folder.as_path()),
        };
        if let Some(name) = disk
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
        {
            found.insert(name.to_owned());
        }
    }
    found
}

/// What the kernel has opened on a disk by itself or for somebody: storage pools and encrypted partitions, whatever lies on
/// top first.
pub(crate) fn opened_on(places: &Places, disk: &str) -> Vec<Opened> {
    let folder = places.sys.join("block").join(disk);
    let mut below = vec![folder.clone()];
    below.extend(
        names(&folder)
            .iter()
            .map(|name| folder.join(name))
            .filter(|part| part.join("partition").is_file()),
    );
    let mut found = Vec::new();
    for device in below {
        opened_above(places, &device, &mut found);
    }
    found
        .into_iter()
        .map(|device| match line(&device.join("dm/name")) {
            Some(name) => Opened::Mapped(name),
            None => Opened::Other(device.file_name().unwrap_or_default().into()),
        })
        .collect()
}

pub(crate) enum Opened {
    /// The name below `/dev/mapper`.
    Mapped(String),
    /// The name below `/dev`, such as `md127`.
    Other(std::ffi::OsString),
}

fn opened_above(places: &Places, device: &Path, found: &mut Vec<PathBuf>) {
    for name in names(&device.join("holders")) {
        let above = places.sys.join("class/block").join(name);
        // One volume can lie on several partitions.
        if !found.contains(&above) {
            opened_above(places, &above, found);
            found.push(above);
        }
    }
}

/// Whether a path such as `/dev/disk/by-uuid/x` leads to this disk or to a part of it.
pub(crate) fn lies_on(places: &Places, path: &str, disk: &str) -> bool {
    let Ok(device) = places.device(path).canonicalize() else {
        return false;
    };
    let number = device
        .file_name()
        .and_then(|name| numbered(places, name.to_str()?));
    number.is_some_and(|number| disks_below(places, &number).contains(disk))
}

/// The disks below something that is open as `/dev/mapper/<name>`. `None` if nothing is.
pub(crate) fn mapped(places: &Places, name: &str) -> Option<BTreeSet<String>> {
    let folder = places.sys.join("class/block");
    let device = names(&folder)
        .into_iter()
        .find(|device| line(&folder.join(device).join("dm/name")).as_deref() == Some(name))?;
    Some(disks_below(places, &numbered(places, &device)?))
}

pub(crate) fn is_read_only(places: &Places, name: &str) -> bool {
    number(&places.sys.join("block").join(name).join("ro")) == Some(1)
}

/// The kernel writes a space in a path as `\040`.
pub(crate) fn unescaped(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let octal = |digit: u8| {
            (b'0'..=b'7')
                .contains(&digit)
                .then(|| u32::from(digit - b'0'))
        };
        if let [b'\\', a, b, c, after @ ..] = rest
            && let (Some(a), Some(b), Some(c)) = (octal(*a), octal(*b), octal(*c))
        {
            bytes.push((a * 64 + b * 8 + c) as u8);
            rest = after;
        } else {
            bytes.push(*first);
            rest = after;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Whether something is mounted at this place now.
pub(crate) fn is_mounted(places: &Places, at: &Path) -> bool {
    let mounts = std::fs::read_to_string(places.proc.join("self/mountinfo")).unwrap_or_default();
    mounts.lines().any(|line| {
        line.split(' ')
            .nth(4)
            .is_some_and(|place| Path::new(&unescaped(place)) == at)
    })
}
