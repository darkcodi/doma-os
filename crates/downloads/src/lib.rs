//! Apps from downloaded files: AppImage, `.deb` and `.rpm` (docs/APP_ISOLATION.md, "Where apps come from").
//!
//! - **What a file is, its bytes say,** and never its name.
//! - **Nothing of it runs here.** No scripts of a package, and not the program of an AppImage that would unpack it. Its app runs in
//!   its room, and nowhere else.
//! - **A stranger's file can say anything.** The rules of `doma-archives` count for it, and it is read in a process of its own.
//! - **What is there is whole.** An app gets its name when the last file is written.
//!
//! | In `~/.local/share/doma/downloads` | |
//! | --- | --- |
//! | `<name>.<digits>/files` | What was in it. An AppImage as it is, a package as if `files` were `/` |
//! | `<name>.<digits>/original/` | The file itself, because its maker can delete it |
//! | `<name>.<digits>/download.json` | [`Download`] |
//! | `applications/download.<name>.<digits>.desktop` | The entry for the Start menu |
//! | `.system` | A link to the usual Linux around these apps, which keeps it from being cleared away. See `nix/rooms/fhs.nix` |

mod deb;
mod debian;
mod entry;
mod helper;
mod kind;
pub mod origin;
mod rpm;
mod squash;

pub use debian::{Deb, Debian, debian_id};
pub use entry::{Shown, desktop_file, shown};
pub use helper::{HELPER, help};
pub use kind::{Kind, kind_of};

/// Only in a disposable, unprivileged reader. Give up access to everything
/// except the descriptors already open and the empty working directory.
pub fn read_deb(file: File, package: &str, version: &str) -> Result<(), Error> {
    use std::os::fd::AsFd;
    if rustix::process::geteuid().is_root() {
        return Err(Error::Damaged);
    }
    let here = Path::new(".");
    let folder = File::open(here)?;
    let mut tell = |_: &doma_archives::Progress| {};
    let mut place = Place::new(here, Some(2 << 30), &mut tell)?.of_a_system();
    doma_archives::restrict_unpack(folder.as_fd())?;
    let found = deb::unpack(file, &mut place)?;
    let result = place.finish()?;
    if found.package != package
        || found.version != version
        || result.damaged
        || result.left_count != 0
    {
        return Err(Error::Damaged);
    }
    Ok(())
}

use doma_archives::place::{Halt, Place};
use rustix::fs::FlockOperation;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Why nothing came out of a file. Each is the end of a sentence.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Error {
    #[error("it isn't an AppImage, a .deb or a .rpm")]
    Unknown,
    #[error("it is of an old kind that Doma can't unpack")]
    Old,
    #[error("it is for computers with another kind of processor")]
    OtherComputer,
    #[error("it is damaged or not complete")]
    Damaged,
    #[error("there is no app in it that can be started")]
    NoApp,
    #[error("there isn't enough room on the disk")]
    Full,
    #[error("it has more files than Doma unpacks")]
    TooMany,
    #[error("{0}")]
    Disk(String),
    #[error("another app is being unpacked. Try again in a moment")]
    Busy,
    #[error("it was stopped")]
    Stopped,
    #[error("it isn't there any more")]
    Gone,
    #[error("the app is still open. Close it and try again")]
    Open,
    #[error("it is another app")]
    AnotherApp,
    #[error("another version of this app is installed")]
    AnotherVersion,
    #[error("its checksum is another one")]
    Changed,
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        match e.raw_os_error().map(rustix::io::Errno::from_raw_os_error) {
            Some(rustix::io::Errno::NOSPC | rustix::io::Errno::DQUOT) => Error::Full,
            Some(_) => Error::Disk(format!("the disk reports an error: {e}")),
            // The readers say this about what they read.
            None => Error::Damaged,
        }
    }
}

