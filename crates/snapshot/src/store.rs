//! Where snapshots are kept: one read-only folder per ID.
//!
//! ```text
//! snapshots/
//!   sha256-…/             a snapshot. Appears complete or not at all, and never changes
//!     setup.json          the setup of one computer
//!     assets/harbor.jpg   what the setup names, at the path it names
//!     flake.lock          the locked inputs, if the profile has them
//!     doma-source/        the Doma source, unless the build is a release
//!     snapshot.json       the list of all that with sizes and hashes, and the ID
//!   .along/sha256-…/      what belongs to it and isn't covered by the ID
//!     latest              which of the following was resolved last. Its time says when the snapshot was last used
//!     <hash>/             one place it came from, at one revision. Like a snapshot, it never changes
//!       origin.json       where that is
//!       source/           the source as it was downloaded, or the files that were collected from a folder
//!   .builds/<commit>      which snapshot holds the Doma source of that commit
//! ```
//!
//! The ID is a hash of `snapshot.json` without the ID itself. Whoever knows an ID can therefore check every file, and
//! needs to trust neither the folder nor the program that wrote it.
//!
//! The same settings can come from several places, each with other files along, and at each place those files can change
//! while the settings stay. All of them lead to one ID. `<ID>+<hash>` names one of them exactly.

use crate::beneath::{Links, Root, Trouble, inside};
use crate::limits::{Budget, sha256};
use crate::{Error, Limits, Source};
use doma_profile::Setup;
use rustix::fs::{FlockOperation, Mode, OFlags, flock};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub(crate) const SETUP: &str = "setup.json";
pub(crate) const MANIFEST: &str = "snapshot.json";
/// The folder with the Doma source in a snapshot, for a build that isn't a release.
pub const DOMA_SOURCE: &str = "doma-source";

const ALONG: &str = ".along";
const LATEST: &str = "latest";
const ORIGIN: &str = "origin.json";
const SOURCE: &str = "source";
const BUILDS: &str = ".builds";
const LOCK: &str = ".lock";
/// Folders that aren't finished yet, and folders on their way out.
const NEW: &str = ".new-";
const OLD: &str = ".old-";

/// What `snapshot.json` says: everything the ID covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Manifest {
    /// `sha256-…` over everything below.
    pub id: String,
    /// The format of this list.
    pub format: u32,
    /// The schema version of the profile.
    pub schema: u32,
    /// The TOML file Doma read first, relative to the root of the source.
    pub entry: String,
    pub build: Build,
    /// Git information for a local build only. Old snapshots and unpacked folders have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_revision: Option<crate::FolderRevision>,
    /// Every other file in the folder, by its path.
    pub files: BTreeMap<String, Frozen>,
}

/// The Doma build a snapshot is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "kebab-case")]
pub enum Build {
    /// An official release, such as `1.0`.
    Release { version: String },
    /// A fork, pinned to a commit. Its source is in `doma-source/`.
    Repository { url: String, commit: String },
    /// A local source folder with its uncommitted edits. Its source is in `doma-source/`.
    Folder,
}

/// One file of a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Frozen {
    File {
        sha256: String,
        size: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        executable: bool,
    },
    /// A symbolic link in the Doma source. It never leads out of it.
    Link { link: String },
}

const FORMAT: u32 = 1;

/// Where a snapshot came from. The same snapshot can come from several places, so this isn't part of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct Origin {
    pub source: Source,
    /// A local choice, kept beside the snapshot and never in its manifest or a bundle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_folder: Option<String>,
    pub revision: Option<String>,
    pub computer: Option<String>,
    /// The source at just this revision, if it can be named.
    pub pinned: Option<Source>,
    pub files: Files,
}

/// Which files are kept in `source/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Files {
    None,
    /// The whole download. The revision says which one.
    Download,
    /// Those that were included in a folder of this computer. The hash changes with any of them.
    Collected(String),
}

impl Origin {
    /// Tells one origin from another. The same origin always has the same files.
    fn key(&self) -> Result<String, Error> {
        Ok(sha256(canonical(crate::as_json(self)?).as_bytes()))
    }
}

/// What [`collect_garbage`] removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Garbage {
    pub snapshots: Vec<String>,
    /// The size of all removed files. On Btrfs less may become free, because copies can share their data.
    pub bytes: u64,
}

/// Why a snapshot in the store can't be used.
#[derive(Debug)]
pub(crate) enum Unusable {
    Missing,
    /// A file isn't what the ID says.
    Changed(String),
    Newer,
    Io(PathBuf, std::io::Error),
}

