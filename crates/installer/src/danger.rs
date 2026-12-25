//! The dangerous calls. **Everything that writes to a device is in this file**, and a test makes sure that no other file
//! of this crate names one of the programs that do.
//!
//! | Call | Writes to | When |
//! | --- | --- | --- |
//! | [`partition`] | The disk that the owner chose. Erases it | Step 5 |
//! | [`fresh_root`] | The file system that `partition` made | The end of step 7 |
//! | [`make_room`] | The free space behind the image on the drive that Doma was started from | Step 2, only if something has to be downloaded |
//! | [`write_image`] | The USB drive that the owner chose. Erases it | **Write to USB** |
//!
//! The two that erase need a [`Claim`]. There is one way to get it: say with a [`Consent`] exactly which disk the owner has
//! agreed to erase. Its name, number, size, model and serial number, and the number that the kernel gives to every disk
//! that appears, are then compared with the disk that is there right now. And nobody else may be using it.
//!
//! Before a disk is erased, [`partition`] also closes the storage pools and encrypted partitions that are open on it.
//!
//! [`make_room`] takes no disk at all. It finds the drive that Doma runs from by itself, and stays behind its image.

use crate::disks::{self, Disk, Identity, Refusal};
use crate::error::{Error, Kind, Result, at};
use crate::job::{Job, Meter, Report};
use crate::places::{Devices, Places};
use crate::plan::{MAPPER, Plan};
use crate::programs::{Call, SecretFile};
use crate::secret::Secret;
use crate::words::size;
use rustix::fs::{Advice, FileType, Mode, OFlags};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};

const MIB: u64 = 1 << 20;
const CHUNK: usize = 4 << 20;
/// How much may wait in memory while an image is written. Otherwise the progress would be at 100 for minutes.
const UNWRITTEN: u64 = 64 << 20;

/// The owner's word that this one disk may be erased.
///
/// Make one only from the answer to a question that named the model and the size of the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consent {
    disk: Identity,
    purpose: Purpose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Install,
    WriteImage,
}

impl Consent {
    /// The owner wants Doma on this disk.
    pub fn to_install(disk: &Disk) -> Consent {
        Consent {
            disk: disk.identity.clone(),
            purpose: Purpose::Install,
        }
    }

    /// The owner wants an image on this drive.
    pub fn to_write_image(disk: &Disk) -> Consent {
        Consent {
            disk: disk.identity.clone(),
            purpose: Purpose::WriteImage,
        }
    }
}

/// A disk that is certainly the right one, opened for writing. Nobody else can use it meanwhile.
#[derive(Debug)]
pub struct Claim {
    file: File,
    disk: Disk,
    purpose: Purpose,
}

/// The disk that the owner has agreed to erase, if it is still that one and nobody uses it.
fn agreed(places: &Places, consent: &Consent) -> Result<Disk> {
    let disk = disks::again(places, &consent.disk)?;
    // Too small for Doma isn't too small for an image.
    let fine = consent.purpose == Purpose::WriteImage && disk.refused == Some(Refusal::TooSmall);
    if let Some(why) = disk.refused.filter(|_| !fine) {
        return Err(match why {
            Refusal::InUse => in_use(&disk),
            why => Error::refused(
                format!("Doma doesn't write to {}. {why}.", disk.model),
                "Choose another one.",
            ),
        });
    }
    Ok(disk)
}

impl Claim {
    pub fn new(places: &Places, consent: &Consent) -> Result<Claim> {
        let wanted = &consent.disk;
        let disk = agreed(places, consent)?;
        let path = places.device(&wanted.exact_path());
        // The link says which disk it is, and the disk itself is opened without following another one.
        let path = path.canonicalize().map_err(at(&path))?;
        let flags = OFlags::RDWR | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let file = match rustix::fs::open(&path, flags, Mode::empty()) {
            Ok(file) => File::from(file),
            Err(rustix::io::Errno::BUSY) => {
                return Err(in_use(&disk));
            }
            Err(error) => return Err(at(&path)(error)),
        };
        check(places, &file, &path, wanted)?;
        Ok(Claim {
            file,
            disk,
            purpose: consent.purpose,
        })
    }
}

