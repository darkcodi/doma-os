//! Drives through UDisks.

use super::{Access, BuiltIn, Drive, Drives, DrivesState, Sort, Volume, words};
use crate::Result;
use crate::client::{Client, Fault, PATIENCE, shows};
use crate::follow::{Following, Listener, Plan, Source};
use crate::mirror::{Mirror, Object};
use crate::text::shown;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::watch;
use zbus::{Connection, OwnedObjectPath, Variant};

const SERVICE: &str = "org.freedesktop.UDisks2";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";

/// UDisks, on the system bus.
#[derive(Debug)]
pub struct UDisks {
    client: Client,
    state: watch::Receiver<DrivesState>,
    following: Following,
}

impl UDisks {
    /// Returns once the state is known, or after a few seconds if UDisks is slow. The state then follows later.
    pub async fn start(system_bus: &Connection) -> UDisks {
        UDisks::with_patience(system_bus, PATIENCE).await
    }

    /// As [`start`](UDisks::start), with another deadline for the first answer.
    pub async fn with_patience(system_bus: &Connection, patience: Duration) -> UDisks {
        let (tell, state) = watch::channel(DrivesState::default());
        let plan = Plan {
            service: SERVICE,
            source: Source::Tree("/org/freedesktop/UDisks2"),
            interfaces: &[DRIVE, BLOCK, PARTITION, FILESYSTEM, ENCRYPTED],
            details: None,
        };
        let following = Following::start(system_bus, plan, News(tell));
        following.known(patience).await;
        UDisks {
            client: Client {
                connection: system_bus.clone(),
                service: SERVICE,
                name: "UDisks",
                what: "The list of drives",
                patience,
            },
            state,
            following,
        }
    }
}

struct News(watch::Sender<DrivesState>);

impl Listener for News {
    fn update(&mut self, mirror: Option<&Mirror>) {
        let now = mirror.map(read).unwrap_or_default();
        self.0.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
    }
}

/// Paths come as bytes with a zero at the end.
fn file(mut bytes: Vec<u8>) -> PathBuf {
    if let Some(end) = bytes.iter().position(|byte| *byte == 0) {
        bytes.truncate(end);
    }
    PathBuf::from(OsString::from_vec(bytes))
}

fn device(block: Object<'_>) -> PathBuf {
    file(block.bytes(BLOCK, "Device").unwrap_or_default())
}

/// The parts of a drive that count. UDisks knows itself which ones belong to the computer.
fn blocks<'a>(mirror: &'a Mirror, drive: &'a str) -> impl Iterator<Item = Object<'a>> {
    mirror.with(BLOCK).filter(move |block| {
        block.link(BLOCK, "Drive") == Some(drive)
            && !block.flag(BLOCK, "HintSystem")
            && !block.flag(BLOCK, "HintIgnore")
    })
}

/// What Windows makes beside the partition that it is on: one that it reserves, and one to repair itself.
const OF_WINDOWS: [&str; 3] = [
    "e3c9e316-0b5c-4db8-817d-f92df00215ae",
    "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
    "0x27",
];
/// Partitions with nothing in them for people: those to start from, and for memory.
const FOR_THE_COMPUTER: [&str; 6] = [
    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "bc13c2ff-59e6-4262-a352-b275fd6f7172",
    "21686148-6449-6e6f-744e-656564454649",
    "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
    "0xef",
    "0x82",
];

/// The parts of the disks that belong to the computer.
fn blocks_inside<'a>(mirror: &'a Mirror, drive: &'a str) -> impl Iterator<Item = Object<'a>> {
    mirror.with(BLOCK).filter(move |block| {
        block.link(BLOCK, "Drive") == Some(drive) && block.flag(BLOCK, "HintSystem")
    })
}

/// Whether a partition is of one of these types.
fn is_one_of(block: Object<'_>, types: &[&str]) -> bool {
    let own = block.text(PARTITION, "Type").unwrap_or_default();
    types.iter().any(|one| one.eq_ignore_ascii_case(own))
}

/// Doma's own file system, which has many folders in it, and what it starts from.
fn is_of_doma(mirror: &Mirror, block: Object<'_>) -> bool {
    let Some(content) = content(mirror, block) else {
        return false;
    };
    let folders = content.byte_list(FILESYSTEM, "MountPoints").into_iter();
    folders.map(file).any(|folder| {
        let own = ["/", "/nix", "/persistent", "/boot"];
        own.iter().any(|own| folder == std::path::Path::new(own))
    })
}