pub(crate) fn is_id(id: &str) -> bool {
    id.strip_prefix("sha256-").is_some_and(is_hash)
}

fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Takes `<ID>` or `<ID>+<hash>` apart.
pub(crate) fn take_apart(name: &str) -> Result<(&str, Option<&str>), Error> {
    let (id, beside) = match name.split_once('+') {
        Some((id, beside)) => (id, Some(beside)),
        None => (name, None),
    };
    match is_id(id) && beside.is_none_or(is_hash) {
        true => Ok((id, beside)),
        false => Err(not_an_id(name)),
    }
}

fn not_an_id(name: &str) -> Error {
    Error::Source(format!("\"{name}\" isn't the ID of a snapshot."))
}

/// JSON with sorted keys, so that the same content always has the same bytes.
pub(crate) fn canonical(mut value: Value) -> String {
    value.sort_all_objects();
    value.to_string()
}

pub(crate) fn readable(mut value: Value) -> Vec<u8> {
    value.sort_all_objects();
    let mut text = format!("{value:#}");
    text.push('\n');
    text.into_bytes()
}

/// The ID of what `snapshot.json` says.
fn identify(manifest: &Value) -> String {
    let mut manifest = manifest.clone();
    if let Value::Object(fields) = &mut manifest {
        fields.remove("id");
    }
    format!("sha256-{}", sha256(canonical(manifest).as_bytes()))
}

/// Whether a link stays in the folder it is in, wherever that folder is and whatever other links are in it. `..` is
/// only fine at the start: after a name, that name may be a link, and `..` would lead up from where it points to.
pub(crate) fn link_stays_inside(link: &Path, target: &Path) -> bool {
    use std::path::Component;
    let mut depth = link.components().count().saturating_sub(1);
    let mut named = false;
    for part in target.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(_) => named = true,
            Component::ParentDir if !named && depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    !target.as_os_str().is_empty()
}

fn read_all(mut file: File, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut file).take(limit + 1).read_to_end(&mut bytes)?;
    match bytes.len() as u64 > limit {
        true => Err(std::io::Error::other("it is too large")),
        false => Ok(bytes),
    }
}

/// Large enough for the list of 100,000 files. The activation helper reads it as root, and anyone can write one.
const LONGEST_MANIFEST: u64 = 32 * 1024 * 1024;

/// Reads `snapshot.json` and checks that it belongs to this ID.
fn read_manifest(root: &Root, id: &str) -> Result<Manifest, Unusable> {
    let changed = || Unusable::Changed(MANIFEST.into());
    let bytes = root
        .file(MANIFEST, Links::Never)
        .and_then(|file| read_all(file, LONGEST_MANIFEST).map_err(Trouble::Io))
        .map_err(|_| changed())?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| changed())?;
    // The exact bytes, because others read this file, too, and may see something else in odd JSON.
    if value.get("id").and_then(Value::as_str) != Some(id)
        || identify(&value) != id
        || readable(value.clone()) != bytes
    {
        return Err(changed());
    }
    if value.get("format").and_then(Value::as_u64) != Some(FORMAT.into()) {
        return Err(Unusable::Newer);
    }
    let manifest: Manifest = serde_json::from_value(value).map_err(|_| Unusable::Newer)?;
    for (path, frozen) in &manifest.files {
        let fine = inside(path.as_ref()).is_some_and(|inside| inside.as_os_str() == path.as_str())
            && path != MANIFEST
            && match (frozen, Path::new(path).strip_prefix(DOMA_SOURCE)) {
                (Frozen::Link { link }, Ok(path)) => link_stays_inside(path, link.as_ref()),
                (Frozen::Link { .. }, Err(_)) => false,
                (Frozen::File { .. }, _) => true,
            };
        if !fine {
            return Err(Unusable::Changed(path.clone()));
        }
    }
    Ok(manifest)
}

