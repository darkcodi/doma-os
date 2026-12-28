//! Drives that can be taken out: USB sticks, memory cards and discs.
//!
//! [`UDisks`] is the real thing, [`FakeDrives`] the one for tests and virtual screens.

mod fake;
mod udisks;

pub use fake::FakeDrives;
pub use udisks::UDisks;

use crate::Result;
use std::path::{Path, PathBuf};
use tokio::sync::watch;

/// Whether Doma runs from a drive or from memory, and has a desktop with it that can be installed (`nix/iso/live.nix`).
pub fn brings_doma() -> bool {
    Path::new("/iso/doma/desktop.doma").exists()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DrivesState {
    /// False while UDisks isn't running. The list is empty then.
    pub available: bool,
    /// In the order of their devices. An empty card reader isn't in it, and neither is a drive that belongs to the computer.
    pub drives: Vec<Drive>,
    /// The disks that stay in the computer and have something on them besides Doma, such as a second disk or Windows. In the
    /// order of their devices. They can be opened like the drives, and never ejected.
    pub built_in: Vec<BuiltIn>,
}

impl DrivesState {
    /// A volume of any of them.
    pub fn volume(&self, id: &str) -> Option<&Volume> {
        let drives = self.drives.iter().flat_map(|drive| &drive.volumes);
        let built_in = self.built_in.iter().flat_map(|disk| &disk.volumes);
        drives.chain(built_in).find(|volume| volume.id == id)
    }
}

/// A disk that stays in the computer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuiltIn {
    /// Stays the same for as long as the computer runs.
    pub id: String,
    /// Maker and model. Can be empty.
    pub name: String,
    /// The device of the whole disk, such as `/dev/nvme0n1`.
    pub device: PathBuf,
    /// Its parts with files on them, in their order. Nothing of Doma is in it, and nothing that a computer only needs to start
    /// or to repair itself.
    pub volumes: Vec<Volume>,
    /// The volume that Windows is on, as far as the parts around it tell.
    pub windows: Option<String>,
}

/// The whole thing that can be taken out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// Stays the same for as long as the drive is there.
    pub id: String,
    /// Maker and model, such as `SanDisk Ultra`. Can be empty.
    pub name: String,
    pub size: u64,
    /// The device of the whole drive, such as `/dev/sdb`.
    pub device: PathBuf,
    pub sort: Sort,
    /// Its parts that can hold files, in their order on the drive. Empty for a drive that isn't formatted.
    pub volumes: Vec<Volume>,
}

/// What a drive is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Usb,
    Card,
    Disc,
}

/// A part of a drive with files on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// The system's name for it, such as `sdb1`. Stays the same while the drive is there.
    pub id: String,
    /// What its owner called it. Empty if it has no name, or while it is locked.
    pub label: String,
    pub size: u64,
    /// How the files are stored, such as `vfat` or `ext4`. Empty if that isn't known.
    pub format: String,
    pub read_only: bool,
    pub access: Access,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// Its files can't be seen before [`Drives::mount`].
    Closed,
    /// Its files are in this folder.
    Open(PathBuf),
    /// It is encrypted. [`Drives::unlock`] comes first.
    Locked,
}

/// What Doma does with drives.
///
/// The state follows by itself, whoever changes something. A request ends when its work is done, and the state shows it then.
/// How long that takes depends on what is on the drive, so there is no deadline.
#[async_trait::async_trait]
pub trait Drives: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<DrivesState>;

    /// Makes the files of a volume available and returns their folder.
    async fn mount(&self, volume: &str) -> Result<PathBuf>;

    /// Opens the encryption of a volume. After that, it can be mounted.
    async fn unlock(&self, volume: &str, password: &str) -> Result<()>;

    /// Writes everything to the drive and lets go of it, by the ID of the drive or of one of its volumes. Once this has
    /// returned, the drive can be taken out. [`Error::Busy`](crate::Error::Busy) means that a program still uses files on it.
    async fn eject(&self, id: &str) -> Result<()>;
}

mod words {
    //! Sentences that the fake says, too.

    use crate::Error;

    pub fn missing() -> Error {
        Error::Unavailable(
            "The list of drives isn't available, because UDisks isn't running.".into(),
        )
    }

    pub fn gone() -> Error {
        Error::NotFound("This drive isn't there any more.".into())
    }

    pub fn locked(name: &str) -> Error {
        Error::WrongPassword(format!("{name} is encrypted and needs its password."))
    }

    pub fn wrong_password(name: &str) -> Error {
        Error::WrongPassword(format!("The password for {name} is wrong."))
    }

    pub fn in_use(name: &str) -> Error {
        Error::Busy(format!(
            "A program still uses files on {name}. Close it and eject again."
        ))
    }

    /// What to call a volume in a sentence.
    pub fn name(label: &str) -> &str {
        match label.trim() {
            "" => "the drive",
            label => label,
        }
    }
}
