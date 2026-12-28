//! Unpacks the profile that the drive brings along.

use crate::desktop::is_setup;
use crate::drive::hash;
use crate::error::{Error, Result, at};
use crate::folder::Folder;
use crate::job::Job;
use doma_snapshot::bundle::{self, Item, What};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Where a profile repository is in a home folder.
pub(crate) const PROFILE: &str = ".config/doma";
/// What Doma knows about a computer. It belongs to the old one.
pub(crate) const STATE: &str = ".local/state/doma";

/// How much of a profile to unpack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// What fits into memory and says what there is to install: [`is_setup`].
    Setup,
    Everything,
}

/// Unpacks the profile that everybody can read. `into` must not exist.
///
/// Its files for the home folder can be as large as the drive. They are only skipped here: the drive is compared with its
/// list in step 2, and they are unpacked onto the new disk.
pub(crate) fn unpack_shared(path: &Path, part: Part, into: &Path, job: &Job) -> Result<()> {
    let damaged = |why: String| {
        Error::other(format!("The desktop on this drive is damaged: {why}."))
            .with_fix("Write the image to the drive again, or use another drive.")
    };
    let file = File::open(path).map_err(at(path))?;
    let list = bundle::read_manifest(BufReader::new(&file))?.files;
    let file = File::open(path).map_err(at(path))?;
    let mut archive = tar::Archive::new(&file);
    let mut entries = archive
        .entries_with_seek()
        .map_err(|error| damaged(error.to_string()))?;
    let place = Folder::own(into)?;
    // The first one is the list.
    entries.next();
    for item in &list {
        job.check()?;
        let wrong = || damaged(format!("\"{}\" isn't what it should be", item.shown()));
        let mut entry = entries
            .next()
            .ok_or_else(wrong)?
            .map_err(|error| damaged(error.to_string()))?;
        if *entry.path_bytes() != item.path {
            return Err(wrong());
        }
        let inside = Path::new(OsStr::from_bytes(&item.path));
        if (part == Part::Everything || is_setup(inside))
            && !keep(&place, inside, item, &mut entry)?
        {
            return Err(wrong());
        }
    }
    Ok(())
}

/// How large the profile is that everybody can read, with all its files.
pub(crate) fn shared_bytes(path: &Path) -> Result<u64> {
    let file = File::open(path).map_err(at(path))?;
    let list = bundle::read_manifest(BufReader::new(&file))?.files;
    Ok(list
        .iter()
        .fold(0, |sum: u64, item| sum.saturating_add(item.size())))
}

/// Writes one item to `inside` in this folder, and checks it on the way. `false` if it isn't what the list says.
fn keep(place: &Folder, inside: &Path, item: &Item, entry: &mut impl Read) -> Result<bool> {
    if item.what == What::Folder {
        return Ok(place.below(inside, 0o755)?.is_some());
    }
    let (Some(name), Some(folder)) = (
        inside.file_name(),
        place.below(inside.parent().unwrap_or(Path::new("")), 0o755)?,
    ) else {
        return Ok(false);
    };
    Ok(match &item.what {
        What::Link { target } => folder.link(name, OsStr::from_bytes(target))?,
        What::File { size, sha256 } => {
            let done = folder.file(name, entry, item.mode, item.modified)?;
            let path = folder.path().join(name);
            let written =
                hash(File::open(&path).map_err(at(&path))?, |_| true).map_err(at(&path))?;
            done && written == Some((*size, hex::encode(sha256)))
        }
        What::Folder => true,
    })
}