/// The hash of a file, unless it has another size.
fn hash(file: File, size: u64) -> std::io::Result<Option<String>> {
    if file.metadata()?.len() != size {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    // It may still grow. One byte more than expected is enough to know that it is another file.
    let mut file = file.take(size.saturating_add(1));
    let mut buffer = vec![0; 128 * 1024];
    let mut count = 0;
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok((count == size).then(|| hex::encode(hash.finalize()))),
            Ok(read) => {
                count += read as u64;
                hash.update(&buffer[..read]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Checks every byte of a snapshot.
pub(crate) fn verify(folder: &Path, id: &str) -> Result<Manifest, Unusable> {
    if std::fs::symlink_metadata(folder).is_err() {
        return Err(Unusable::Missing);
    }
    let changed = |path: &str| Unusable::Changed(path.to_owned());
    let root = Root::open(folder).map_err(|error| Unusable::Io(folder.into(), error))?;
    let manifest = read_manifest(&root, id)?;

    // Nothing may have been added either. A build would see it.
    let mut found = 0;
    for entry in walkdir::WalkDir::new(folder).min_depth(1) {
        let entry = entry.map_err(|error| {
            Unusable::Io(
                error.path().unwrap_or(folder).to_owned(),
                error
                    .into_io_error()
                    .unwrap_or(std::io::ErrorKind::Other.into()),
            )
        })?;
        let path = entry
            .path()
            .strip_prefix(folder)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| changed("a file"))?;
        if entry.file_type().is_dir() {
            let inside = format!("{path}/");
            let known = manifest
                .files
                .range(inside.clone()..)
                .next()
                .is_some_and(|(file, _)| file.starts_with(&inside));
            if !known {
                return Err(changed(path));
            }
        } else if path != MANIFEST {
            if !manifest.files.contains_key(path) {
                return Err(changed(path));
            }
            found += 1;
        }
    }
    if found != manifest.files.len() {
        let missing = manifest
            .files
            .keys()
            .find(|path| std::fs::symlink_metadata(folder.join(path)).is_err());
        return Err(changed(missing.map_or("a file", String::as_str)));
    }

    for (path, frozen) in &manifest.files {
        let same = match frozen {
            Frozen::Link { link } => root
                .link(path)
                .is_ok_and(|target| target.as_os_str() == link.as_str()),
            Frozen::File {
                sha256,
                size,
                executable,
            } => match root.file(path, Links::Never) {
                Ok(file) => {
                    let metadata = file
                        .metadata()
                        .map_err(|error| Unusable::Io(folder.join(path), error))?;
                    (metadata.permissions().mode() & 0o100 != 0) == *executable
                        && hash(file, *size)
                            .map_err(|error| Unusable::Io(folder.join(path), error))?
                            .as_ref()
                            == Some(sha256)
                }
                Err(_) => false,
            },
        };
        if !same {
            return Err(changed(path));
        }
    }
    Ok(manifest)
}

/// A folder that disappears again unless it is moved to its place.
pub(crate) struct Staging {
    path: PathBuf,
    /// Tells the garbage collection that someone is still working in here. Ends with the process, even in a crash.
    _in_use: File,
}

impl Staging {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn folder(&self, name: &str) -> Result<PathBuf, Error> {
        let path = self.path.join(name);
        std::fs::create_dir(&path).map_err(Error::io(&path))?;
        Ok(path)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Nothing to tell anyone: the next garbage collection takes what is left.
        let _ = remove(&self.path);
    }
}

/// Removes a folder, read-only ones included.
fn remove(folder: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(folder) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return std::fs::remove_file(folder),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    }
    for entry in walkdir::WalkDir::new(folder).follow_root_links(false) {
        // Changed on the way in, before the walk looks inside.
        if let Ok(entry) = entry
            && entry.file_type().is_dir()
            && entry
                .metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o700 != 0o700)
        {
            open_up(entry.path())?;
        }
    }
    std::fs::remove_dir_all(folder)
}

/// Lets the owner change what is in a folder. Never in one behind a link.
fn open_up(folder: &Path) -> std::io::Result<()> {
    let folder = Root::exactly(folder)?;
    std::fs::set_permissions(folder.way(), PermissionsExt::from_mode(0o700))
}

fn size_of(folder: &Path) -> u64 {
    walkdir::WalkDir::new(folder)
        .follow_root_links(false)
        .into_iter()
        .flatten()
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| entry.metadata().ok())
        .map(|metadata| metadata.len())
        .sum()
}

fn sync(folder: &Path) -> std::io::Result<()> {
    File::open(folder)?.sync_all()
}

#[derive(Debug, Clone)]
pub(crate) struct Store {
    folder: PathBuf,
}

impl Store {
    /// Opens the store, and creates it for the owner alone if it isn't there.
    pub fn open(folder: &Path) -> Result<Store, Error> {
        let folder = std::path::absolute(folder).map_err(Error::io(folder))?;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .map_err(Error::io(&folder))?;
        Ok(Store { folder })
    }

    /// Held while something in the store gets its name or loses it. Released with the returned file.
    fn lock(&self) -> Result<File, Error> {
        let path = self.folder.join(LOCK);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(OFlags::NOFOLLOW.bits() as i32)
            .open(&path)
            .map_err(Error::io(&path))?;
        flock(&file, FlockOperation::LockExclusive)
            .map_err(|error| Error::io(&path)(error.into()))?;
        Ok(file)
    }

