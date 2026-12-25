//! The files that the owner added to an image, just this once (docs/SHARING.md).
//!
//! They are opened before any disk is erased: the passphrase is tried, and every file is read and compared with its hash.
//! Nothing of it is written anywhere, except for the owner's profile repository, if it is among them. That one goes into
//! the installer's own folder in memory, because it decides which computers there are to choose from.

use crate::drive::hash;
use crate::error::{Error, Kind, Result, at};
use crate::folder::Folder;
use crate::job::{Job, Meter};
use crate::secret::Secret;
use doma_snapshot::bundle::{self, Item, MANIFEST, Manifest, OtherFiles, What};
use std::fs::File;
use std::io::{BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Where a profile repository is in a home folder.
pub(crate) const PROFILE: &str = ".config/doma";
/// What Doma knows about a computer. It belongs to the old one.
pub(crate) const STATE: &str = ".local/state/doma";

const LONGEST_LIST: u64 = 512 << 20;
/// A profile repository that is larger than this is looked at only after the installation.
const LARGEST_PROFILE: u64 = 1 << 30;

/// Files that came along and haven't been opened yet. Not even their names can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locked {
    /// They need a passphrase.
    pub encrypted: bool,
    /// What they take on the drive, which is what they will take on the disk.
    pub bytes: u64,
}

/// What was in them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub count: u64,
    pub bytes: u64,
    /// The owner's profile repository was among them.
    pub(crate) has_profile: bool,
}

/// Whether a bundle has other files in it.
pub(crate) fn look(path: &Path) -> Result<Option<Locked>> {
    let file = File::open(path).map_err(at(path))?;
    let manifest = bundle::read_manifest(BufReader::new(&file))?;
    let Some(kind) = manifest.other_files else {
        return Ok(None);
    };
    let file = File::open(path).map_err(at(path))?;
    with_other_files(&file, kind, |packed| {
        Ok(Some(Locked {
            encrypted: kind == OtherFiles::Encrypted,
            bytes: packed.size(),
        }))
    })
}

/// Tries the passphrase and reads everything. `profile` is where a profile repository goes that was among the files.
pub(crate) fn open(
    path: &Path,
    passphrase: Option<&Secret>,
    profile: &Path,
    job: &Job,
) -> Result<Opened> {
    let file = File::open(path).map_err(at(path))?;
    let kind = bundle::read_manifest(BufReader::new(&file))?
        .other_files
        .ok_or(bundle::Error::NoOtherFiles)?;
    let file = File::open(path).map_err(at(path))?;
    with_other_files(&file, kind, |packed| {
        let mut meter = Meter::new(job, packed.size());
        meter.text("Opening your files");
        match kind {
            OtherFiles::Open => check(packed, profile, &mut meter),
            OtherFiles::Encrypted => {
                let passphrase = passphrase
                    .filter(|p| !p.is_empty())
                    .ok_or(bundle::Error::PassphraseNeeded)?;
                let decryptor = age::Decryptor::new(packed).map_err(while_opening)?;
                let mut identity = age::scrypt::Identity::new(passphrase.for_age());
                // As in doma_snapshot: a gigabyte of memory, whatever the file asks for.
                identity.set_max_work_factor(20);
                let plain = decryptor
                    .decrypt(std::iter::once(&identity as _))
                    .map_err(while_opening)?;
                check(plain, profile, &mut meter)
            }
        }
    })
}

/// Unpacks them. `into` must not exist. Their paths there are the ones that they had in the home folder.
pub(crate) fn unpack(
    path: &Path,
    passphrase: Option<&Secret>,
    into: &Path,
    all: u64,
    job: &Job,
) -> Result<()> {
    let file = File::open(path).map_err(at(path))?;
    let mut meter = Meter::new(job, all);
    meter.text("Copying your files");
    let passphrase = passphrase.map(Secret::for_age);
    bundle::unpack_other_files(
        BufReader::new(file),
        passphrase.as_ref(),
        into,
        &mut |bytes| meter.add(bytes),
    )?;
    Ok(())
}

fn while_opening(error: age::DecryptError) -> Error {
    use age::DecryptError as E;
    match error {
        E::DecryptionFailed | E::KeyDecryptionFailed | E::NoMatchingKeys => {
            bundle::Error::WrongPassphrase.into()
        }
        E::ExcessiveWork { .. } => {
            Error::other("Opening these files would take more memory than any of them needs.")
        }
        error => damaged(error.to_string()),
    }
}

fn damaged(why: impl std::fmt::Display) -> Error {
    Error::new(
        Kind::Other,
        format!("The files that came along are damaged: {why}."),
        "Write the image to the drive again, or go on without them.",
    )
}

type Entry<'a, 'b> = tar::Entry<'a, &'b File>;