fn built_in(mirror: &Mirror) -> Vec<BuiltIn> {
    let disks = mirror.with(DRIVE).filter_map(|drive| {
        let whole = blocks_inside(mirror, drive.path).find(|block| !block.has(PARTITION))?;
        let mut parts: Vec<(Volume, bool)> = blocks_inside(mirror, drive.path)
            .filter(|block| !block.flag(BLOCK, "HintIgnore"))
            .filter(|block| !is_one_of(*block, &OF_WINDOWS))
            .filter(|block| !is_one_of(*block, &FOR_THE_COMPUTER))
            .filter(|block| !is_of_doma(mirror, *block))
            .filter_map(|block| {
                let format = block.text(BLOCK, "IdType").unwrap_or_default();
                Some((
                    volume(mirror, block)?,
                    ["ntfs", "BitLocker"].contains(&format),
                ))
            })
            .collect();
        parts.sort_by_cached_key(|(volume, _)| (volume.id.len(), volume.id.clone()));
        let has_windows = blocks_inside(mirror, drive.path).any(|b| is_one_of(b, &OF_WINDOWS));
        // It puts itself right after what it reserves, and everything else comes later.
        let windows = parts.iter().find(|(_, fits)| has_windows && *fits);
        let windows = windows.map(|(volume, _)| volume.id.clone());
        let [maker, model] =
            ["Vendor", "Model"].map(|name| drive.text(DRIVE, name).unwrap_or_default().trim());
        let volumes: Vec<Volume> = parts.into_iter().map(|(volume, _)| volume).collect();
        (!volumes.is_empty()).then(|| BuiltIn {
            id: id(drive.path).to_owned(),
            name: shown(name(maker, model).as_bytes()),
            device: device(whole),
            volumes,
            windows,
        })
    });
    let mut disks: Vec<BuiltIn> = disks.collect();
    disks.sort_by(|a, b| a.device.cmp(&b.device));
    disks
}

fn read(mirror: &Mirror) -> DrivesState {
    let mut drives: Vec<Drive> = mirror
        .with(DRIVE)
        .filter(|drive| drive.flag(DRIVE, "MediaAvailable"))
        .filter_map(|drive| {
            let mut volumes: Vec<Volume> = blocks(mirror, drive.path)
                .filter_map(|block| volume(mirror, block))
                .collect();
            volumes.sort_by_cached_key(|volume| (volume.id.len(), volume.id.clone()));
            // The whole drive is the one that isn't a part of anything.
            let whole = blocks(mirror, drive.path).find(|block| !block.has(PARTITION))?;
            let [maker, model] =
                ["Vendor", "Model"].map(|name| drive.text(DRIVE, name).unwrap_or_default().trim());
            Some(Drive {
                id: id(drive.path).to_owned(),
                name: shown(name(maker, model).as_bytes()),
                size: whole.number(BLOCK, "Size").unwrap_or(0),
                device: device(whole),
                sort: match drive.text(DRIVE, "Media") {
                    _ if drive.flag(DRIVE, "Optical") => Sort::Disc,
                    Some(media) if media.starts_with("flash") => Sort::Card,
                    _ => Sort::Usb,
                },
                volumes,
            })
        })
        .collect();
    drives.sort_by(|a, b| a.device.cmp(&b.device));
    DrivesState {
        available: true,
        drives,
        built_in: built_in(mirror),
    }
}

/// Maker and model. Many models have their maker in them already.
fn name(maker: &str, model: &str) -> String {
    let twice = model
        .get(..maker.len())
        .is_some_and(|begin| begin.eq_ignore_ascii_case(maker));
    match twice {
        true => model.to_owned(),
        false => format!("{maker} {model}").trim().to_owned(),
    }
}

/// The block that holds the files: the volume itself, or what is behind its encryption.
fn content<'a>(mirror: &'a Mirror, block: Object<'a>) -> Option<Object<'a>> {
    match block.has(ENCRYPTED) {
        true => Some(mirror.object(block.link(ENCRYPTED, "CleartextDevice")?)),
        false => Some(block),
    }
}