impl From<doma_archives::Error> for Error {
    fn from(e: doma_archives::Error) -> Self {
        use doma_archives::Error as Its;
        match e {
            Its::Full { .. } => Error::Full,
            Its::TooMany => Error::TooMany,
            Its::Disk(number) => std::io::Error::from_raw_os_error(number).into(),
            _ => Error::Damaged,
        }
    }
}

impl From<Halt> for Error {
    fn from(halt: Halt) -> Self {
        match halt {
            Halt::Over(e) => e.into(),
            Halt::Broken => Error::Damaged,
        }
    }
}

/// What a file says about its app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    pub package: String,
    pub version: String,
    pub title: String,
    pub comment: String,
    pub categories: Vec<String>,
    /// The program as the room has it, and what it gets. For an AppImage, only what `AppRun` gets.
    pub command: Vec<String>,
    /// In its files.
    pub icon: Option<String>,
    /// What its windows call themselves.
    pub window: String,
    pub terminal: bool,
    /// The links that it opens, such as `claude` for `claude://`. `None`: it was unpacked before Doma kept them.
    pub links: Option<Vec<String>>,
}

/// An app that came as a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Download {
    /// `download.<name>.<first 32 digits of its SHA-256>`. A catalog app keeps the hash of its repository and package name instead.
    pub id: String,
    pub kind: Kind,
    pub title: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub version: String,
    /// Of the file, or the main package of a Debian app.
    pub sha256: String,
    /// The name of the file, or the package and where it came from.
    pub file: String,
    /// Bytes of the file, including the packages it needed.
    pub size: u64,
    /// The icon, as an absolute path.
    #[serde(default)]
    pub icon: Option<PathBuf>,
    /// Seconds since 1970.
    #[serde(default)]
    pub added: i64,
    /// Where the profile says that the file is. Only an app that came with the profile, or was put into it here, has one. One
    /// without it is the owner's own business, and nobody takes it away because of the profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The SHA-256 that the profile named when the owner chose this file instead, and only for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instead_of: Option<String>,
}

/// Whose place an app takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot<'a> {
    /// It is a new app, with an ID from its own name and checksum.
    New,
    /// That of this app, which has to be there and to have the same name.
    Replace(&'a str),
    /// The profile says which ID it has, whether it is there or not.
    Named(&'a str),
}

/// What to install, and how. See [`Downloads::install`].
#[derive(Debug, Clone, Copy)]
pub struct Install<'a> {
    pub file: &'a Path,
    pub spot: Spot<'a>,
    /// Anything else isn't even unpacked.
    pub sha256: Option<&'a str>,
    /// For [`Download::address`] and [`Download::instead_of`].
    pub address: Option<&'a str>,
    pub instead_of: Option<&'a str>,
    /// `$XDG_RUNTIME_DIR`, which says whether an app is open.
    pub runtime: &'a Path,
}

/// What a file is, without keeping anything of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub found: Found,
    pub size: u64,
    pub sha256: String,
    /// The app that is here under the same name.
    pub installed: Option<Download>,
}

/// How far it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// 0 as long as nobody knows.
    pub bytes: u64,
    pub bytes_done: u64,
}

/// Unpacks a file into a new and empty folder, and says what app is in it. For [`help`], and for nobody who can't be ended.
fn unpack(file: &Path, into: &Path, tell: doma_archives::Tell) -> Result<Found, Error> {
    let mut opened = File::open(file)?;
    let kind = kind::look(&mut opened)?.ok_or(Error::Unknown)?;
    let mut place = Place::new(into, None, tell)?.of_a_system();
    let found = match kind {
        Kind::AppImage => {
            let at = kind::image(&mut opened)?;
            squash::unpack(opened, at, &mut place)?;
            Found::default()
        }
        Kind::Deb => deb::unpack(opened, &mut place)?,
        Kind::Rpm => rpm::unpack(opened, &mut place)?,
    };
    let report = place.finish()?;
    // Half an app is none.
    if report.damaged {
        return Err(Error::Damaged);
    }
    entry::find(into, kind, found)
}