fn in_use(disk: &Disk) -> Error {
    Error::new(
        Kind::Busy,
        format!("Something on {} is in use.", disk.model),
        "Close it or eject the drive, and try again.",
    )
}

/// Compares what was opened with what was agreed on. The name of a device can lead to another disk a moment later.
fn check(places: &Places, file: &File, path: &Path, wanted: &Identity) -> Result<()> {
    let other = || {
        Error::new(
            Kind::Gone,
            format!(
                "{} isn't {} any more. Nothing was written.",
                path.display(),
                wanted.model
            ),
            "Look for disks again.",
        )
    };
    let stat = rustix::fs::fstat(file).map_err(at(path))?;
    let right = match places.devices {
        Devices::Real => {
            FileType::from_raw_mode(stat.st_mode) == FileType::BlockDevice
                && (
                    rustix::fs::major(stat.st_rdev),
                    rustix::fs::minor(stat.st_rdev),
                ) == wanted.number
        }
        // A test never gets near a real disk.
        Devices::Files => {
            FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && path.starts_with(&places.dev)
        }
    };
    let bytes = rustix::fs::seek(file, rustix::fs::SeekFrom::End(0)).map_err(at(path))?;
    if right && bytes == wanted.bytes {
        Ok(())
    } else {
        Err(other())
    }
}

/// The whole program that disko gets. The plan is data beside it and never becomes code.
const LAYOUT_NIX: &str =
    "{ ... }: { disko.devices = builtins.fromJSON (builtins.readFile ./layout.json); }\n";

/// Step 5: erases the disk and makes the one from the plan. Mounts it at [`Places::target`].
///
/// Says [`Report::DiskChanged`] right before anything is written.
pub fn partition(
    places: &Places,
    consent: &Consent,
    plan: &Plan,
    passphrase: Option<&Secret>,
    job: &Job,
) -> Result<()> {
    if plan.disk.identity != consent.disk || consent.purpose != Purpose::Install {
        return Err(Error::refused(
            "This plan is for another disk than the one you confirmed.",
            "Go back to the plan.",
        ));
    }
    let key = match (plan.encrypted, passphrase) {
        (true, Some(passphrase)) if !passphrase.is_empty() => Some(SecretFile::new(
            places,
            "passphrase",
            passphrase.expose().as_bytes(),
        )?),
        (true, _) => {
            return Err(Error::refused(
                "The disk needs a passphrase.",
                "Choose one.",
            ));
        }
        (false, _) => None,
    };
    let key_path = match &key {
        Some(key) => Some(
            key.path()
                .to_str()
                .ok_or_else(|| Error::other("The installer's folder has an odd name."))?,
        ),
        None => None,
    };
    let folder = places.work.join("layout");
    std::fs::create_dir_all(&folder).map_err(at(&folder))?;
    let layout = plan.layout(key_path).to_string();
    for (name, text) in [("layout.json", layout.as_str()), ("layout.nix", LAYOUT_NIX)] {
        let path = folder.join(name);
        std::fs::write(&path, text).map_err(at(&path))?;
    }
    std::fs::create_dir_all(&places.target).map_err(at(&places.target))?;

    // disko has its script built on the spot. If something for that is missing, the disk is still whole.
    agreed(places, consent)?;
    let disko = || {
        Call::new("disko")
            .args([
                "--mode",
                "destroy,format,mount",
                "--yes-wipe-all-disks",
                "--root-mountpoint",
            ])
            .arg(&places.target)
    };
    disko()
        .arg("--dry-run")
        .arg(folder.join("layout.nix"))
        .run(places, job, "prepare the partitioning")?;

    clear_leftovers(places, &consent.disk, job)?;
    close_old(places, consent, job)?;
    let claim = Claim::new(places, consent)?;
    job.check()?;
    job.report(Report::DiskChanged);
    job.say(format!("Erasing {}", claim.disk.model));
    // disko has to open the disk itself, and it takes the path that never leads to another one.
    drop(claim);
    disko()
        .arg(folder.join("layout.nix"))
        .follow(places, job, "partition the disk", |line| {
            let said = [
                ("+ sgdisk", "Making the partitions"),
                ("+ cryptsetup -q luksFormat", "Encrypting the disk"),
                ("+ mkfs", "Making the file system"),
            ];
            if let Some((_, text)) = said.iter().find(|(start, _)| {
                line.trim_start_matches('+')
                    .trim_start()
                    .starts_with(&start[2..])
            }) {
                job.say(*text);
            }
        })?;

    // The system will look for the disk by these names.
    let hardware = plan.hardware();
    for path in [Some(&hardware.device), hardware.boot.as_ref()]
        .into_iter()
        .flatten()
    {
        if !disks::lies_on(places, path, &consent.disk.name) {
            return Err(Error::other(format!(
                "{path} isn't on {} after partitioning it.",
                plan.disk.model
            )));
        }
    }
    Ok(())
}