fn volume(mirror: &Mirror, block: Object<'_>) -> Option<Volume> {
    if !block.has(FILESYSTEM) && !block.has(ENCRYPTED) {
        return None;
    }
    let id = device(block).file_name()?.to_string_lossy().into_owned();
    let content = content(mirror, block);
    let text = |name| content.and_then(|content| content.text(BLOCK, name));
    Some(Volume {
        id,
        label: shown(text("IdLabel").unwrap_or_default().as_bytes()),
        size: block.number(BLOCK, "Size").unwrap_or(0),
        format: text("IdType").unwrap_or_default().to_owned(),
        read_only: block.flag(BLOCK, "ReadOnly"),
        access: match content {
            None => Access::Locked,
            Some(content) => {
                let folders = content.byte_list(FILESYSTEM, "MountPoints");
                match folders.into_iter().next() {
                    Some(folder) => Access::Open(file(folder)),
                    None => Access::Closed,
                }
            }
        },
    })
}

/// Where things are on the bus.
struct Place {
    /// The volume itself.
    block: String,
    /// What holds its files. `None` while it is locked.
    content: Option<String>,
    encrypted: bool,
    mounted: bool,
    /// For sentences.
    name: String,
}

fn place(mirror: &Mirror, block: Object<'_>) -> Option<Place> {
    let volume = volume(mirror, block)?;
    Some(Place {
        block: block.path.to_owned(),
        content: content(mirror, block).map(|content| content.path.to_owned()),
        encrypted: block.has(ENCRYPTED),
        mounted: matches!(volume.access, Access::Open(_)),
        name: words::name(&volume.label).to_owned(),
    })
}