/// They are the last entry of the archive.
fn with_other_files<T>(
    file: &File,
    kind: OtherFiles,
    then: impl FnOnce(Entry) -> Result<T>,
) -> Result<T> {
    let name: &[u8] = match kind {
        OtherFiles::Encrypted => b"other-files.age",
        OtherFiles::Open => b"other-files.tar",
    };
    let mut archive = tar::Archive::new(file);
    for entry in archive.entries_with_seek().map_err(damaged)? {
        let entry = entry.map_err(damaged)?;
        if &*entry.path_bytes() == name {
            return then(entry);
        }
    }
    Err(damaged("the end is missing"))
}

/// Reads the inner archive to its end, which also proves that nobody cut it short.
fn check(plain: impl Read, profile: &Path, meter: &mut Meter) -> Result<Opened> {
    let mut archive = tar::Archive::new(plain);
    let mut entries = archive.entries().map_err(damaged)?;
    let mut next = || entries.next().transpose().map_err(damaged);

    let first = next()?.filter(|entry| {
        &*entry.path_bytes() == MANIFEST.as_bytes() && entry.size() <= LONGEST_LIST
    });
    let mut list = Vec::new();
    first
        .ok_or_else(|| damaged("the list is missing"))?
        .read_to_end(&mut list)
        .map_err(damaged)?;
    let manifest: Manifest = serde_json::from_slice(&list).map_err(damaged)?;
    if manifest.format > bundle::FORMAT {
        return Err(bundle::Error::Newer.into());
    }

    let is_profile = |item: &Item| {
        item.path
            .strip_prefix(PROFILE.as_bytes())
            .is_some_and(|rest| rest.first() == Some(&b'/'))
    };
    let size = manifest
        .files
        .iter()
        .filter(|item| is_profile(item))
        .fold(0u64, |sum, item| sum.saturating_add(item.size()));
    let entry_file = [PROFILE, "/doma.toml"].concat();
    let has_profile = size <= LARGEST_PROFILE
        && manifest
            .files
            .iter()
            .any(|item| item.path == entry_file.as_bytes());
    let place = match has_profile {
        true => {
            let _ = std::fs::remove_dir_all(profile);
            Some(Folder::own(profile)?)
        }
        false => None,
    };

    let mut opened = Opened {
        count: 0,
        bytes: 0,
        has_profile,
    };
    for item in &manifest.files {
        let wrong = || damaged(format!("\"{}\" isn't what it should be", item.shown()));
        let mut entry = next()?
            .filter(|entry| *entry.path_bytes() == item.path)
            .ok_or_else(wrong)?;
        if let Some(place) = place.as_ref().filter(|_| is_profile(item)) {
            keep(place, item, &mut entry)?;
            if !meter.add(item.size()) {
                return Err(Error::cancelled());
            }
        } else if let What::File { size, sha256 } = &item.what {
            let read = hash(&mut entry, |bytes| meter.add(bytes))
                .map_err(damaged)?
                .ok_or_else(Error::cancelled)?;
            if read != (*size, hex::encode(sha256)) {
                return Err(wrong());
            }
        }
        if item.what != What::Folder {
            opened.count += 1;
            opened.bytes = opened.bytes.saturating_add(item.size());
        }
    }
    if next()?.is_some() {
        return Err(damaged("there is more in it than its list says"));
    }
    std::io::copy(&mut archive.into_inner(), &mut std::io::sink()).map_err(damaged)?;
    Ok(opened)
}

/// Writes one file of the profile repository, and checks it on the way.
fn keep(place: &Folder, item: &Item, entry: &mut impl Read) -> Result<()> {
    let wrong = || damaged(format!("\"{}\" isn't what it should be", item.shown()));
    let inside = Path::new(std::ffi::OsStr::from_bytes(&item.path))
        .strip_prefix(PROFILE)
        .map_err(|_| wrong())?;
    if item.what == What::Folder {
        return place.below(inside, 0o755)?.map(drop).ok_or_else(wrong);
    }
    let name = inside.file_name().ok_or_else(wrong)?;
    let folder = place
        .below(inside.parent().unwrap_or(Path::new("")), 0o755)?
        .ok_or_else(wrong)?;
    let done = match &item.what {
        What::Link { target } => folder.link(name, std::ffi::OsStr::from_bytes(target))?,
        What::File { size, sha256 } => {
            let done = folder.file(name, entry, item.mode, item.modified)?;
            let path = folder.path().join(name);
            let written =
                hash(File::open(&path).map_err(at(&path))?, |_| true).map_err(at(&path))?;
            done && written == Some((*size, hex::encode(sha256)))
        }
        What::Folder => true,
    };
    if done { Ok(()) } else { Err(wrong()) }
}