/// Closes what an attempt before this one has left open. Touches nothing that isn't the installer's own.
fn clear_leftovers(places: &Places, disk: &Identity, job: &Job) -> Result<()> {
    for place in [places.work.join("top"), places.target.clone()] {
        if disks::is_mounted(places, &place) {
            unmount(places, &place, job)?;
        }
    }
    match disks::mapped(places, MAPPER) {
        None => Ok(()),
        Some(on) if on.contains(&disk.name) => close(places, job),
        Some(_) => Err(Error::new(
            Kind::Busy,
            "Another disk of this computer is open under the name \"doma\".",
            "Remove that disk, or restart from the drive without opening it.",
        )),
    }
}

/// Closes storage pools and encrypted partitions of the system that was on the disk before. The live system opens the pools
/// by itself as soon as it sees them, and the kernel keeps the disk for them, although nobody uses them. This writes
/// nothing to the disk, and refuses if something on it is mounted.
fn close_old(places: &Places, consent: &Consent, job: &Job) -> Result<()> {
    let disk = agreed(places, consent)?;
    for old in disks::opened_on(places, &disk.identity.name) {
        let call = match &old {
            disks::Opened::Mapped(name) => {
                Call::new("dmsetup").args(["remove", "--retry", "--", name])
            }
            disks::Opened::Other(name) => Call::new("mdadm")
                .arg("--stop")
                .arg(Path::new("/dev").join(name)),
        };
        call.run(places, job, "close what was on this disk")
            .map_err(|error| match error.is_cancelled() {
                true => error,
                false => in_use(&disk).with_details(error.details),
            })?;
    }
    Ok(())
}

fn unmount(places: &Places, place: &Path, job: &Job) -> Result<()> {
    Call::new("umount").arg("--recursive").arg(place).run(
        places,
        job,
        "finish writing to the disk",
    )?;
    Ok(())
}

fn close(places: &Places, job: &Job) -> Result<()> {
    Call::new("cryptsetup")
        .args(["close", MAPPER])
        .run(places, job, "close the disk")?;
    Ok(())
}

/// After a failure or a stop: lets go of the disk, as well as that is possible.
pub(crate) fn let_go(places: &Places, plan: &Plan) {
    // The job was stopped, and this has to happen anyway.
    let _ = clear_leftovers(places, &plan.disk.identity, &Job::quiet());
}