    pub fn path_of(&self, id: &str) -> PathBuf {
        self.folder.join(id)
    }

    /// A folder to work in, on the same drive as the store.
    pub fn staging(&self) -> Result<Staging, Error> {
        // Under the lock, so that the garbage collection never sees it before it is marked as in use.
        let _lock = self.lock()?;
        let path = tempfile::Builder::new()
            .prefix(NEW)
            .tempdir_in(&self.folder)
            .map_err(Error::io(&self.folder))?
            .keep();
        let in_use = File::open(&path).map_err(Error::io(&path))?;
        flock(&in_use, FlockOperation::LockExclusive)
            .map_err(|error| Error::io(&path)(error.into()))?;
        Ok(Staging {
            path,
            _in_use: in_use,
        })
    }

    /// Takes something out of the way, to be removed later. The name it had is free at once.
    fn retire(&self, path: &Path) -> Result<PathBuf, Error> {
        let holder = tempfile::Builder::new()
            .prefix(OLD)
            .tempdir_in(&self.folder)
            .map_err(Error::io(&self.folder))?;
        let old = holder.path().join("old");
        let is_folder = std::fs::symlink_metadata(path)
            .map_err(Error::io(path))?
            .is_dir();
        // A folder can only move to another one while it may be written to.
        if is_folder {
            open_up(path).map_err(Error::io(path))?;
        }
        std::fs::rename(path, &old).map_err(Error::io(path))?;
        // Until here, the empty holder would have removed itself.
        let _ = holder.keep();
        Ok(old)
    }

    /// Notes that a snapshot was used just now. The lock must be held, or it could be gone a moment later.
    fn touch(&self, id: &str) -> std::io::Result<()> {
        File::open(self.along(id).join(LATEST))
            .or_else(|_| File::open(self.path_of(id)))?
            .set_modified(SystemTime::now())
    }

    /// Everything that belongs to a snapshot and isn't covered by its ID.
    fn along(&self, id: &str) -> PathBuf {
        self.folder.join(ALONG).join(id)
    }