/// Unpacks a file into a new and empty folder, and nothing more. The paths in [`Found::command`] of a package are as if `into`
/// were `/`. For the others as in [`Downloads::add`].
pub fn unpack_into(
    file: &Path,
    into: &Path,
    program: &Path,
    tell: &mut dyn FnMut(Progress),
    is_stopped: &dyn Fn() -> bool,
) -> Result<(Kind, Found), Error> {
    let kind = kind_of(file).ok_or(Error::Unknown)?;
    let found = helper::run(file, into, program, tell, is_stopped, false)?;
    Ok((kind, found))
}

/// The downloaded apps of one person.
#[derive(Debug, Clone)]
pub struct Downloads {
    folder: PathBuf,
}

/// How long somebody waits who wants to remove an app while another one is being unpacked.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(20);
/// The beginning of the name of a folder that isn't complete yet, or that is on its way out.
const UNFINISHED: &str = ".new-";
/// The same for a file that somebody only looks at. Nobody locks those, so they have a folder elsewhere.
pub const SCRATCH: &str = ".files-";
const ABOUT: &str = "download.json";
/// What [`Found`] says, for writing the entry once more.
const FOUND: &str = "found.json";
/// So much of the SHA-256 is in the ID. Whoever could make another file with the same one would get the answers and the home of its app,
/// and with this many digits nobody finds one.
const DIGITS: usize = 32;