/// The end of step 7: throws away the root that the installation has used, so that its leftovers don't show up under
/// **Cleared away**, and makes a new one. `fill` gets the new root while it can be written to. Then closes the disk.
pub fn fresh_root(
    places: &Places,
    plan: &Plan,
    job: &Job,
    fill: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    unmount(places, &places.target, job)?;
    let top = places.work.join("top");
    std::fs::create_dir_all(&top).map_err(at(&top))?;
    Call::new("mount")
        .args(["-t", "btrfs", "-o", "subvolid=5,noatime"])
        .arg(places.device(&plan.file_system()))
        .arg(&top)
        .run(places, job, "open the new disk")?;
    let root = top.join("root");
    Call::new("btrfs")
        .args(["subvolume", "delete", "--recursive"])
        .arg(&root)
        .run(places, job, "clear the new disk")?;
    Call::new("btrfs")
        .args(["subvolume", "create"])
        .arg(&root)
        .run(places, job, "clear the new disk")?;
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).map_err(at(&root))?;
    let filled = fill(&root);
    // Also after a problem, or the disk would stay in use. Unmounting writes everything out.
    let unmounted = unmount(places, &top, &Job::quiet());
    filled?;
    unmounted?;
    if plan.encrypted {
        close(places, job)?;
    }
    Ok(())
}

// Room on the drive

/// The name of the file system in the free space of the drive.
const ROOM: &str = "doma-room";

/// Makes the free space of the drive that Doma was started from usable, and returns the folder. If it was made before, what
/// has been downloaded is still there.
///
/// No partition is added: the image and its partition table stay as they are.
pub fn make_room(places: &Places, needed: u64, job: &Job) -> Result<PathBuf> {
    let folder = places.work.join("room");
    if disks::is_mounted(places, &folder) {
        return Ok(folder);
    }
    let too_small = |free: u64| {
        Error::refused(
            format!(
                "The drive has {} of free space, and the download needs {}.",
                size(free),
                size(needed)
            ),
            "Write the image to a larger drive.",
        )
    };
    let Some(drive) = disks::boot_drive(places) else {
        return Err(Error::refused(
            "Doma can't find the drive that it was started from, so there is no place for the download.",
            "Leave the drive connected, and start from it again.",
        ));
    };
    if disks::is_read_only(places, &drive.identity.name) {
        return Err(Error::refused(
            "The drive is write-protected, so there is no place for the download.",
            "Write the image to a USB drive that can be written to.",
        ));
    }
    let path = places.device(&drive.identity.exact_path());
    let path = path.canonicalize().map_err(at(&path))?;
    let device = File::open(&path).map_err(at(&path))?;
    check(places, &device, &path, &drive.identity)?;
    // The last megabyte can hold a second partition table.
    let start = image_end(&device)
        .map_err(at(&path))?
        .map(|end| (end.div_ceil(MIB) + 1) * MIB);
    let end = drive.bytes / MIB * MIB - MIB;
    let free = start.map_or(0, |start| end.saturating_sub(start));
    // The file system needs some of it for itself.
    if free / 20 * 19 < needed.max(64 * MIB) {
        return Err(too_small(free));
    }

    job.say("Preparing the drive for the download");
    let device = Call::new("losetup")
        .args(["--find", "--show", "--offset"])
        .arg(start.unwrap_or(end).to_string())
        .arg("--sizelimit")
        .arg(free.to_string())
        .arg(&path)
        .run(places, job, "use the free space of the drive")?
        .text();
    let is_loop = device
        .strip_prefix("/dev/loop")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if !is_loop {
        return Err(Error::other(
            "Doma couldn't use the free space of the drive: losetup gave no device.",
        ));
    }
    let made = open_room(places, &device, &folder, job);
    // Goes away together with the mount, or right now if there is none.
    let _ = Call::new("losetup").args(["--detach", &device]).run(
        places,
        &Job::quiet(),
        "let go of the drive",
    );
    made.map(|()| folder)
}