/// The ID of a drive, from its path.
fn id(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// How to let go of a drive.
struct Release {
    drive: String,
    places: Vec<Place>,
    /// Cut its power, so that its light goes out. Otherwise the disc or card comes out, or nothing more is needed.
    power_off: bool,
    eject: bool,
}

type Options = HashMap<&'static str, Variant<'static>>;

/// Never opens a window that asks for a password.
fn options() -> Options {
    HashMap::from([("auth.no_user_interaction", true.into())])
}

impl UDisks {
    fn find(&self, id: &str) -> Result<Place> {
        {
            let state = self.state.borrow();
            if !state.available {
                return Err(words::missing());
            }
            // Never what belongs to Doma itself, whoever asks for it.
            if state.volume(id).is_none() {
                return Err(words::gone());
            }
        }
        let mirror = self.following.mirror();
        let place = mirror
            .with(BLOCK)
            .find(|block| device(*block).file_name() == Some(id.as_ref()))
            .and_then(|block| place(&mirror, block));
        place.ok_or_else(words::gone)
    }

    fn release(&self, id: &str) -> Result<Release> {
        let state = self.state.borrow();
        if !state.available {
            return Err(words::missing());
        }
        let drive = state
            .drives
            .iter()
            .find(|drive| drive.id == id || drive.volumes.iter().any(|volume| volume.id == id));
        let wanted = &drive.ok_or_else(words::gone)?.id;
        let mirror = self.following.mirror();
        let drive = mirror
            .with(DRIVE)
            .find(|drive| self::id(drive.path) == wanted.as_str())
            .ok_or_else(words::gone)?;
        let places = blocks(&mirror, drive.path);
        let places = places.filter_map(|block| place(&mirror, block)).collect();
        // Cutting the power of a card reader would take its other cards along.
        let sibling = drive.text(DRIVE, "SiblingId");
        let alone = sibling.is_none()
            || mirror
                .with(DRIVE)
                .filter(|other| other.text(DRIVE, "SiblingId") == sibling)
                .count()
                == 1;
        let disc = drive.flag(DRIVE, "Optical");
        Ok(Release {
            drive: drive.path.to_owned(),
            places,
            power_off: drive.flag(DRIVE, "CanPowerOff") && alone && !disc,
            eject: drive.flag(DRIVE, "Ejectable"),
        })
    }

    async fn shows(&self, what: impl Fn(&DrivesState) -> bool) {
        shows(&self.state, self.client.patience, |state| {
            what(state) || !state.available
        })
        .await;
    }

    async fn let_go(&self, place: &Place) -> Result<()> {
        let doing = format!("eject {}", place.name);
        let failed = |fault: Fault| match fault.kind() {
            "DeviceBusy" => words::in_use(&place.name),
            _ => self.client.explain(fault, &doing),
        };
        if let (Some(content), true) = (&place.content, place.mounted) {
            // This writes everything that is still in memory, which can take minutes.
            match self
                .client
                .wait::<_, ()>(content, FILESYSTEM, "Unmount", &(options(),))
                .await
            {
                Err(fault) if fault.kind() != "NotMounted" => return Err(failed(fault)),
                _ => {}
            }
        }
        if place.encrypted && place.content.is_some() {
            match self
                .client
                .wait::<_, ()>(&place.block, ENCRYPTED, "Lock", &(options(),))
                .await
            {
                Err(fault) if fault.kind() != "Failed" => return Err(failed(fault)),
                // It is locked already, or the system does it once nobody uses it.
                _ => {}
            }
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Drives for UDisks {
    fn state(&self) -> watch::Receiver<DrivesState> {
        self.state.clone()
    }

    async fn mount(&self, id: &str) -> Result<PathBuf> {
        let folder = |state: &DrivesState| match &state.volume(id)?.access {
            Access::Open(folder) => Some(folder.clone()),
            _ => None,
        };
        let place = self.find(id)?;
        if let Some(folder) = folder(&self.state.borrow()) {
            return Ok(folder);
        }
        let Some(content) = &place.content else {
            return Err(words::locked(&place.name));
        };
        let answer: std::result::Result<String, Fault> = self
            .client
            .wait(content, FILESYSTEM, "Mount", &(options(),))
            .await;
        match answer {
            Ok(path) => {
                self.shows(|state| folder(state).is_some()).await;
                Ok(PathBuf::from(path))
            }
            // Somebody else was faster.
            Err(fault) if fault.kind() == "AlreadyMounted" => {
                self.shows(|state| folder(state).is_some()).await;
                folder(&self.state.borrow()).ok_or_else(words::gone)
            }
            Err(fault) => Err(self.client.explain(fault, &format!("open {}", place.name))),
        }
    }

    async fn unlock(&self, id: &str, password: &str) -> Result<()> {
        let place = self.find(id)?;
        if !place.encrypted || place.content.is_some() {
            return Ok(());
        }
        let answer: std::result::Result<OwnedObjectPath, Fault> = self
            .client
            .wait(&place.block, ENCRYPTED, "Unlock", &(password, options()))
            .await;
        answer.map_err(|fault| {
            // UDisks has no error of its own for this, only the text of the library below it.
            let wrong = ["Operation not permitted", "ncorrect passphrase"];
            match wrong.iter().any(|text| fault.text.contains(text)) {
                true => words::wrong_password(&place.name),
                false => self
                    .client
                    .explain(fault, &format!("unlock {}", place.name)),
            }
        })?;
        self.shows(|state| {
            state
                .volume(id)
                .is_none_or(|volume| volume.access != Access::Locked)
        })
        .await;
        Ok(())
    }

    async fn eject(&self, id: &str) -> Result<()> {
        let release = self.release(id)?;
        for place in &release.places {
            self.let_go(place).await?;
        }
        let method = match (release.power_off, release.eject) {
            (true, _) => "PowerOff",
            (false, true) => "Eject",
            (false, false) => {
                self.shows(|state| {
                    let mut drives = state.drives.iter();
                    let drive = drives.find(|drive| drive.id == self::id(&release.drive));
                    drive.is_none_or(|drive| {
                        let mut volumes = drive.volumes.iter();
                        volumes.all(|volume| !matches!(volume.access, Access::Open(_)))
                    })
                })
                .await;
                return Ok(());
            }
        };
        match self
            .client
            .wait::<_, ()>(&release.drive, DRIVE, method, &(options(),))
            .await
        {
            Ok(()) => {
                self.shows(|state| {
                    let mut drives = state.drives.iter();
                    drives.all(|drive| drive.id != self::id(&release.drive))
                })
                .await;
            }
            Err(fault) if fault.kind() == "DeviceBusy" => return Err(words::in_use("the drive")),
            // Everything is written, and nothing uses it. Its light just stays on.
            Err(fault) => tracing::info!("{} stays on: {}", release.drive, fault.text),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_has_its_maker_in_its_name_once() {
        assert_eq!(name("SanDisk", "Ultra"), "SanDisk Ultra");
        assert_eq!(name("Samsung", "SAMSUNG SSD 860"), "SAMSUNG SSD 860");
        assert_eq!(name("", "Storage"), "Storage");
        assert_eq!(name("WD", ""), "WD");
        assert_eq!(name("Ä", "ö"), "Ä ö");
    }
}