impl Downloads {
    /// `home` is the home folder.
    pub fn new(home: &Path) -> Downloads {
        Downloads {
            folder: home.join(".local/share/doma/downloads"),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The link to the usual Linux around these apps.
    pub fn system(&self) -> PathBuf {
        self.folder.join(".system")
    }

    fn applications(&self) -> PathBuf {
        self.folder.join("applications")
    }

    fn of(&self, id: &str) -> Option<PathBuf> {
        let name = id.strip_prefix("download.")?;
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
        let is_one = !name.starts_with('.') && name.contains('.') && name.chars().all(is_name);
        is_one.then(|| self.folder.join(name))
    }

    /// All of them, by title.
    pub fn list(&self) -> Vec<Download> {
        let found = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let read = |folder: PathBuf| {
            let text = fs::read(folder.join(ABOUT)).ok()?;
            let download: Download = serde_json::from_slice(&text).ok()?;
            (self.of(&download.id)? == folder).then_some(download)
        };
        let mut all: Vec<Download> = found.filter_map(|entry| read(entry.path())).collect();
        all.sort_by_cached_key(|download| (download.title.to_lowercase(), download.id.clone()));
        all
    }

    pub fn find(&self, id: &str) -> Option<Download> {
        self.list().into_iter().find(|download| download.id == id)
    }

    /// Nobody else changes anything as long as this is open. What a program that has ended left behind goes now.
    fn lock(&self, is_stopped: &dyn Fn() -> bool) -> Result<File, Error> {
        fs::create_dir_all(&self.folder)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.folder.join(".lock"))?;
        // Whoever has it can be stuck for long, and this one can be stopped.
        while let Err(e) = rustix::fs::flock(&lock, FlockOperation::NonBlockingLockExclusive) {
            if e != rustix::io::Errno::WOULDBLOCK {
                return Err(std::io::Error::from(e).into());
            }
            if is_stopped() {
                return Err(Error::Stopped);
            }
            std::thread::sleep(helper::LOOK);
        }
        for entry in fs::read_dir(&self.folder)?.flatten() {
            if entry.file_name().to_string_lossy().starts_with(UNFINISHED) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Ok(lock)
    }

    /// Unpacks a file, and puts its app into the Start menu. An app that is there already stays as it is. `program` is one that
    /// calls [`help`] when it gets [`HELPER`]. This takes a while, so it belongs into a thread of its own.
    pub fn add(
        &self,
        file: &Path,
        program: &Path,
        tell: &mut dyn FnMut(Progress),
        is_stopped: &dyn Fn() -> bool,
    ) -> Result<Download, Error> {
        let install = Install {
            file,
            spot: Spot::New,
            sha256: None,
            address: None,
            instead_of: None,
            // Nothing is replaced, so nobody looks there.
            runtime: Path::new(""),
        };
        self.install(install, program, tell, is_stopped)
    }

    /// Installs a file, or has it take the place of an app, which then keeps its ID, its home and what it may do. Until the last
    /// step everything is as before, and a program that ends in the middle changes nothing. See also [`Downloads::add`].
    pub fn install(
        &self,
        wish: Install<'_>,
        program: &Path,
        tell: &mut dyn FnMut(Progress),
        is_stopped: &dyn Fn() -> bool,
    ) -> Result<Download, Error> {
        let name = wish.file.file_name().ok_or(Error::Unknown)?;
        if !wish.file.exists() {
            return Err(Error::Gone);
        }
        // Before the copy, which takes long for a film.
        if wish.sha256.is_none() {
            kind_of(wish.file).ok_or(Error::Unknown)?;
        }
        let _lock = self.lock(is_stopped)?;
        let new = tempfile::Builder::new()
            .prefix(UNFINISHED)
            .tempdir_in(&self.folder)?;
        let original = new.path().join("original").join(name);
        fs::create_dir(new.path().join("original"))?;
        // From here on, only the copy counts. The file itself can change at any moment.
        let size = fs::copy(wish.file, &original)?;
        fs::set_permissions(
            &original,
            std::os::unix::fs::PermissionsExt::from_mode(0o400),
        )?;
        let sha256 = hash(&original, is_stopped)?;
        if wish.sha256.is_some_and(|wanted| wanted != sha256) {
            return Err(Error::Changed);
        }
        let kind = kind_of(&original).ok_or(Error::Unknown)?;

        let there = match wish.spot {
            Spot::New => {
                // Even identical bytes opened from a file don't inherit the permissions of an app from a signed repository.
                let mut all = self.list().into_iter();
                all.find(|there| there.sha256 == sha256 && !self.is_debian(&there.id))
            }
            Spot::Replace(id) | Spot::Named(id) => {
                // A signed repository says which versions that one gets.
                if self.is_debian(id) || self.of(id).is_none() {
                    return Err(Error::AnotherApp);
                }
                self.find(id)
            }
        };
        if matches!(wish.spot, Spot::Replace(_)) && there.is_none() {
            return Err(Error::Gone);
        }
        if let Some(there) = there.as_ref().filter(|there| there.sha256 == sha256) {
            let noted = Download {
                // Opening the file once more doesn't take the app out of the profile.
                address: wish.address.map(String::from).or(there.address.clone()),
                instead_of: wish
                    .instead_of
                    .map(String::from)
                    .or(there.instead_of.clone()),
                ..there.clone()
            };
            if noted != *there {
                let folder = self.of(&there.id).ok_or(Error::Damaged)?;
                let text = serde_json::to_string_pretty(&noted).map_err(|_| Error::Damaged)?;
                write_whole(&folder, ABOUT, &text)?;
            }
            self.write_entry(&noted, None)?;
            return Ok(noted);
        }
        let files = new.path().join("files");
        fs::create_dir(&files)?;
        let found = helper::run(&original, &files, program, tell, is_stopped, false)?;
        let id = match wish.spot {
            Spot::New => id_of(&found.package, &sha256),
            Spot::Replace(id) | Spot::Named(id) => id.to_owned(),
        };
        if let (Spot::Replace(_), Some(there)) = (wish.spot, &there)
            && self.name_of(there) != plain_name(&found.package)
        {
            return Err(Error::AnotherApp);
        }
        // An update has kept the digits of this file, which was the first one.
        if wish.spot == Spot::New && self.find(&id).is_some() {
            return Err(Error::AnotherVersion);
        }
        let download = Download {
            id,
            kind,
            title: found.title.clone(),
            comment: found.comment.clone(),
            version: found.version.clone(),
            sha256,
            file: name.to_string_lossy().into_owned(),
            size,
            icon: None,
            added: 0,
            address: wish.address.map(String::from),
            instead_of: wish.instead_of.map(String::from),
        };
        // Also one that nobody can read any more.
        let replace = self.of(&download.id).is_some_and(|folder| folder.exists());
        // An open app may still read files of the version before.
        let _closed = replace
            .then(|| debian::closed(wish.runtime, &download.id))
            .transpose()?;
        self.publish(new, download, found, replace, is_stopped)
    }

    /// What is in a file, and which app here it would take the place of. Runs nothing of it, and needs room in `scratch` for a moment.
    pub fn look(
        &self,
        file: &Path,
        scratch: &Path,
        program: &Path,
        tell: &mut dyn FnMut(Progress),
        is_stopped: &dyn Fn() -> bool,
    ) -> Result<Look, Error> {
        let size = fs::metadata(file).map_err(|_| Error::Gone)?.len();
        // Before the hash, which takes long for a film.
        kind_of(file).ok_or(Error::Unknown)?;
        let sha256 = hash(file, is_stopped)?;
        let files = tempfile::Builder::new()
            .prefix(SCRATCH)
            .tempdir_in(scratch)?;
        let found = helper::run(file, files.path(), program, tell, is_stopped, false)?;
        let name = plain_name(&found.package);
        let same_name = self.list().into_iter().filter(|there| {
            !self.is_debian(&there.id) && (there.sha256 == sha256 || self.name_of(there) == name)
        });
        // Two of them can be here from before. The very same file counts first, then the newest.
        let installed = same_name.max_by_key(|there| (there.sha256 == sha256, there.added));
        Ok(Look {
            found,
            size,
            sha256,
            installed,
        })
    }

    /// The profile names this app now, with this address.
    pub fn is_from(&self, id: &str, address: &str) -> Result<(), Error> {
        let _lock = self.lock_soon()?;
        let mut there = self.find(id).ok_or(Error::Gone)?;
        there.address = Some(address.into());
        there.instead_of = None;
        let text = serde_json::to_string_pretty(&there).map_err(|_| Error::Damaged)?;
        write_whole(&self.of(id).ok_or(Error::Gone)?, ABOUT, &text)?;
        Ok(())
    }

    /// The name of its package, as in its ID. An update can have changed it since.
    fn name_of(&self, download: &Download) -> String {
        let found = self.of(&download.id).map(|folder| folder.join(FOUND));
        let text = found.and_then(|path| fs::read(path).ok());
        let found = text.and_then(|text| serde_json::from_slice::<Found>(&text).ok());
        plain_name(&found.unwrap_or_default().package)
    }

    /// The apps that came as a file of their own, and not from a repository.
    pub fn from_files(&self) -> Vec<Download> {
        let mut all = self.list();
        all.retain(|one| !self.is_debian(&one.id));
        all
    }

    /// Nothing is published until the app is complete. When changing versions, keep the previous folder until even the
    /// Start menu entry is in place. Neither step touches the app's home or permissions.
    fn publish(
        &self,
        new: tempfile::TempDir,
        mut download: Download,
        mut found: Found,
        replace: bool,
        is_stopped: &dyn Fn() -> bool,
    ) -> Result<Download, Error> {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        // One without an entry has none.
        found.links.get_or_insert_default();
        let folder = self.of(&download.id).ok_or(Error::Damaged)?;
        let files = new.path().join("files");
        download.icon = found.icon.as_ref().and_then(|icon| {
            // One without an ending is a PNG or an SVG all the same. The desktop goes by the ending.
            let from = entry::inside(&files, icon)?;
            let mut head = Vec::new();
            File::open(&from)
                .ok()?
                .take(8)
                .read_to_end(&mut head)
                .ok()?;
            let end = if head.starts_with(b"\x89PNG") {
                "png"
            } else {
                "svg"
            };
            let to = format!("icon.{end}");
            fs::copy(&from, new.path().join(&to)).ok()?;
            Some(folder.join(to))
        });
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        download.added = now.map_or(0, |now| now.as_secs() as i64);
        let write = |name: &str, text: Vec<u8>| fs::write(new.path().join(name), text);
        write(FOUND, serde_json::to_vec_pretty(&found).unwrap_or_default())?;
        write(
            ABOUT,
            serde_json::to_vec_pretty(&download).unwrap_or_default(),
        )?;
        if is_stopped() {
            return Err(Error::Stopped);
        }
        let exchange = || {
            renameat_with(CWD, new.path(), CWD, &folder, RenameFlags::EXCHANGE)
                .map_err(std::io::Error::from)
        };
        if replace {
            exchange()?;
        } else {
            fs::rename(new.path(), &folder)?;
        }
        if let Err(error) = self.write_entry(&download, Some(&found)) {
            if replace {
                exchange()?;
            } else {
                fs::rename(&folder, new.path())?;
            }
            return Err(error);
        }
        Ok(download)
    }

    /// Writes the entry for the Start menu, also if somebody has deleted it.
    fn write_entry(&self, download: &Download, found: Option<&Found>) -> Result<(), Error> {
        let entry = self.entry_of(download, found)?;
        let name = format!("{}.desktop", download.id);
        write_whole(&self.applications(), &name, &entry)?;
        self.write_mimeinfo_cache()
    }

    fn entry_of(&self, download: &Download, found: Option<&Found>) -> Result<String, Error> {
        let folder = self.of(&download.id).ok_or(Error::Damaged)?;
        let read: Found;
        let found = match found {
            Some(found) => found,
            None => {
                let text = fs::read(folder.join(FOUND))?;
                read = serde_json::from_slice(&text).map_err(|_| Error::Damaged)?;
                &read
            }
        };
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let files = folder.join("files");
        let mut command = Vec::new();
        if download.kind == Kind::AppImage {
            command.push("/usr/bin/env".into());
            command.push(format!("APPDIR={}", text(&files)));
            let original = folder.join("original").join(&download.file);
            command.push(format!("APPIMAGE={}", text(&original)));
            command.push(text(&files.join("AppRun")));
        }
        // Its own libraries, where the loader of another Linux would look for them by itself.
        let own = [
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/lib",
        ];
        let own: Vec<&str> = own
            .into_iter()
            .filter(|path| has_libraries(&files, path))
            .collect();
        if download.kind != Kind::AppImage && !own.is_empty() {
            command.push("/usr/bin/env".into());
            command.push(format!("LD_LIBRARY_PATH={}", own.join(":")));
        }
        command.extend(found.command.iter().cloned());
        let categories: String = found
            .categories
            .iter()
            .map(|name| format!("{name};"))
            .collect();
        let links = entry::kinds(found.links.as_deref().unwrap_or_default());
        let icon = download.icon.as_deref().map(text).unwrap_or_default();
        Ok(entry::download_desktop_file(
            &download.id,
            &download.title,
            &download.comment,
            &icon,
            &command,
            &[
                ("Categories", &categories),
                ("MimeType", &links),
                ("StartupWMClass", &found.window),
                ("Terminal", if found.terminal { "true" } else { "" }),
                ("X-Doma-Root", &text(&self.system())),
                ("X-Doma-App-Dir", &text(&folder)),
            ],
        ))
    }

    /// The `mimeinfo.cache` for all visible desktop files in `applications/`. `None` if none name any MIME type.
    fn mimeinfo_cache(&self) -> Option<String> {
        let entries = fs::read_dir(self.applications()).ok()?;
        let mut kinds: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !name.ends_with(".desktop") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            for kind in entry::mime_types(&text) {
                kinds.entry(kind).or_default().insert(name.to_owned());
            }
        }
        if kinds.is_empty() {
            return None;
        }
        let mut out = String::from("[MIME Cache]\n");
        for (kind, apps) in kinds {
            out.push_str(&kind);
            out.push('=');
            for app in apps {
                out.push_str(&app);
                out.push(';');
            }
            out.push('\n');
        }
        Some(out)
    }

    /// Whether `mimeinfo.cache` on disk differs from what the current `.desktop` files need.
    fn mimeinfo_cache_stale(&self) -> bool {
        let desired = self.mimeinfo_cache();
        let current = fs::read_to_string(self.applications().join("mimeinfo.cache")).ok();
        current != desired
    }

    /// Writes or removes `applications/mimeinfo.cache` atomically so GLib/GIO and host `xdg-open` discover custom URI schemes.
    fn write_mimeinfo_cache(&self) -> Result<(), Error> {
        let path = self.applications().join("mimeinfo.cache");
        match self.mimeinfo_cache() {
            Some(text) => {
                if fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
                    write_whole(&self.applications(), "mimeinfo.cache", &text)?;
                }
            }
            None => remove_if_there(fs::remove_file(path))?,
        }
        Ok(())
    }