fn open_room(places: &Places, device: &str, folder: &Path, job: &Job) -> Result<()> {
    std::fs::create_dir_all(folder).map_err(at(folder))?;
    let label = Call::new("blkid")
        .args([
            "--probe",
            "--match-tag",
            "LABEL",
            "--output",
            "value",
            device,
        ])
        .output(places, job, |_| {})?;
    let mount = || {
        Call::new("mount")
            .args(["-t", "ext4", "-o", "noatime,nosuid,nodev", device])
            .arg(folder)
            .run(places, job, "open the free space of the drive")
            .map(drop)
    };
    if label.success && label.text() == ROOM && mount().is_ok() {
        return Ok(());
    }
    job.check()?;
    // Nobody has used it, or it can't be read any more. It only ever held downloads.
    Call::new("mkfs.ext4")
        .args(["-q", "-F", "-m", "0", "-L", ROOM, device])
        .run(places, job, "use the free space of the drive")?;
    mount()
}

/// Shows the store in the free space of the drive to everybody, and lets nobody write there.
pub(crate) fn show_room(places: &Places, room: &Path, at_place: &Path, job: &Job) -> Result<()> {
    if disks::is_mounted(places, at_place) {
        return Ok(());
    }
    Call::new("mount")
        .args(["--bind", "-o", "ro"])
        .arg(room.join("store/nix/store"))
        .arg(at_place)
        .run(places, job, "open the downloaded apps")
        .map(drop)
}

/// Where the image on a drive ends, or `None` if there is no image. Takes the largest of everything that claims a place:
/// the file system of the image, and both kinds of partition table.
fn image_end(device: &File) -> std::io::Result<Option<u64>> {
    let mut sector = [0u8; 2048];
    device.read_exact_at(&mut sector, 16 * 2048)?;
    let number = |bytes: &[u8]| {
        bytes
            .iter()
            .rev()
            .fold(0u64, |sum, byte| sum << 8 | u64::from(*byte))
    };
    if sector[0] != 1 || &sector[1..6] != b"CD001" {
        return Ok(None);
    }
    let mut end = number(&sector[80..84]) * number(&sector[128..130]);

    device.read_exact_at(&mut sector, 0)?;
    if sector[510..512] == [0x55, 0xaa] {
        for entry in sector[446..510].chunks(16) {
            let covers_everything =
                entry[4] == 0xee && number(&entry[12..16]) == u64::from(u32::MAX);
            if entry[4] != 0 && !covers_everything {
                end = end.max((number(&entry[8..12]) + number(&entry[12..16])) * 512);
            }
        }
    }
    if &sector[512..520] == b"EFI PART" {
        // Its second copy is behind everything else.
        end = end.max(
            number(&sector[512 + 32..512 + 40])
                .saturating_add(1)
                .saturating_mul(512),
        );
    }
    Ok(Some(end))
}

// Write to USB