    /// Opens a folder in here, and makes what is missing of it. A link in its place is an error: what gets a name in there would get it
    /// anywhere.
    fn make(&self, names: &[&str]) -> Result<Root, Error> {
        let mut path = self.folder.clone();
        let mut folder = Root::open(&path).map_err(Error::io(&path))?;
        for name in names {
            path.push(name);
            match std::fs::create_dir(folder.way().join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                    return Err(Error::io(path)(e));
                }
                _ => folder = folder.folder(name).map_err(Error::io(&path))?,
            }
        }
        Ok(folder)
    }

    /// Checks a snapshot and what it holds. It then counts as used.
    pub fn read(&self, id: &str) -> Result<Manifest, Error> {
        if !is_id(id) {
            return Err(not_an_id(id));
        }
        {
            let _lock = self.lock()?;
            // If it isn't there, the check below says so.
            let _ = self.touch(id);
        }
        verify(&self.path_of(id), id).map_err(|why| unusable(id, why))
    }

    /// Remembers where a snapshot came from and which files came along, and that it was used just now. Returns the hash
    /// that names this origin among all others of the snapshot. `source` is the folder with the files, moved from where
    /// it is.
    ///
    /// Nothing that was remembered before changes: somebody may be looking at it, or may have approved it already.
    pub fn remember(
        &self,
        id: &str,
        origin: &Origin,
        source: Option<&Path>,
    ) -> Result<String, Error> {
        let key = origin.key()?;
        // Complete before it gets its name.
        let new = self.staging()?;
        write_whole(&new.path().join(ORIGIN), &readable(crate::as_json(origin)?))?;
        if let Some(source) = source {
            std::fs::rename(source, new.path().join(SOURCE)).map_err(Error::io(source))?;
        }

        let _lock = self.lock()?;
        let folder = self.make(&[ALONG, id])?;
        let along = folder.way();
        let place = along.join(&key);
        let is_complete =
            place.join(ORIGIN).is_file() && (source.is_none() || place.join(SOURCE).is_dir());
        if is_complete {
            touch_file(&place.join(ORIGIN)).map_err(Error::io(&place))?;
        } else {
            // Somebody has taken something out of it. The same files are right here.
            let old = std::fs::symlink_metadata(&place)
                .is_ok()
                .then(|| self.retire(&place))
                .transpose()?;
            std::fs::rename(new.path(), &place).map_err(Error::io(&place))?;
            if let Some(old) = old.as_deref().and_then(Path::parent) {
                let _ = remove(old);
            }
        }
        // Whoever knows only the ID gets the files that came last, and not none because the same setup was looked at
        // again without them.
        let has_files = self
            .latest(id)
            .is_some_and(|key| along.join(key).join(SOURCE).is_dir());
        match source.is_none() && has_files {
            true => self.touch(id).map_err(Error::io(&along))?,
            false => write_whole(&along.join(LATEST), key.as_bytes())?,
        }
        Ok(key)
    }

    /// The origin of a snapshot that was resolved last.
    fn latest(&self, id: &str) -> Option<String> {
        let file = File::open(self.along(id).join(LATEST)).ok()?;
        let key = String::from_utf8(read_all(file, 100).ok()?).ok()?;
        is_hash(&key).then_some(key)
    }

    /// Where a snapshot came from, and the hash that names this origin: the given one, or else the latest. `None` if the
    /// snapshot was copied here without a word about it. A given one that is gone is an error.
    pub fn origin(
        &self,
        id: &str,
        wanted: Option<&str>,
    ) -> Result<Option<(String, Origin)>, Error> {
        let Some(key) = wanted.map(str::to_owned).or_else(|| self.latest(id)) else {
            return Ok(None);
        };
        let _lock = self.lock()?;
        let path = self.along(id).join(&key).join(ORIGIN);
        let read = || {
            let origin = File::open(&path).ok()?;
            let origin: Origin =
                serde_json::from_slice(&read_all(origin, 1024 * 1024).ok()?).ok()?;
            if origin.build_folder.is_some() && origin.key().ok()? != key {
                return None;
            }
            // Used again, so it stays for a while longer.
            let _ = touch_file(&path);
            Some(origin)
        };
        match read() {
            Some(origin) => Ok(Some((key, origin))),
            None if wanted.is_none() => Ok(None),
            None => Err(Error::Source(format!(
                "The files that came along with the snapshot {id} aren't on this computer any more. Open its source again."
            ))),
        }
    }

    /// What was kept of the source of a snapshot.
    pub fn source(&self, id: &str, key: &str) -> PathBuf {
        self.along(id).join(key).join(SOURCE)
    }

    /// A snapshot that holds the Doma source of this commit.
    pub fn with_doma(&self, commit: &str) -> Option<(PathBuf, Manifest)> {
        let file = File::open(self.folder.join(BUILDS).join(commit)).ok()?;
        let id = String::from_utf8(read_all(file, 100).ok()?).ok()?;
        let manifest = self.read(&id).ok()?;
        let same = matches!(&manifest.build, Build::Repository { commit: c, .. } if c == commit);
        same.then(|| (self.path_of(&id), manifest))
    }

    pub fn remember_doma(&self, commit: &str, id: &str) -> Result<(), Error> {
        let folder = self.make(&[BUILDS])?;
        write_whole(&folder.way().join(commit), id.as_bytes())
    }
}

fn touch_file(path: &Path) -> std::io::Result<()> {
    File::open(path)?.set_modified(SystemTime::now())
}

/// Replaces a file in one step.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(Error::io(folder))?;
    file.write_all(bytes).map_err(Error::io(path))?;
    file.persist(path)
        .map_err(|error| Error::io(path)(error.error))?;
    Ok(())
}

pub(crate) fn unusable(id: &str, why: Unusable) -> Error {
    match why {
        Unusable::Missing => Error::Source(format!(
            "The snapshot {id} isn't on this computer any more. Open its source again."
        )),
        Unusable::Changed(file) => Error::Source(format!(
            "The snapshot {id} was changed on the disk: {file} isn't what it was. Open its source again."
        )),
        Unusable::Newer => Error::Source(format!(
            "The snapshot {id} was made by a newer Doma. Update Doma, or open its source again."
        )),
        Unusable::Io(path, error) => Error::Io { path, error },
    }
}

/// A snapshot in the making.
pub(crate) struct Freezer<'s> {
    store: &'s Store,
    staging: Staging,
    files: BTreeMap<String, Frozen>,
    budget: Budget,
    folder_revision: Option<crate::FolderRevision>,
}

impl<'s> Freezer<'s> {
    pub fn new(store: &'s Store, what: &str, limits: &Limits) -> Result<Freezer<'s>, Error> {
        Ok(Freezer {
            store,
            staging: store.staging()?,
            files: BTreeMap::new(),
            budget: Budget::new(what, limits),
            folder_revision: None,
        })
    }

    pub fn record_folder(&mut self, root: &Path, before: Option<String>) {
        self.folder_revision =
            crate::folder::record(root, before, self.staging.path(), &self.files);
    }

    pub fn limits(&self) -> &Limits {
        self.budget.limits()
    }

    fn create(&mut self, name: &str) -> Result<PathBuf, Error> {
        self.budget.file()?;
        let path = self.staging.path().join(name);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(Error::io(folder))?;
        }
        Ok(path)
    }