    fn lock_soon(&self) -> Result<File, Error> {
        let since = std::time::Instant::now();
        let lock = self.lock(&|| since.elapsed() > PATIENCE);
        lock.map_err(|e| if e == Error::Stopped { Error::Busy } else { e })
    }

    /// What is known about an app that was unpacked before Doma kept its links.
    fn without_links(&self, download: &Download) -> Option<Found> {
        let text = fs::read(self.of(&download.id)?.join(FOUND)).ok()?;
        let found: Found = serde_json::from_slice(&text).ok()?;
        found.links.is_none().then_some(found)
    }

    /// Whether an existing `.desktop` file isn't the one that its app has now. It can be from an older Doma, which wrote the in-room `Exec=`
    /// instead of `doma-room open` + `X-Doma-Exec`. Or the power failed just after another version had taken its place.
    fn needs_room_entry(&self, download: &Download) -> bool {
        let path = self.applications().join(format!("{}.desktop", download.id));
        let Ok(text) = fs::read_to_string(path) else {
            return false;
        };
        self.entry_of(download, None)
            .is_ok_and(|entry| entry != text)
    }

    /// Lets apps from before open their own links, migrates old `.desktop` files to host-runnable `Exec=` + `X-Doma-Exec=`,
    /// and keeps `mimeinfo.cache` up to date. Says how many apps were updated. An entry that somebody has deleted stays away.
    pub fn add_links(&self) -> Result<usize, Error> {
        let list = self.list();
        let needs_entries = list
            .iter()
            .any(|one| self.without_links(one).is_some() || self.needs_room_entry(one));
        if !needs_entries && !self.mimeinfo_cache_stale() {
            return Ok(0);
        }
        let _lock = self.lock_soon()?;
        let mut done = 0;
        for download in self.list() {
            if let Some(mut found) = self.without_links(&download) {
                let folder = self.of(&download.id).ok_or(Error::Damaged)?;
                found.links = Some(entry::links_of(
                    &folder.join("files"),
                    download.kind,
                    &found,
                ));
                let entry = format!("{}.desktop", download.id);
                if self.applications().join(entry).is_file() {
                    self.write_entry(&download, Some(&found))?;
                }
                // Last, so that a crash before it only means once more.
                let text = serde_json::to_string_pretty(&found).map_err(|_| Error::Damaged)?;
                write_whole(&folder, FOUND, &text)?;
                done += 1;
            } else if self.needs_room_entry(&download) {
                self.write_entry(&download, None)?;
                done += 1;
            }
        }
        self.write_mimeinfo_cache()?;
        Ok(done)
    }

