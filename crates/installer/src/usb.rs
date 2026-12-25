//! **Write to USB**: the drives to choose from, and how one is written.

use crate::danger::{self, Claim, Consent};
use crate::disks::{self, Disk, Refusal};
use crate::error::Result;
use crate::job::Job;
use crate::places::Places;
use std::path::Path;

/// Drives that can be pulled out and written to, for the owner to choose from. Never the one that the system runs from.
///
/// One that is in use is on the list. [`write`] says so if it still is by then.
pub fn drives(places: &Places) -> Result<Vec<Disk>> {
    let usable = |disk: &Disk| {
        matches!(
            disk.refused,
            None | Some(Refusal::TooSmall | Refusal::InUse)
        )
    };
    Ok(disks::list(places)?
        .into_iter()
        .filter(|disk| disk.removable && usable(disk))
        .collect())
}

/// Erases the drive and writes the image to it, then reads all of it back.
///
/// Call this after a question of its own, which named the model and the size: **everything on the drive is lost.** The
/// drive has to be exactly the one that was shown. If it was pulled out in between, even to be connected again, nothing is
/// written.
pub fn write(
    places: &Places,
    drive: &Disk,
    image: &Path,
    checksum: Option<[u8; 32]>,
    job: &Job,
) -> Result<()> {
    let claim = Claim::new(places, &Consent::to_write_image(drive))?;
    danger::write_image(claim, image, checksum, job)
}
