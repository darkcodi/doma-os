//! A signed repository gives a package a lasting identity. The publisher can update its own app, never the app of
//! another publisher or a file opened by hand. The profile service verifies the repository and selects the packages.
//! This crate checks the private copies against that selection and unpacks all of them in one helper.

use crate::{
    Download, Downloads, Error, Found, Kind, Progress, UNFINISHED, deb, entry, hash, helper, kind,
};
use doma_archives::place::Place;
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

const RECORD: &str = "debian.json";

/// One entry from the signed Packages index. Only its number goes into a path in the app's folder.
#[derive(Debug, Serialize, Deserialize)]
pub struct Deb {
    #[serde(skip)]
    pub file: PathBuf,
    pub sha256: String,
    pub package: String,
    pub version: String,
}

/// The first package has the app. The rest are the packages it needs.
pub struct Debian<'a> {
    pub id: &'a str,
    pub source: &'a str,
    pub packages: &'a [Deb],
    pub runtime: &'a Path,
}

pub fn debian_id(id: &str) -> bool {
    id.strip_prefix("download.debian.").is_some_and(|digits| {
        digits.len() == 32
            && digits
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

impl Downloads {
    pub(crate) fn is_debian(&self, id: &str) -> bool {
        debian_id(id)
            && self
                .of(id)
                .is_some_and(|folder| folder.join(RECORD).is_file())
    }

    /// Installs or replaces an app. The downloads lock covers the whole change, including removal of the old version.
    pub fn install_debian(
        &self,
        app: Debian<'_>,
        program: &Path,
        tell: &mut dyn FnMut(Progress),
        is_stopped: &dyn Fn() -> bool,
    ) -> Result<Download, Error> {
        let root = app.packages.first().ok_or(Error::Damaged)?;
        if !debian_id(app.id) {
            return Err(Error::Damaged);
        }
        let _lock = self.lock(is_stopped)?;
        let new = tempfile::Builder::new()
            .prefix(UNFINISHED)
            .tempdir_in(&self.folder)?;
        let original = new.path().join("original");
        fs::create_dir(&original)?;
        let mut size = 0u64;
        for (at, package) in app.packages.iter().enumerate() {
            if is_stopped() {
                return Err(Error::Stopped);
            }
            let copy = original.join(format!("{at}.deb"));
            size = size
                .checked_add(fs::copy(&package.file, &copy)?)
                .ok_or(Error::Full)?;
            fs::set_permissions(&copy, fs::Permissions::from_mode(0o400))?;
            if hash(&copy, is_stopped)? != package.sha256 {
                return Err(Error::Damaged);
            }
        }
        let record = serde_json::to_vec(app.packages).map_err(|_| Error::Damaged)?;
        fs::write(new.path().join(RECORD), record)?;
        let files = new.path().join("files");
        fs::create_dir(&files)?;
        let found = helper::run(new.path(), &files, program, tell, is_stopped, true)?;
        let download = Download {
            id: app.id.into(),
            kind: Kind::Deb,
            title: found.title.clone(),
            comment: found.comment.clone(),
            version: root.version.clone(),
            sha256: root.sha256.clone(),
            file: format!("{} ({})", root.package, entry::short(app.source, 100)),
            size,
            icon: None,
            added: 0,
            address: None,
            instead_of: None,
        };
        let replace = self.is_debian(app.id);
        // An open room may still read files from the old version. Only lock at the switch, never while downloading.
        let _closed = replace.then(|| closed(app.runtime, app.id)).transpose()?;
        self.publish(new, download, found, replace, is_stopped)
    }
}

/// The same lock as `doma-room` in services/room/src/run.rs, held only while the two versions change places.
pub(crate) fn closed(runtime: &Path, id: &str) -> Result<File, Error> {
    let rooms = runtime.join("doma/rooms");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&rooms)?;
    let short = &hex::encode(Sha256::digest(id))[..12];
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(rooms.join(format!("{short}.lock")))?;
    flock(&lock, FlockOperation::NonBlockingLockExclusive).map_err(|error| {
        if error == rustix::io::Errno::WOULDBLOCK {
            Error::Open
        } else {
            std::io::Error::from(error).into()
        }
    })?;
    Ok(lock)
}

/// Only in the helper. One Place for the whole set means one file limit, all links checked together at the end,
/// and no link in one package can redirect a write of another one.
pub(crate) fn unpack(
    folder: &Path,
    into: &Path,
    tell: doma_archives::Tell,
) -> Result<Found, Error> {
    let record = fs::read(folder.join(RECORD))?;
    let packages: Vec<Deb> = serde_json::from_slice(&record).map_err(|_| Error::Damaged)?;
    let mut place = Place::new(into, None, tell)?.of_a_system();
    let mut root = None;
    for (at, package) in packages.iter().enumerate() {
        let mut file = File::open(folder.join(format!("original/{at}.deb")))?;
        if kind::look(&mut file)? != Some(Kind::Deb) {
            return Err(Error::Damaged);
        }
        let found = deb::unpack(file, &mut place)?;
        if found.package != package.package || found.version != package.version {
            return Err(Error::Damaged);
        }
        if at == 0 {
            // A dependency can have a launcher of its own. Only a launcher from the selected app may be used.
            let entries = entry::entries(into, Kind::Deb);
            let command = terminal(into, &found.package);
            root = Some((found, entries, command));
        }
    }
    if place.finish()?.damaged {
        return Err(Error::Damaged);
    }
    let (found, entries, command) = root.ok_or(Error::Damaged)?;
    match entry::choose(into, Kind::Deb, found.clone(), entries) {
        Err(Error::NoApp) if let Some(command) = command => Ok(Found {
            title: found.package.clone(),
            terminal: true,
            command: vec![command],
            ..found
        }),
        result => result,
    }
}

/// A command that has the package's own name, as in many packages with no desktop entry.
fn terminal(files: &Path, name: &str) -> Option<String> {
    if name.len() > 128
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".+-".contains(&b))
    {
        return None;
    }
    let command = format!("/usr/bin/{name}");
    let path = entry::inside(files, &command)?;
    (path.metadata().ok()?.permissions().mode() & 0o111 != 0).then_some(command)
}