    /// Takes an app away, with the copy of its file and with the home folder of its room.
    pub fn remove(&self, id: &str) -> Result<(), Error> {
        let _lock = self.lock_soon()?;
        self.take(id)?;
        remove_room(&self.folder, id)
    }

    /// Takes an app away that the profile no longer names. Its home stays, as with every other app of the profile, because the
    /// next version of the profile can bring it back. `runtime` is as in [`Install`].
    pub fn take_out(&self, id: &str, runtime: &Path) -> Result<(), Error> {
        let _lock = self.lock_soon()?;
        // Nobody may put an app in between that isn't from the profile.
        if self.find(id).is_none_or(|there| there.address.is_none()) {
            return Ok(());
        }
        let _closed = debian::closed(runtime, id)?;
        self.take(id)
    }

    fn take(&self, id: &str) -> Result<(), Error> {
        let folder = self.of(id).ok_or(Error::Gone)?;
        remove_if_there(fs::remove_file(
            self.applications().join(format!("{id}.desktop")),
        ))?;
        self.write_mimeinfo_cache()?;
        let gone = self.folder.join(format!("{UNFINISHED}{id}"));
        remove_if_there(fs::rename(&folder, &gone))?;
        remove_if_there(fs::remove_dir_all(&gone))
    }
}