/// Erases the drive, writes the image to it, reads all of it back and compares.
///
/// `checksum` is the SHA-256 that was made with the image. The beginning of the image is written last, so a drive that was
/// pulled out too early doesn't start instead of starting with half a system.
pub fn write_image(
    claim: Claim,
    image: &Path,
    checksum: Option<[u8; 32]>,
    job: &Job,
) -> Result<()> {
    if claim.purpose != Purpose::WriteImage {
        return Err(Error::refused(
            "This disk wasn't confirmed for an image.",
            "Choose the drive again.",
        ));
    }
    let source = File::open(image).map_err(at(image))?;
    let about = source.metadata().map_err(at(image))?;
    let bytes = about.len();
    let model = &claim.disk.model;
    if !about.is_file() || image_end(&source).ok().flatten().is_none() {
        return Err(Error::refused(
            format!(
                "{} isn't an image that a computer can start from.",
                image.display()
            ),
            "",
        ));
    }
    if bytes > claim.disk.bytes {
        let (needed, has) = (size(bytes), size(claim.disk.bytes));
        return Err(Error::refused(
            format!("The image has {needed}, and {model} holds {has}."),
            "Choose a larger drive.",
        ));
    }
    let failed = |error: std::io::Error| {
        use rustix::io::Errno;
        let gone = Errno::from_io_error(&error)
            .is_some_and(|error| [Errno::NODEV, Errno::NXIO].contains(&error));
        let (kind, fix) = match gone {
            true => (Kind::Gone, "Connect it again, and start over."),
            false => (Kind::Other, "Try another drive."),
        };
        Error::new(kind, format!("{model} can't be written to: {error}."), fix)
    };
    let device = &claim.file;
    let mut meter = Meter::new(job, bytes.saturating_mul(2));
    job.check()?;
    job.report(Report::DiskChanged);
    meter.text("Writing");

    let head = MIB.min(bytes);
    let zeros = vec![0; MIB as usize];
    device
        .write_all_at(&zeros[..head as usize], 0)
        .map_err(failed)?;
    if claim.disk.bytes >= bytes + 2 * MIB {
        // An old partition table can have a copy at the very end.
        device
            .write_all_at(&zeros, claim.disk.bytes - MIB)
            .map_err(failed)?;
    }
    device.sync_data().map_err(failed)?;

    let mut buffer = vec![0; CHUNK];
    let mut hash = Sha256::new();
    let mut first = vec![0; head as usize];
    source.read_exact_at(&mut first, 0).map_err(at(image))?;
    hash.update(&first);
    let (mut place, mut unwritten) = (head, 0);
    while place < bytes {
        let part = &mut buffer[..CHUNK.min((bytes - place) as usize)];
        source.read_exact_at(part, place).map_err(at(image))?;
        hash.update(&*part);
        device.write_all_at(part, place).map_err(failed)?;
        place += part.len() as u64;
        unwritten += part.len() as u64;
        if unwritten >= UNWRITTEN {
            device.sync_data().map_err(failed)?;
            unwritten = 0;
        }
        if !meter.add(part.len() as u64) {
            return Err(Error::cancelled());
        }
    }
    let hash: [u8; 32] = hash.finalize().into();
    if checksum.is_some_and(|expected| expected != hash) {
        return Err(Error::other(format!(
            "{} is damaged. Nothing useful is on {model} now.",
            image.display()
        )));
    }
    device.write_all_at(&first, 0).map_err(failed)?;
    device.sync_all().map_err(failed)?;
    meter.add(head);

    meter.text("Checking what was written");
    if read_back(device, bytes, &mut meter)
        .map_err(failed)?
        .ok_or_else(Error::cancelled)?
        != hash
    {
        return Err(Error::new(
            Kind::Other,
            format!("{model} doesn't give back what was written to it."),
            "Don't use it any more. Try another drive.",
        ));
    }
    Ok(())
}