    pub fn bytes(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        self.file(name, &mut &bytes[..], false)
    }

    pub fn file(&mut self, name: &str, from: &mut dyn Read, executable: bool) -> Result<(), Error> {
        let path = self.create(name)?;
        let mut to = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(Error::io(&path))?;
        let (sha256, size) = self.budget.copy(from, &mut to)?.map_err(Error::io(&path))?;
        let mode = if executable { 0o555 } else { 0o444 };
        to.set_permissions(PermissionsExt::from_mode(mode))
            .map_err(Error::io(&path))?;
        self.files.insert(
            name.to_owned(),
            Frozen::File {
                sha256,
                size,
                executable,
            },
        );
        Ok(())
    }

    /// The caller has checked where it leads.
    pub fn link(&mut self, name: &str, target: &str) -> Result<(), Error> {
        let path = self.create(name)?;
        symlink(target, &path).map_err(Error::io(&path))?;
        self.files.insert(
            name.to_owned(),
            Frozen::Link {
                link: target.to_owned(),
            },
        );
        Ok(())
    }

    /// Takes a file or link from a snapshot, which must be exactly what its list says.
    pub fn take(
        &mut self,
        from: &Root,
        id: &str,
        name: &str,
        expected: &Frozen,
    ) -> Result<(), Error> {
        let changed = || unusable(id, Unusable::Changed(name.to_owned()));
        match expected {
            Frozen::Link { link } => {
                let target = from.link(name).map_err(|_| changed())?;
                if target.as_os_str().as_bytes() != link.as_bytes() {
                    return Err(changed());
                }
                self.link(name, link)?;
            }
            Frozen::File { executable, .. } => {
                let mut file = from.file(name, Links::Never).map_err(|_| changed())?;
                self.file(name, &mut file, *executable)?;
            }
        }
        match self.files.get(name) == Some(expected) {
            true => Ok(()),
            false => Err(changed()),
        }
    }

    /// Gives the snapshot its ID and its place.
    pub fn finish(self, schema: u32, entry: &str, build: Build) -> Result<Manifest, Error> {
        let mut manifest = Manifest {
            id: String::new(),
            format: FORMAT,
            schema,
            entry: entry.to_owned(),
            build,
            folder_revision: self.folder_revision,
            files: self.files,
        };
        let as_json = |manifest: &Manifest| {
            serde_json::to_value(manifest).map_err(|error| {
                Error::Source(format!("Doma can't write down the snapshot: {error}."))
            })
        };
        manifest.id = identify(&as_json(&manifest)?);
        let staging = self.staging.path();
        // On its own level, so that the folder can be read-only before it is moved.
        let list = staging.join(MANIFEST);
        let text = readable(as_json(&manifest)?);
        if text.len() as u64 > LONGEST_MANIFEST {
            return Err(self.budget.too_large());
        }
        std::fs::write(&list, text).map_err(Error::io(&list))?;
        std::fs::set_permissions(&list, PermissionsExt::from_mode(0o444))
            .map_err(Error::io(&list))?;
        make_durable(staging).map_err(Error::io(staging))?;

        let place = self.store.path_of(&manifest.id);
        let _lock = self.store.lock()?;
        let mut old = None;
        if std::fs::symlink_metadata(&place).is_ok() {
            if verify(&place, &manifest.id).is_ok() {
                self.store.touch(&manifest.id).map_err(Error::io(&place))?;
                return Ok(manifest);
            }
            // Someone changed it on the disk. What the ID promises is right here.
            old = Some(self.store.retire(&place)?);
        }
        std::fs::rename(staging, &place).map_err(Error::io(&place))?;
        sync(&self.store.folder).map_err(Error::io(&self.store.folder))?;
        if let Some(old) = old.as_deref().and_then(Path::parent) {
            let _ = remove(old);
        }
        Ok(manifest)
    }
}

