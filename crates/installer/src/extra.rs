//! The files that the owner added to an image, just this once (docs/SHARING.md).
//!
//! They are opened before any disk is erased: the passphrase is tried, and every file is read and compared with its hash.
//! Nothing of it is written anywhere, except for the setup in the owner's profile repository, if it is among them. That one
//! goes into the installer's own folder in memory, because it decides which computers there are to choose from.
//!
//! The setup of the profile that everybody can read, in the front part of the same file, is unpacked here, too.

use crate::desktop::is_setup;
use crate::drive::hash;
use crate::error::{Error, Kind, Result, at};
use crate::folder::Folder;
use crate::job::{Job, Meter};
use crate::secret::Secret;
use doma_snapshot::bundle::{self, Item, MANIFEST, Manifest, OtherFiles, What};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Where a profile repository is in a home folder.
pub(crate) const PROFILE: &str = ".config/doma";
/// What Doma knows about a computer. It belongs to the old one.
pub(crate) const STATE: &str = ".local/state/doma";

const LONGEST_LIST: u64 = 512 << 20;
/// Nobody's setup is larger than this, with all its pictures. Without its files and its history, that is.
const LARGEST_SETUP: u64 = 1 << 30;
/// A longer history waits for the new disk. Until then, it only says when a computer was changed last.
const LARGEST_HISTORY: u64 = 256 << 20;
/// Where Doma has written down the name of the old computer.
const LOCAL: &str = ".local/state/doma/local.toml";
const LONGEST_LOCAL: u64 = 64 << 10;

/// How much of a profile to unpack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// What fits into memory and says what there is to install: [`is_setup`], and a short history.
    Setup,
    Everything,
}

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
    /// The name of the computer that they come from, if Doma's own notes about it are among them.
    pub(crate) computer: Option<String>,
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

/// How large the profile is that everybody can read, with all its files.
pub(crate) fn shared_bytes(path: &Path) -> Result<u64> {
    let file = File::open(path).map_err(at(path))?;
    let list = bundle::read_manifest(BufReader::new(&file))?.files;
    Ok(list
        .iter()
        .fold(0, |sum: u64, item| sum.saturating_add(item.size())))
}

/// Tries the passphrase and reads everything. `profile` is where a profile repository goes that was among the files, or as
/// much of it as `part` says.
pub(crate) fn open(
    path: &Path,
    passphrase: Option<&Secret>,
    profile: &Path,
    part: Part,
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
            OtherFiles::Open => check(packed, profile, part, &mut meter),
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
                check(plain, profile, part, &mut meter)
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
fn check(plain: impl Read, profile: &Path, part: Part, meter: &mut Meter) -> Result<Opened> {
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

    let choice = Choice::new(&manifest.files, part);
    let place = match choice.has_profile {
        true => {
            let _ = std::fs::remove_dir_all(profile);
            Some(Folder::own(profile)?)
        }
        false => None,
    };

    let mut opened = Opened {
        count: 0,
        bytes: 0,
        has_profile: choice.has_profile,
        computer: None,
    };
    for item in &manifest.files {
        let wrong = || damaged(format!("\"{}\" isn't what it should be", item.shown()));
        let mut entry = next()?
            .filter(|entry| *entry.path_bytes() == item.path)
            .ok_or_else(wrong)?;
        let inside = in_profile(item).filter(|inside| choice.wants(inside));
        if let (Some(place), Some(inside)) = (&place, inside) {
            if !keep(place, inside, item, &mut entry)? {
                return Err(wrong());
            }
            if !meter.add(item.size()) {
                return Err(Error::cancelled());
            }
        } else if let What::File { size, sha256 } = &item.what {
            let mut text = Vec::new();
            let is_local = item.path == LOCAL.as_bytes() && *size <= LONGEST_LOCAL;
            let read = match is_local {
                true => {
                    entry.read_to_end(&mut text).map_err(damaged)?;
                    hash(&text[..], |bytes| meter.add(bytes))
                }
                false => hash(&mut entry, |bytes| meter.add(bytes)),
            };
            let read = read.map_err(damaged)?.ok_or_else(Error::cancelled)?;
            if is_local {
                let table = String::from_utf8_lossy(&text).parse::<toml::Table>();
                let name = table
                    .ok()
                    .and_then(|table| Some(table.get("computer")?.as_str()?.into()));
                opened.computer = name;
            }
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

/// Where something is in the profile repository, if it is in there.
fn in_profile(item: &Item) -> Option<&Path> {
    let path = Path::new(OsStr::from_bytes(&item.path));
    let inside = path.strip_prefix(PROFILE).ok()?;
    (inside != Path::new("")).then_some(inside)
}

/// What to unpack of the profile among the owner's files.
struct Choice {
    has_profile: bool,
    part: Part,
    history: bool,
}

impl Choice {
    fn new(files: &[Item], part: Part) -> Choice {
        let size = |wanted: &dyn Fn(&Path) -> bool| {
            files
                .iter()
                .filter(|item| in_profile(item).is_some_and(wanted))
                .fold(0u64, |sum, item| sum.saturating_add(item.size()))
        };
        let has_profile = files
            .iter()
            .any(|item| in_profile(item) == Some(Path::new("doma.toml")));
        Choice {
            has_profile: has_profile
                && (part == Part::Everything || size(&is_setup) <= LARGEST_SETUP),
            part,
            history: size(&|inside| inside.starts_with(".git")) <= LARGEST_HISTORY,
        }
    }

    fn wants(&self, inside: &Path) -> bool {
        self.part == Part::Everything
            || is_setup(inside)
            || self.history && inside.starts_with(".git")
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, size: u64) -> Item {
        let sha256 = [0; 32];
        Item {
            path: path.into(),
            what: What::File { size, sha256 },
            mode: 0o644,
            modified: None,
        }
    }

    #[test]
    fn only_the_setup_and_a_short_history_go_into_memory() {
        let files = [
            item(".config/doma/.git/objects/pack/x", 20 << 30),
            item(".config/doma/assets/lake.jpg", 5 << 20),
            item(".config/doma/doma.toml", 900),
            item(".config/doma/home/film.mkv", 30 << 30),
            item(".config/doma/hosts/thinkpad/doma.toml", 90),
            item(".config/doma/hosts/thinkpad/home/film.mkv", 30 << 30),
            item("Documents/letter", 9),
        ];
        let chosen = |part, files: &[Item]| {
            let choice = Choice::new(files, part);
            assert!(choice.has_profile);
            let wanted = files
                .iter()
                .filter(|item| in_profile(item).is_some_and(|inside| choice.wants(inside)));
            wanted.map(Item::shown).collect::<Vec<_>>()
        };
        let setup = [
            ".config/doma/assets/lake.jpg",
            ".config/doma/doma.toml",
            ".config/doma/hosts/thinkpad/doma.toml",
        ];
        assert_eq!(chosen(Part::Setup, &files), setup);
        assert_eq!(chosen(Part::Everything, &files).len(), 6);
        let mut files = files;
        files[0] = item(".config/doma/.git/objects/pack/x", 20 << 20);
        assert_eq!(chosen(Part::Setup, &files).len(), 4);
        assert!(!Choice::new(&files[3..], Part::Setup).has_profile);
    }
}