/// The hash of what is really on the device, and not of what the kernel still has in memory. `None` if it was stopped.
fn read_back(device: &File, bytes: u64, meter: &mut Meter) -> std::io::Result<Option<[u8; 32]>> {
    const ALIGNMENT: usize = 4096;
    rustix::fs::fadvise(device, 0, None, Advice::DontNeed)?;
    let flags = rustix::fs::fcntl_getfl(device)?;
    // Past the kernel's memory. Not every file can do that, and then the line above has to be enough.
    let direct = rustix::fs::fcntl_setfl(device, flags | OFlags::DIRECT).is_ok();
    let mut buffer = vec![0u8; CHUNK + ALIGNMENT];
    let start = buffer.as_ptr().align_offset(ALIGNMENT);
    let buffer = &mut buffer[start..start + CHUNK];
    let mut hash = Sha256::new();
    let mut place = 0;
    let mut read_all = || {
        while place < bytes {
            // Whole blocks, also at the end of the image.
            let wanted = (bytes - place)
                .next_multiple_of(ALIGNMENT as u64)
                .min(CHUNK as u64) as usize;
            let count = match device.read_at(&mut buffer[..wanted], place) {
                Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Ok(count) => count.min((bytes - place) as usize),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            hash.update(&buffer[..count]);
            place += count as u64;
            if !meter.add(count as u64) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let complete = read_all();
    if direct {
        rustix::fs::fcntl_setfl(device, flags)?;
    }
    Ok(complete?.then(|| hash.finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Computer, stop_when};

    fn image(size: usize) -> Vec<u8> {
        let mut image: Vec<u8> = (0..size).map(|n| (n * 7 % 251) as u8).collect();
        image[510..520].fill(0);
        image[16 * 2048..16 * 2048 + 6].copy_from_slice(b"\x01CD001");
        image[16 * 2048 + 80..16 * 2048 + 84]
            .copy_from_slice(&((size / 2048) as u32).to_le_bytes());
        image[16 * 2048 + 128..16 * 2048 + 130].copy_from_slice(&2048u16.to_le_bytes());
        image
    }

    fn usb(computer: &Computer) -> Disk {
        computer.disk("sdb", "SanDisk Extreme", 24 << 20)
    }

    #[test]
    fn an_image_is_written_and_read_back() {
        let computer = Computer::new();
        let disk = usb(&computer);
        let image = image((9 << 20) + 4096 + 2048);
        let path = computer.path("doma.iso");
        std::fs::write(&path, &image).unwrap();
        let claim = Claim::new(&computer.places, &Consent::to_write_image(&disk)).unwrap();
        let checksum = Sha256::digest(&image).into();
        write_image(claim, &path, Some(checksum), &Job::quiet()).unwrap();
        let written = std::fs::read(computer.device("sdb")).unwrap();
        assert!(
            written[..image.len()] == image[..],
            "the image isn't on the drive"
        );
        // Old partition tables are gone, and what is between them doesn't matter.
        assert!(
            written[written.len() - MIB as usize..]
                .iter()
                .all(|byte| *byte == 0)
        );
    }

    #[test]
    fn a_drive_that_wasnt_finished_doesnt_start() {
        let computer = Computer::new();
        let disk = usb(&computer);
        let path = computer.path("doma.iso");
        std::fs::write(&path, image(9 << 20)).unwrap();
        let job = stop_when(
            |report| matches!(report, Report::Progress(progress) if progress.percent >= Some(20)),
        );
        let error = write_image(
            Claim::new(&computer.places, &Consent::to_write_image(&disk)).unwrap(),
            &path,
            None,
            &job,
        )
        .unwrap_err();
        assert!(error.is_cancelled(), "{error}");
        let written = std::fs::read(computer.device("sdb")).unwrap();
        assert!(written[..MIB as usize].iter().all(|byte| *byte == 0));

        // A damaged image leaves it like that, too.
        let claim = Claim::new(&computer.places, &Consent::to_write_image(&disk)).unwrap();
        let error = write_image(claim, &path, Some([1; 32]), &Job::quiet()).unwrap_err();
        assert!(error.message.contains("is damaged"), "{error}");
        assert!(
            std::fs::read(computer.device("sdb")).unwrap()[..MIB as usize]
                .iter()
                .all(|byte| *byte == 0)
        );
    }

    #[test]
    fn what_isnt_an_image_or_doesnt_fit_is_refused_before_writing() {
        let computer = Computer::new();
        let disk = usb(&computer);
        let before = std::fs::read(computer.device("sdb")).unwrap();
        let path = computer.path("x");
        for (content, part) in [
            (vec![1; 1 << 20], "isn't an image"),
            (Vec::new(), "isn't an image"),
            (image(32 << 20), "Choose a larger drive"),
        ] {
            std::fs::write(&path, content).unwrap();
            let claim = Claim::new(&computer.places, &Consent::to_write_image(&disk)).unwrap();
            let error = write_image(claim, &path, None, &Job::quiet()).unwrap_err();
            assert!(error.to_string().contains(part), "{error}");
        }
        assert!(before == std::fs::read(computer.device("sdb")).unwrap());
    }

    #[test]
    fn another_disk_in_the_same_place_is_refused() {
        let computer = Computer::new();
        let disk = computer.disk("sda", "Samsung SSD 870", 64_000_000_000);
        assert!(Claim::new(&computer.places, &Consent::to_install(&disk)).is_ok());

        // Pulled out and connected again, an identical one with another serial number, another size, gone.
        let identity = &disk.identity;
        let others = [
            Identity {
                sequence: identity.sequence + 1,
                ..identity.clone()
            },
            Identity {
                serial: Some("other".into()),
                ..identity.clone()
            },
            Identity {
                bytes: identity.bytes - 512,
                ..identity.clone()
            },
            Identity {
                model: "Samsung SSD 860".into(),
                ..identity.clone()
            },
            Identity {
                number: (8, 99),
                ..identity.clone()
            },
            Identity {
                name: "sdz".into(),
                ..identity.clone()
            },
        ];
        for other in others {
            let error = Claim::new(
                &computer.places,
                &Consent {
                    disk: other.clone(),
                    purpose: Purpose::Install,
                },
            )
            .unwrap_err();
            assert_eq!(error.kind, Kind::Gone, "{other:?}");
        }
        // The kernel says one size, and the disk that opens has another.
        File::options()
            .write(true)
            .open(computer.device("sda"))
            .unwrap()
            .set_len(1 << 20)
            .unwrap();
        assert_eq!(
            Claim::new(&computer.places, &Consent::to_install(&disk))
                .unwrap_err()
                .kind,
            Kind::Gone
        );
    }

    #[test]
    fn a_test_never_opens_a_real_device() {
        let computer = Computer::new();
        let disk = computer.disk("sda", "Samsung SSD 870", 64_000_000_000);
        let link = computer
            .path("dev/disk/by-diskseq")
            .join(disk.identity.sequence.to_string());
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("/dev/null", &link).unwrap();
        assert_eq!(
            Claim::new(&computer.places, &Consent::to_install(&disk))
                .unwrap_err()
                .kind,
            Kind::Gone
        );
        // And the real installer takes no file for a disk.
        let real = Places {
            devices: Devices::Real,
            ..computer.places.clone()
        };
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(computer.device("sda"), &link).unwrap();
        assert_eq!(
            Claim::new(&real, &Consent::to_install(&disk))
                .unwrap_err()
                .kind,
            Kind::Gone
        );
    }

    #[test]
    fn the_end_of_an_image_is_behind_everything_that_claims_a_place() {
        let file = |bytes: &[u8]| {
            let file = tempfile::tempfile().unwrap();
            file.write_all_at(bytes, 0).unwrap();
            file
        };
        let mut image = image(1 << 20);
        assert_eq!(image_end(&file(&image)).unwrap(), Some(1 << 20));
        // A partition behind it, such as one that somebody has added for files.
        image[510..512].copy_from_slice(&[0x55, 0xaa]);
        image[446..510].fill(0);
        image[446 + 16 + 4] = 0x83;
        image[446 + 16 + 8..446 + 16 + 12].copy_from_slice(&4096u32.to_le_bytes());
        image[446 + 16 + 12..446 + 16 + 16].copy_from_slice(&2048u32.to_le_bytes());
        assert_eq!(image_end(&file(&image)).unwrap(), Some(6144 * 512));
        // The second copy of a GPT.
        image[512..520].copy_from_slice(b"EFI PART");
        image[544..552].copy_from_slice(&9999u64.to_le_bytes());
        assert_eq!(image_end(&file(&image)).unwrap(), Some(10000 * 512));
        assert_eq!(image_end(&file(&[0; 65536])).unwrap(), None);
        assert!(image_end(&file(&[0; 100])).is_err());
    }
}