/// Makes all folders read-only and waits until everything is on the disk. Without that, a power cut could leave the
/// name of a snapshot with empty files behind it.
fn make_durable(folder: &Path) -> std::io::Result<()> {
    let mut files = Vec::new();
    let mut folders = Vec::new();
    for entry in walkdir::WalkDir::new(folder) {
        let entry = entry.map_err(|error| {
            error
                .into_io_error()
                .unwrap_or(std::io::ErrorKind::Other.into())
        })?;
        match entry.file_type() {
            kind if kind.is_dir() => folders.push(entry.into_path()),
            kind if kind.is_file() => files.push(entry.into_path()),
            _ => {}
        }
    }
    for folder in &folders {
        std::fs::set_permissions(folder, PermissionsExt::from_mode(0o555))?;
    }
    // One by one for a profile. A whole source tree is faster in one go, although that also waits for others.
    if files.len() > 100 {
        let root = rustix::fs::open(
            folder,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        rustix::fs::syncfs(&root)?;
    } else {
        for path in files.iter().chain(&folders) {
            sync(path)?;
        }
    }
    Ok(())
}

/// Copies a snapshot from a store that may belong to someone else and change at any moment. Every byte is checked while
/// it is copied, so what arrives is what the ID says, or nothing. `from/<id>` may be a link to the folder.
pub(crate) fn copy(
    id: &str,
    from: &Path,
    store: &Store,
    limits: &Limits,
) -> Result<Manifest, Error> {
    if !is_id(id) {
        return Err(not_an_id(id));
    }
    let folder = from.join(id);
    let root = match Root::open(&folder) {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(unusable(id, Unusable::Missing));
        }
        Err(error) => return Err(Error::io(folder)(error)),
    };
    let expected = read_manifest(&root, id).map_err(|why| unusable(id, why))?;
    let mut freezer = Freezer::new(store, &format!("The snapshot {id}"), limits)?;
    for (name, frozen) in &expected.files {
        freezer.take(&root, id, name, frozen)?;
    }
    // Which commit a folder was at can only be found out where it is.
    freezer.folder_revision = expected.folder_revision.clone();
    let made = freezer.finish(expected.schema, &expected.entry, expected.build.clone())?;
    match made == expected {
        true => Ok(made),
        // The list holds something this Doma doesn't know.
        false => Err(unusable(id, Unusable::Newer)),
    }
}

/// Reads the setup of a snapshot that was verified.
pub(crate) fn read_setup(folder: &Path, id: &str) -> Result<Setup, Error> {
    let path = folder.join(SETUP);
    let bytes = File::open(&path)
        .and_then(|file| read_all(file, LONGEST_MANIFEST))
        .map_err(Error::io(&path))?;
    serde_json::from_slice(&bytes).map_err(|_| unusable(id, Unusable::Newer))
}