/// Removes what an app kept in its own home. `beside` is a folder in Doma's own, such as that of the downloads.
pub fn remove_room(beside: &Path, id: &str) -> Result<(), Error> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_');
    if id.is_empty() || id.starts_with('.') || !id.chars().all(is_name) {
        return Err(Error::Gone);
    }
    let room = beside.with_file_name("rooms").join(id);
    remove_if_there(fs::remove_dir_all(room))
}

/// Replaces a file in one step, so that nobody reads half of it.
pub fn write_whole(folder: &Path, name: &str, text: &str) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    let new = tempfile::NamedTempFile::new_in(folder)?;
    fs::write(new.path(), text)?;
    fs::set_permissions(
        new.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )?;
    new.persist(folder.join(name))?;
    Ok(())
}

fn has_libraries(files: &Path, folder: &str) -> bool {
    let found = fs::read_dir(files.join(folder.trim_start_matches('/')));
    let mut names = found
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name());
    names.any(|name| name.to_string_lossy().contains(".so"))
}

fn remove_if_there(done: std::io::Result<()>) -> Result<(), Error> {
    match done {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Only the name is ever cut off, and never the digits.
fn id_of(package: &str, sha256: &str) -> String {
    format!("download.{}.{}", plain_name(package), &sha256[..DIGITS])
}

/// `my-app` for `My App`. Never empty.
fn plain_name(name: &str) -> String {
    let letters = name.chars().map(|c| match c.is_ascii_alphanumeric() {
        true => c.to_ascii_lowercase(),
        false => ' ',
    });
    let words: String = letters.collect();
    let words: Vec<&str> = words.split_whitespace().collect();
    let name: String = words.join("-").chars().take(40).collect();
    match name.trim_end_matches('-') {
        "" => "app".into(),
        name => name.into(),
    }
}

fn hash(file: &Path, is_stopped: &dyn Fn() -> bool) -> Result<String, Error> {
    let mut file = File::open(file)?;
    let mut hash = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        if is_stopped() {
            return Err(Error::Stopped);
        }
        match file.read(&mut block)? {
            0 => return Ok(hex::encode(hash.finalize())),
            read => hash.update(&block[..read]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_cut_off_and_the_digits_never() {
        let sha256 = "0123456789abcdef".repeat(4);
        let digits = "0123456789abcdef".repeat(2);
        assert_eq!(
            id_of("Free Converter", &sha256),
            format!("download.free-converter.{digits}")
        );
        for name in ["x".repeat(5000), "a ".repeat(300), "ä".repeat(300)] {
            let id = id_of(&name, &sha256);
            assert!(id.len() <= "download.".len() + 40 + 1 + 32, "{id}");
            assert!(id.ends_with(&format!(".{digits}")), "{id}");
        }
    }
}