/// Removes snapshots that nobody has used for `unused_for`, except those in `keep`: the ones that generations on this
/// computer were built from, and any that are open. Using means resolving or [opening](crate::Snapshot::open) one.
/// `keep` takes IDs and [references](crate::Snapshot::reference).
///
/// Files that came along with an earlier version of a source go by the same rule, also if the snapshot itself stays.
///
/// Also removes what an interrupted Doma left behind. Safe to run at any time: a snapshot that is being made isn't
/// touched.
///
/// Links lead nowhere. Every program of the owner can put one into the store, and whoever clears it away may open more than they can. So all of
/// it is looked up below folders that are open already.
pub fn collect_garbage(
    store: &Path,
    keep: &[String],
    unused_for: Duration,
) -> Result<Garbage, Error> {
    if !store.exists() {
        return Ok(Garbage::default());
    }
    let path = Store::open(store)?.folder;
    let root = Root::exactly(&path).map_err(Error::io(&path))?;
    let store = Store { folder: root.way() };
    let now = SystemTime::now();
    // A time in the future means that the clock was wrong once. It says nothing about the age.
    let is_old = |used: SystemTime| now.duration_since(used).is_ok_and(|age| age >= unused_for);
    let keep: Vec<(&str, Option<&str>)> = keep
        .iter()
        .filter_map(|name| take_apart(name).ok())
        .collect();
    let mut garbage = Garbage::default();
    let mut old = Vec::new();
    {
        let _lock = store.lock()?;
        let names = |folder: &Path| -> Result<Vec<(String, PathBuf)>, Error> {
            match std::fs::read_dir(folder) {
                Ok(entries) => Ok(entries
                    .flatten()
                    .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
                    .collect()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                Err(error) => Err(Error::io(folder)(error)),
            }
        };
        for (name, path) in names(&store.folder)? {
            if name.starts_with(OLD) {
                old.push(path);
            } else if name.starts_with(NEW) {
                // If its owner still lived, it would hold this lock.
                let abandoned = File::open(&path).is_ok_and(|folder| {
                    flock(&folder, FlockOperation::NonBlockingLockExclusive).is_ok()
                });
                if abandoned {
                    match store.retire(&path) {
                        Ok(path) => old.push(path),
                        // Its owner has just finished and taken it away.
                        Err(Error::Io { error, .. })
                            if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error),
                    }
                }
            } else if is_id(&name) && !keep.iter().any(|(id, _)| *id == name) {
                let used = std::fs::metadata(store.along(&name).join(LATEST))
                    .or_else(|_| std::fs::metadata(&path))
                    .and_then(|metadata| metadata.modified())
                    .map_err(Error::io(&path))?;
                if is_old(used) {
                    old.push(store.retire(&path)?);
                    garbage.snapshots.push(name);
                }
            }
        }
        // A link in here is nobody's. It goes itself, and what it leads to stays.
        for name in [ALONG, BUILDS] {
            let path = store.folder.join(name);
            if path.is_symlink() {
                old.push(store.retire(&path)?);
            }
        }
        let inside = |name: &str| match root.folder(name) {
            Ok(folder) => Ok(Some(folder)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Error::io(path.join(name))(error)),
        };
        let (along, builds) = (inside(ALONG)?, inside(BUILDS)?);
        let all = |folder: &Option<Root>| match folder {
            Some(folder) => names(&folder.way()),
            None => Ok(Vec::new()),
        };
        for (id, path) in all(&along)? {
            let its = along.as_ref().and_then(|along| along.folder(&id).ok());
            let (true, Some(its)) = (store.path_of(&id).exists(), its) else {
                old.push(store.retire(&path)?);
                continue;
            };
            let latest = store.latest(&id);
            for (key, path) in names(&its.way())? {
                let stays = key == LATEST
                    || latest.as_ref() == Some(&key)
                    || keep.contains(&(id.as_str(), Some(key.as_str())));
                let used = std::fs::metadata(path.join(ORIGIN)).and_then(|m| m.modified());
                // Without an origin, nobody can ask for it.
                if !stays && used.map_or(true, is_old) {
                    old.push(store.retire(&path)?);
                }
            }
        }
        for (_, path) in all(&builds)? {
            let id = std::fs::read_to_string(&path).unwrap_or_default();
            if !is_id(&id) || !store.path_of(&id).exists() {
                std::fs::remove_file(&path).map_err(Error::io(&path))?;
            }
        }
    }
    // Without the lock: erasing can take a while, and nobody looks for these names any more.
    for path in old {
        let holder = match path.parent() {
            Some(parent) if parent != store.folder => parent,
            _ => &path,
        };
        garbage.bytes += size_of(holder);
        remove(holder).map_err(Error::io(holder))?;
    }
    garbage.snapshots.sort();
    Ok(garbage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_may_only_lead_around_inside() {
        let stays = |link: &str, target: &str| link_stays_inside(link.as_ref(), target.as_ref());
        assert!(stays("a", "b"));
        assert!(stays("docs/a", "../LICENSE"));
        assert!(stays("docs/a", "./b/c"));
        assert!(!stays("a", "../b"));
        assert!(!stays("docs/a", "../../b"));
        assert!(!stays("a", "/etc/passwd"));
        assert!(!stays("a", ""));
        // If `deep` is itself a link to the top, this leads out, although it doesn't look like it.
        assert!(!stays("a", "deep/deeper/../.."));
    }

    #[test]
    fn an_id_is_never_a_path() {
        assert!(is_id(&format!("sha256-{}", "0a".repeat(32))));
        for id in [
            "",
            "..",
            "sha256-",
            "sha256-../../../etc",
            &format!("sha256-{}", "0A".repeat(32)),
            &format!("sha256-{}/", "0a".repeat(32)),
        ] {
            assert!(!is_id(id), "{id}");
        }
        let (id, hash) = (format!("sha256-{}", "0a".repeat(32)), "1b".repeat(32));
        assert_eq!(take_apart(&id).unwrap(), (id.as_str(), None));
        let both = format!("{id}+{hash}");
        assert_eq!(take_apart(&both).unwrap(), (id.as_str(), Some(&*hash)));
        for name in [
            format!("{id}+"),
            format!("{id}+../../x"),
            format!("{both}+{hash}"),
            format!("+{hash}"),
        ] {
            assert!(take_apart(&name).is_err(), "{name}");
        }
    }

    #[test]
    fn the_id_covers_everything_but_itself() {
        let one: Value = serde_json::json!({ "id": "x", "b": 1, "a": { "d": 1, "c": 2 } });
        let two: Value = serde_json::json!({ "a": { "c": 2, "d": 1 }, "id": "y", "b": 1 });
        let three: Value = serde_json::json!({ "a": { "c": 2, "d": 2 }, "b": 1 });
        assert_eq!(identify(&one), identify(&two));
        assert_ne!(identify(&one), identify(&three));
        assert!(is_id(&identify(&one)));
    }
}
