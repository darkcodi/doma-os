//! Sharing (docs/SHARING.md, "Share"): first a review of everything that goes along, then exactly that.
//!
//! ```text
//! review(request) ──▶ Review ──▶ to_git, to_folder, to_bundle or to_single_file
//!                       │
//!                       └─ what the owner sees: setup, files, warnings, entries whose file is gone, what is missing
//! ```
//!
//! - **A list of what may go, never of what may not.** The shared `doma.toml` is written from the settings that declare
//!   the scope `system`. Files come only from entries that say `include = true` and aren't encrypted. Whatever nobody
//!   thought of stays behind.
//! - **Nothing comes from Git.** Files are read from the home folder and the profile as they are now. A public
//!   repository gets its commits from scratch, in a repository of its own, so no history can come along.
//! - **What was reviewed is what leaves.** Every export looks at everything again, and compares each file with the
//!   hash from the review while it copies it. If anything differs, it stops and leaves nothing behind.

use crate::address::Remote;
use crate::beneath::{Links, Root, Trouble};
use crate::bundle::{self, Checked, Item, NewFolder, Progress, What, is_git_folder};
use crate::limits::{Limits, size};
use crate::{Computer, Options, Snapshot, Source, git, lock, resolve_with};
use age::secrecy::{ExposeSecret, SecretString};
use doma_profile::{
    FileRule, Kind, Problems, Profile, Schema, Scope, Setup, check_folder, default_folders,
    differences, file_rule, leave_out_passwords, looks_secret,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{Dir, FileType, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io::{self, BufWriter, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// Files over 10 MB get a warning on their way to a Git host (docs/SHARING.md, "Share").
const LARGE: u64 = 10_000_000;
/// As much of a file as [`looks_secret`] looks at.
const HEAD: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Profile(#[from] Problems),
    /// Several computers and none chosen. A share is always the setup of one.
    #[error("This profile holds several computers: {}. Choose one.", .0.join(", "))]
    ChooseComputer(Vec<String>),
    /// What was reviewed isn't what is there now. The paths that differ.
    #[error("{} changed since the review. Nothing was shared. Look at the review again.", some(.0))]
    Changed(Vec<String>),
    #[error("{0}")]
    Refused(String),
    /// What the other side said is in the text, in plain words where Doma knows them.
    #[error("{0}")]
    Host(String),
    #[error("Canceled.")]
    Cancelled,
    #[error("{0}")]
    Bundle(bundle::Error),
    #[error("{path}: {error}")]
    Io { path: PathBuf, error: io::Error },
}

impl From<bundle::Error> for Error {
    fn from(error: bundle::Error) -> Error {
        match error {
            bundle::Error::Changed(path) => Error::Changed(vec![place(path.as_bytes())]),
            bundle::Error::Cancelled => Error::Cancelled,
            bundle::Error::Io { path, error } => Error::Io { path, error },
            error => Error::Bundle(error),
        }
    }
}

/// A few of many names: "a, b, c and 7 more".
fn some(names: &[String]) -> String {
    match names {
        [] => "Something".into(),
        names => at_most(3, names),
    }
}

fn at_most(most: usize, names: &[String]) -> String {
    match names.len().saturating_sub(most) {
        0 => names.join(", "),
        more => format!("{} and {more} more", names[..most].join(", ")),
    }
}

fn io_error(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Error {
    let path = path.into();
    move |error| Error::Io { path, error }
}

/// How a share is handed over. The names are those of `form` in the D-Bus request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Form {
    /// A commit in the public repository.
    Git,
    Folder,
    /// One file with everything.
    Bundle,
    /// `doma.toml` alone, for pasting into a chat. It can't carry files.
    SingleFile,
    /// Like a bundle. The image builder puts it on the drive.
    Image,
}

impl Form {
    fn carries_files(self) -> bool {
        self != Form::SingleFile
    }
    fn carries_other_files(self) -> bool {
        matches!(self, Form::Bundle | Form::Image)
    }
}

/// What to share, and where everything is.
#[derive(Debug, Clone)]
pub struct Request {
    pub form: Form,
    /// The profile repository.
    pub profile: PathBuf,
    /// `doma.toml` unless named.
    pub entry: Option<String>,
    /// The computer whose setup it is. Its name stays behind.
    pub computer: Option<String>,
    pub home: PathBuf,
    /// Doma's own state, with the key of this computer. It never goes along, not even as an other file.
    pub state: Option<PathBuf>,
    /// The pictures that came with Doma. Any other wallpaper counts as the owner's own.
    pub pictures: Option<PathBuf>,
    /// The owner's name, for the commit. Only [`Form::Git`] uses it. Without one, it is the full name in the profile.
    pub author: Option<String>,
    /// Other files, just this once: paths that start with `~/`. Only for [`Form::Bundle`] and [`Form::Image`].
    pub other_files: Vec<String>,
    /// Encrypts the other files. Required for them unless `unencrypted` is set.
    pub passphrase: Option<SecretString>,
    pub unencrypted: bool,
}

/// Something that goes along.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SharedFile {
    /// `~/test.txt` for a file from the home folder, `assets/harbor.jpg` for one from the profile.
    pub path: String,
    pub size: u64,
}

/// Something the owner should know. Nothing in here stops a share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Warning {
    /// - `looks-secret`: it usually holds keys or passwords
    /// - `elsewhere`: an entry keeps this file back, and the file goes along from another place
    /// - `own-picture`: the wallpaper isn't one of Doma's
    /// - `name`: a name goes along that says something about the owner
    /// - `history`: a Git repository without files, which is nothing but its history
    /// - `large`: over 10 MB on the way to a Git host
    /// - `too-much`: more than Doma reads from a repository
    /// - `unencrypted`: other files that everyone can read
    /// - `lock`: whoever opens this can't get one of the locked versions
    /// - `stays-behind`: it was included and still can't go along
    pub kind: String,
    pub path: Option<String>,
    /// A full sentence that doesn't repeat the path.
    pub text: String,
}

/// Everything that goes along, before it leaves the computer.
#[derive(Debug, Clone)]
pub struct Review {
    /// Stands for the exact content: another content has another ID.
    pub id: String,
    pub form: Form,
    /// The name of the setup.
    pub name: String,
    /// The setup in plain words, sensitive settings first.
    pub setup: Vec<String>,
    /// The `doma.toml` that goes along, to the letter.
    pub toml: String,
    /// All files of the share, sorted by path.
    pub files: Vec<SharedFile>,
    /// What was added just this once.
    pub other_files: Vec<SharedFile>,
    pub warnings: Vec<Warning>,
    /// Entries whose file is gone. Something else may have its content now, without the rule that was meant for it.
    pub gone: Vec<String>,
    /// What the setup needs and can't bring.
    pub missing: Vec<String>,
    request: Request,
    listing: Listing,
}

/// Where shared versions go.
#[derive(Debug, Clone)]
pub struct GitTarget {
    /// A repository of Doma's own on this computer, which holds nothing but shared versions. Created if it is missing.
    pub repository: PathBuf,
    /// The address of the public repository. `None` only makes the commit.
    pub remote: Option<String>,
    /// The SSH key for the Git host.
    pub ssh_key: Option<PathBuf>,
    /// The message of the commit. Without one, it is the name of the setup.
    pub message: Option<String>,
    pub time: SystemTime,
}

/// A version that was shared through Git.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Published {
    pub commit: String,
    pub branch: String,
    /// For **Copy Link**: opens exactly this version. `None` if nobody else can reach the repository.
    pub link: Option<String>,
    /// False if the last shared version was the same. It then has no second commit.
    pub new: bool,
}

/// Looks at everything that would go along and reads it once. Nothing leaves the computer, and nothing is written.
pub fn review(request: Request, progress: &mut Progress) -> Result<Review, Error> {
    check(&request)?;
    let mut listing = list(&request)?;
    let home = Root::open(&request.home).map_err(io_error(&request.home))?;
    let profile = Root::open(&request.profile).map_err(io_error(&request.profile))?;
    let mut warnings = std::mem::take(&mut listing.stays);

    for found in &mut listing.shared {
        let shown = place(&found.item.path);
        let head = found.read(&home, &profile, progress)?.ok_or_else(|| {
            // It was there a moment ago.
            Error::Changed(vec![shown.clone()])
        })?;
        if let Some(why) = looks_secret(&shown, &head) {
            warnings.push(Warning::new("looks-secret", Some(&shown), why));
        }
        let bytes = found.item.size();
        if request.form == Form::Git && bytes > LARGE {
            warnings.push(Warning::new(
                "large",
                Some(&shown),
                format!(
                    "It is {} in size. Every Git host has its own limits for large files.",
                    size(bytes)
                ),
            ));
        }
    }
    // Running programs change and delete their files all the time. One that is gone by now isn't worth starting over.
    let mut other = Vec::new();
    for mut found in std::mem::take(&mut listing.other) {
        if let Some(head) = found.read(&home, &profile, progress)? {
            let shown = format!("~/{}", found.item.shown());
            if request.unencrypted
                && let Some(why) = looks_secret(&shown, &head)
            {
                warnings.push(Warning::new("looks-secret", Some(&shown), why));
            }
            other.push(found);
        }
    }
    listing.other = other;
    if request.unencrypted && !listing.other.is_empty() {
        warnings.push(Warning::new(
            "unencrypted",
            None,
            "The other files aren't encrypted. Whoever gets this can read them.",
        ));
    }
    if request.form == Form::Git {
        let bytes = listing.shared.iter().map(|f| f.item.size()).sum();
        warnings.extend(too_much(listing.shared.len(), bytes));
    }
    warnings.extend(own_picture(&request, &listing));
    warnings.extend(names(&request, &listing));
    warnings.sort_by_key(|w| {
        (
            KINDS.iter().position(|kind| *kind == w.kind),
            w.path.clone(),
        )
    });
    warnings.dedup();

    let file = |shown: String, item: &Item| SharedFile {
        path: shown,
        size: item.size(),
    };
    Ok(Review {
        id: listing.id(&request)?,
        form: request.form,
        name: listing.setup.name.clone(),
        setup: in_words(&listing)?,
        toml: listing.toml.clone(),
        files: listing
            .shared
            .iter()
            .map(|f| file(place(&f.item.path), &f.item))
            .collect(),
        other_files: listing
            .other
            .iter()
            .filter(|f| f.item.what != What::Folder)
            .map(|f| file(format!("~/{}", f.item.shown()), &f.item))
            .collect(),
        warnings,
        gone: listing.gone.clone(),
        missing: missing(&request, &listing),
        request,
        listing,
    })
}

/// The most important ones first.
const KINDS: &[&str] = &[
    "looks-secret",
    "elsewhere",
    "unencrypted",
    "own-picture",
    "name",
    "history",
    "too-much",
    "large",
    "lock",
    "stays-behind",
];

impl Warning {
    fn new(kind: &str, path: Option<&str>, text: impl Into<String>) -> Warning {
        Warning {
            kind: kind.into(),
            path: path.map(Into::into),
            text: text.into(),
        }
    }
}

fn check(request: &Request) -> Result<(), Error> {
    if request.other_files.is_empty() {
        return Ok(());
    }
    if !request.form.carries_other_files() {
        return Err(Error::Refused(
            "Other files can only go along in a bundle or an image. To share them in any other form, include them in your repository.".into(),
        ));
    }
    let empty = |p: &SecretString| p.expose_secret().is_empty();
    match (&request.passphrase, request.unencrypted) {
        (Some(passphrase), false) if !empty(passphrase) => Ok(()),
        (None, true) => Ok(()),
        (Some(_), true) => Err(Error::Refused(
            "Either choose a passphrase for the other files, or leave them unencrypted.".into(),
        )),
        _ => Err(Error::Refused(
            "Choose a passphrase for the other files, or turn off their encryption.".into(),
        )),
    }
}

/// Whoever opens a repository has limits, too. Nobody should learn about them from the person who got the link.
fn too_much(files: usize, bytes: u64) -> Option<Warning> {
    let limits = Limits::default();
    let what = if files > limits.files {
        format!(
            "These are {files} files, and Doma opens no repository with more than {}.",
            limits.files
        )
    } else if bytes > limits.bytes {
        format!(
            "This is {} in size, and Doma opens no repository larger than {}.",
            size(bytes),
            size(limits.bytes)
        )
    } else {
        return None;
    };
    let text = format!("{what} Exclude a folder, or share a bundle: it can have any size.");
    Some(Warning::new("too-much", None, text))
}

/// `home/test.txt` is shown as `~/test.txt`, the way the owner knows it.
fn place(path: &[u8]) -> String {
    let shown = Item {
        path: path.strip_prefix(b"home/").unwrap_or(path).to_vec(),
        what: What::Folder,
        mode: 0,
        modified: None,
    }
    .shown();
    if path.starts_with(b"home/") {
        format!("~/{shown}")
    } else {
        shown
    }
}

// What goes along

#[derive(Debug, Clone)]
struct Listing {
    /// The shared settings, checked.
    setup: Setup,
    toml: String,
    /// Sorted by path.
    shared: Vec<Found>,
    other: Vec<Found>,
    gone: Vec<String>,
    stays: Vec<Warning>,
    /// Settings that a single file can't carry, in plain words.
    left_out: Vec<String>,
    /// Names that say something about the owner, and what they are.
    private_names: Vec<(String, &'static str)>,
    author: Option<String>,
    /// The owner's private repository, which must never get a share.
    private_repository: Option<String>,
}

#[derive(Debug, Clone)]
struct Found {
    /// The hash of a file is only known once it has been read.
    item: Item,
    from: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Origin {
    /// Written by Doma, or so small that it was read right away.
    Text(Vec<u8>),
    Home(PathBuf),
    Profile(PathBuf),
    /// A link or a folder. There is nothing to read.
    Nothing,
}

impl Found {
    fn text(path: &str, text: Vec<u8>) -> Found {
        Found {
            item: Item {
                path: path.into(),
                what: What::File {
                    size: text.len() as u64,
                    sha256: Sha256::digest(&text).into(),
                },
                mode: 0o644,
                modified: None,
            },
            from: Origin::Text(text),
        }
    }

    /// Reads the content once, notes its size and hash, and returns its beginning. `None` if the file is gone.
    fn read(
        &mut self,
        home: &Root,
        profile: &Root,
        progress: &mut Progress,
    ) -> Result<Option<Vec<u8>>, Error> {
        let Found { item, from } = self;
        let mut content = match from {
            Origin::Text(text) => return Ok(Some(text[..text.len().min(HEAD)].to_vec())),
            Origin::Nothing => return Ok(Some(Vec::new())),
            Origin::Home(_) | Origin::Profile(_) => match open(from, home, profile) {
                Ok(content) => content,
                Err(Trouble::Missing | Trouble::Leaves | Trouble::NotAFile) => return Ok(None),
                Err(Trouble::Io(error)) => {
                    return Err(Error::Io {
                        path: place(&item.path).into(),
                        error,
                    });
                }
            },
        };
        let mut head = Vec::new();
        let mut hash = Sha256::new();
        let mut size = 0;
        let mut buffer = vec![0; 256 * 1024];
        loop {
            let n = match content.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    return Err(Error::Io {
                        path: place(&item.path).into(),
                        error,
                    });
                }
            };
            hash.update(&buffer[..n]);
            size += n as u64;
            head.extend_from_slice(&buffer[..n.min(HEAD - head.len())]);
            if !progress(n as u64) {
                return Err(Error::Cancelled);
            }
        }
        item.what = What::File {
            size,
            sha256: hash.finalize().into(),
        };
        Ok(Some(head))
    }

    /// Whether both stand for the same thing, as far as that can be said without reading a file again.
    fn same(&self, other: &Found) -> bool {
        let what = match (&self.item.what, &other.item.what) {
            (What::File { size: a, .. }, What::File { size: b, .. }) => a == b,
            (a, b) => a == b,
        };
        what && self.from == other.from
            && self.item.path == other.item.path
            && self.item.mode == other.item.mode
            // The time of a folder only says that something was put into it, such as the share itself.
            && (self.item.what == What::Folder || self.item.modified == other.item.modified)
    }
}

fn open(from: &Origin, home: &Root, profile: &Root) -> Result<Box<dyn Read>, Trouble> {
    Ok(match from {
        Origin::Text(text) => Box::new(io::Cursor::new(text.clone())),
        // A link that was swapped in since the review would otherwise bring along what it points to.
        Origin::Home(path) => Box::new(home.file(path, Links::Never)?),
        Origin::Profile(path) => Box::new(profile.file(path, Links::Inside)?),
        Origin::Nothing => Box::new(io::empty()),
    })
}

impl Listing {
    fn items(&self) -> Vec<Item> {
        self.shared.iter().map(|f| f.item.clone()).collect()
    }

    fn other_items(&self) -> Vec<Item> {
        self.other.iter().map(|f| f.item.clone()).collect()
    }

    fn id(&self, request: &Request) -> Result<String, Error> {
        let everything = (
            request.form,
            self.items(),
            self.other_items(),
            request.unencrypted,
            &self.author,
        );
        let everything =
            serde_json::to_vec(&everything).map_err(|e| io_error("The review")(e.into()))?;
        Ok(format!(
            "sha256-{}",
            hex::encode(Sha256::digest(everything))
        ))
    }

    /// The paths that differ, as far as that can be said without reading the files again. `other`: also in the files that go
    /// along just this once.
    fn differences(&self, now: &Listing, other: bool) -> Vec<String> {
        fn compare(
            before: &[Found],
            now: &[Found],
            shown: impl Fn(&Item) -> String,
            differ: &mut BTreeSet<String>,
        ) {
            let by_path = |list| -> BTreeMap<Vec<u8>, &Found> {
                let list: &[Found] = list;
                list.iter().map(|f| (f.item.path.clone(), f)).collect()
            };
            let (before, now) = (by_path(before), by_path(now));
            for (path, found) in before.iter().chain(&now) {
                let same = match (before.get(path), now.get(path)) {
                    (Some(a), Some(b)) => a.same(b),
                    _ => false,
                };
                if !same {
                    differ.insert(shown(&found.item));
                }
            }
        }
        let mut differ = BTreeSet::new();
        compare(&self.shared, &now.shared, |i| place(&i.path), &mut differ);
        if other {
            compare(
                &self.other,
                &now.other,
                |i| format!("~/{}", i.shown()),
                &mut differ,
            );
        }
        if self.author != now.author {
            differ.insert("Your name".into());
        }
        differ.into_iter().collect()
    }
}

/// Finds everything that goes along, without reading any of the owner's files.
fn list(request: &Request) -> Result<Listing, Error> {
    let profile = Profile::load(&request.profile, request.entry.as_deref())?;
    let computers = profile.computers();
    let computer = match (request.computer.as_deref(), computers.as_slice()) {
        // Everything is in `doma.toml`.
        (_, []) => None,
        (Some(name), _) => Some(name),
        (None, [only]) => Some(only.as_str()),
        (None, _) => return Err(Error::ChooseComputer(computers)),
    };
    let full = profile.setup(computer)?;
    let home = Home::open(request)?;

    let mut stays = Vec::new();
    let mut gone = Vec::new();
    let mut shared = BTreeMap::new();
    // The entries that something goes along for.
    let mut entries = BTreeSet::new();
    // The entries that keep something back, and where that really is.
    let mut elsewhere = Vec::new();
    for (entry, rule) in &full.files {
        let entry = check_folder(entry).map_err(Problems::from)?;
        let path = in_home(&entry);
        let there = home.look(path);
        // What an entry keeps back, it keeps back under its own name. Behind a link, the file has another one.
        let link = match &there {
            Ok(stat) => FileType::from_raw_mode(stat.st_mode) == FileType::Symlink,
            Err(error) => *error == Errno::LOOP,
        };
        if link && !goes_along(*rule) {
            match real_place(&request.home, path) {
                Ok(Some(real)) => elsewhere.push((entry, real)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => gone.push(entry),
                // Outside of the home folder, or out of reach. Nothing goes along from there.
                Ok(None) | Err(_) => {}
            }
            continue;
        }
        match there {
            Err(Errno::NOENT | Errno::NOTDIR) => {
                gone.push(entry);
                continue;
            }
            // Its folder is only a link, and a link never brings along what is behind it.
            Err(Errno::LOOP) => {
                stays.push(Warning::new(
                    "stays-behind",
                    Some(&entry),
                    "It is reached through a link. Include it at the place where it really is.",
                ));
                continue;
            }
            _ if !goes_along(*rule) => continue,
            _ => {}
        }
        if !request.form.carries_files() {
            continue;
        }
        let before = shared.len();
        home.collect(
            path,
            &Rules::Shared {
                entry: &entry,
                rules: &full.files,
                git: request.form == Form::Git,
            },
            &mut shared,
            &mut stays,
        )?;
        if shared.len() > before {
            entries.insert(entry);
        }
    }

    for (entry, real) in elsewhere {
        if something_goes(&shared, &real) {
            let text = format!(
                "It leads to {}, and that goes along as it is. Exclude it there, too, if others shouldn't see it.",
                shown(&real)
            );
            stays.push(Warning::new("elsewhere", Some(&entry), text));
        }
    }

    let mut other = BTreeMap::new();
    for path in &request.other_files {
        let entry = check_folder(path).map_err(Problems::from)?;
        let path = in_home(&entry);
        match home.look(path) {
            Err(Errno::NOENT | Errno::NOTDIR) => {
                return Err(Error::Refused(format!("There is no {entry} to add.")));
            }
            Err(Errno::LOOP) => {
                return Err(Error::Refused(format!(
                    "{entry} is reached through a link. Add it at the place where it really is."
                )));
            }
            // All your files. What the next restart clears isn't worth taking along.
            _ if path == Path::new("") => {
                let kept = kept_places(request, &full);
                let again = full.keep.made_again();
                let again = again.iter().map(|path| in_home(path).to_owned());
                let again: BTreeSet<PathBuf> =
                    again.filter(|path| home.look(path).is_ok()).collect();
                for path in &kept {
                    home.collect(path, &Rules::Other { not: &again }, &mut other, &mut stays)?;
                }
                if !again.is_empty() {
                    let again: Vec<String> = again.iter().map(|path| shown(path)).collect();
                    let text = format!(
                        "Programs make this again, so it doesn't go along: {}.",
                        at_most(20, &again)
                    );
                    stays.push(Warning::new("stays-behind", Some("~/"), text));
                }
                let temporary = home.others(&kept)?;
                if !temporary.is_empty() {
                    let text = format!(
                        "Only what you keep goes along. This doesn't, because the next restart clears it anyway: {}.",
                        at_most(20, &temporary)
                    );
                    stays.push(Warning::new("stays-behind", Some("~/"), text));
                }
            }
            _ => {
                let all = Rules::Other {
                    not: &BTreeSet::new(),
                };
                home.collect(path, &all, &mut other, &mut stays)?;
            }
        }
    }

    let mut left_out = Vec::new();
    let (setup, toml, assets) = shared_setup(
        request,
        &profile,
        computer,
        &full,
        &entries,
        &shared,
        &mut left_out,
    )?;
    let mut shared: Vec<Found> = shared.into_values().collect();
    let sources = Root::open(&request.profile).map_err(io_error(&request.profile))?;
    for (from, to) in assets {
        shared.push(asset(&request.profile, &sources, &from, &to)?);
    }
    if request.form.carries_files() {
        if let Some(text) = lock_file(&sources)? {
            let (text, hosts) = without_sign_ins(text);
            for host in hosts {
                let need = format!("The sign-in to {host},");
                if !left_out.iter().any(|known| known.starts_with(&need)) {
                    left_out.push(format!("{need} where a locked version comes from"));
                }
            }
            // Whoever opens this would get the same error.
            if let Err(problems) = lock::Lock::parse(&text) {
                stays.extend(problems.0.into_iter().map(|p| {
                    Warning::new(
                        "lock",
                        Some(lock::FILE),
                        format!("Nobody else can open this share: {}", p.message),
                    )
                }));
            }
            shared.push(Found::text(lock::FILE, text));
        }
    } else if lock_file(&sources)?.is_some() {
        left_out.push("The exact versions of your apps".into());
    }
    shared.push(Found::text("doma.toml", toml.clone().into_bytes()));
    shared.sort_by(|a, b| a.item.path.cmp(&b.item.path));

    if !request.form.carries_files() {
        let files = full
            .files
            .values()
            .filter(|rule| goes_along(**rule))
            .count();
        if files > 0 {
            left_out.push("The files you included".into());
        }
    }
    let author = (request.form == Form::Git)
        .then(|| {
            let full_name = || full.account.as_ref().and_then(|a| a.full_name.clone());
            request
                .author
                .clone()
                .or_else(full_name)
                .and_then(|name| author(&name))
        })
        .flatten();
    Ok(Listing {
        setup,
        toml,
        shared,
        other: other.into_values().collect(),
        gone,
        stays,
        left_out,
        private_names: private_names(request, &computers, &full),
        author,
        private_repository: full.git.private.clone(),
    })
}

/// `~/a/b` as `a/b`. Only the first `~/` stands for the home folder: a folder can be called `~`, too.
fn in_home(entry: &str) -> &Path {
    Path::new(entry.strip_prefix("~/").unwrap_or(entry))
}

fn goes_along(rule: FileRule) -> bool {
    rule.include && !rule.encrypted
}

/// Where in the home folder a path leads once every link is followed. `None` if that is somewhere else.
fn real_place(home: &Path, path: &Path) -> io::Result<Option<PathBuf>> {
    let real = std::fs::canonicalize(home.join(path))?;
    let inside = real.strip_prefix(std::fs::canonicalize(home)?);
    Ok(inside.ok().map(Path::to_owned))
}

/// Whether something of the home folder goes along: the file itself, or anything in the folder.
fn something_goes(shared: &BTreeMap<Vec<u8>, Found>, path: &Path) -> bool {
    let file = [b"home/", path.as_os_str().as_bytes()].concat();
    let folder = [&file[..], b"/"].concat();
    shared.contains_key(&file)
        || shared
            .range(folder.clone()..)
            .next()
            .is_some_and(|(path, _)| path.starts_with(&folder))
}

/// Everything in the home folder that survives a restart: folders to keep, what comes along without one, included files and
/// the profile itself. Without those that are in another one anyway.
fn kept_places(request: &Request, full: &Setup) -> BTreeSet<PathBuf> {
    let (kept, along) = (full.keep.all(), full.keep.comes_along());
    let folders = kept.iter().chain(&along);
    let files = full.files.iter().filter(|(_, rule)| rule.include);
    let all: BTreeSet<PathBuf> = folders
        .chain(files.map(|(path, _)| path))
        .filter_map(|path| check_folder(path).ok())
        .map(|path| in_home(&path).to_owned())
        .chain(
            request
                .profile
                .strip_prefix(&request.home)
                .ok()
                .map(Path::to_owned),
        )
        .collect();
    let inner = |path: &PathBuf| path.ancestors().skip(1).any(|above| all.contains(above));
    all.iter().filter(|path| !inner(path)).cloned().collect()
}

/// The name as Git can store it, or `None` if nothing is left of it.
fn author(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|c| !matches!(c, '<' | '>'))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    // Git removes these from both ends, and refuses a name that has nothing else.
    name.chars().any(|c| c.is_alphanumeric()).then_some(name)
}

/// Settings that may go along, as TOML and as Doma understands it, and the assets they need: from where to where.
fn shared_setup(
    request: &Request,
    profile: &Profile,
    computer: Option<&str>,
    full: &Setup,
    entries: &BTreeSet<String>,
    shared: &BTreeMap<Vec<u8>, Found>,
    left_out: &mut Vec<String>,
) -> Result<(Setup, String, BTreeMap<String, String>), Error> {
    let mut merged = profile.merged(computer, Schema::current())?;
    let with_passwords = merged.clone();
    leave_out_passwords(&mut merged);
    left_out.extend(kept_back(&with_passwords, &merged));
    // Knows which settings somebody wrote down. In `merged`, all others have their defaults.
    let written: toml::Table =
        toml::from_str(&profile.to_single_file(computer)?).map_err(unreadable)?;
    let is_written = |key: &str| {
        let mut parts = key.split('.');
        let first = parts.next().and_then(|part| written.get(part));
        parts
            .try_fold(first, |at, part| Some(at?.get(part)))
            .flatten()
            .is_some()
    };

    let mut assets = BTreeMap::new();
    let mut settings = Vec::new();
    for entry in &Schema::current().profile {
        if entry.scope != Scope::System {
            continue;
        }
        let pointer = format!("/{}", entry.key.replace('.', "/"));
        let Some(mut value) = merged.pointer(&pointer).cloned() else {
            continue;
        };
        match (entry.key.as_str(), &mut value) {
            ("files", value) => {
                *value = entries
                    .iter()
                    .map(|entry| (entry.clone(), serde_json::json!({ "include": true })))
                    .collect::<serde_json::Map<_, _>>()
                    .into();
            }
            ("keep.folders", Json::Array(folders)) => {
                folders.retain(|folder| {
                    folder
                        .as_str()
                        .is_some_and(|folder| may_be_named(folder, &full.files, shared))
                });
            }
            (key, value) => {
                let mut needs_files = false;
                each_asset(&entry.value, value, &mut |asset| {
                    needs_files = true;
                    *asset = new_place(asset, &mut assets);
                });
                // What needs a file is never in the text of a single one, so its default has to tell.
                let counts = match needs_files {
                    true => entry.default.as_ref() != Some(&*value),
                    false => is_written(key),
                };
                if !counts {
                    continue;
                }
                if needs_files && !request.form.carries_files() {
                    left_out.push(match key {
                        "appearance.wallpaper" => "Your wallpaper".into(),
                        key => format!("The files for {key}"),
                    });
                    continue;
                }
            }
        }
        settings.push((entry.key.as_str(), value));
    }
    if !request.form.carries_files() {
        assets.clear();
    }

    let toml = in_toml(&settings);
    // What the owner reviews comes from the text itself, not from what was meant to be in it.
    let setup: Setup = toml::from_str(&toml).map_err(unreadable)?;
    Ok((setup, toml, assets))
}

/// What [`leave_out_passwords`] took out, in plain words. The owner would otherwise believe that it went along.
fn kept_back(before: &Json, after: &Json) -> Vec<String> {
    fn text<'a>(setup: &'a Json, place: &str) -> Option<&'a str> {
        setup.pointer(place).and_then(Json::as_str)
    }
    let mut kept_back = Vec::new();
    if let Some(build) = text(before, "/build")
        && text(after, "/build") != Some(build)
    {
        kept_back.push(format!(
            "The sign-in to {}, where the Doma build comes from",
            host_of(build)
        ));
    }
    if let Some(proxy) = text(before, "/network/proxy")
        && text(after, "/network/proxy").is_none()
    {
        kept_back.push(format!(
            "The proxy {}, because its address holds a password",
            host_of(proxy)
        ));
    }
    let caches = |setup: &Json| -> Vec<Json> {
        let caches = setup.pointer("/nix/caches").and_then(Json::as_array);
        caches.cloned().unwrap_or_default()
    };
    let still = caches(after);
    for cache in caches(before) {
        if !still.contains(&cache) {
            kept_back.push(format!(
                "The package cache {}, because its address holds a password",
                host_of(text(&cache, "/url").unwrap_or_default())
            ));
        }
    }
    kept_back
}

/// The host in an address that somebody signs in to. Everything up to the last @ can belong to the password.
fn host_of(address: &str) -> String {
    let host = address.rsplit('@').next().unwrap_or_default();
    plain(host.split(['/', '?', '#']).next().unwrap_or_default())
}

/// `flake.lock` names the address of a private fork once more, with the same token in it. Returns the text without, and
/// the hosts it was for.
fn without_sign_ins(text: Vec<u8>) -> (Vec<u8>, BTreeSet<String>) {
    let mut hosts = BTreeSet::new();
    // What can't be read is pointed out as such.
    let Ok(mut lock) = serde_json::from_slice::<Json>(&text) else {
        return (text, hosts);
    };
    let nodes = lock.get_mut("nodes").and_then(Json::as_object_mut);
    for node in nodes.into_iter().flat_map(|nodes| nodes.values_mut()) {
        for part in ["original", "locked"] {
            let Some(Json::String(url)) = node.get_mut(part).and_then(|part| part.get_mut("url"))
            else {
                continue;
            };
            // The same rule as for the address of a Doma build, which knows that `git@` is no secret.
            let (git, address) = match url.strip_prefix("git+") {
                Some(address) => ("git+", address),
                None => ("", url.as_str()),
            };
            let mut setup = serde_json::json!({ "build": address });
            leave_out_passwords(&mut setup);
            if let Some(without) = setup.get("build").and_then(Json::as_str)
                && without != address
            {
                hosts.insert(host_of(address));
                *url = format!("{git}{without}");
            }
        }
    }
    match serde_json::to_vec_pretty(&lock) {
        // Whatever holds no password stays as it is, to the letter.
        Ok(mut changed) if !hosts.is_empty() => {
            changed.push(b'\n');
            (changed, hosts)
        }
        _ => (text, hosts),
    }
}

fn unreadable(error: toml::de::Error) -> Error {
    Error::Refused(format!(
        "The shared doma.toml can't be read back, so nothing was shared. This is a mistake in Doma: {error}"
    ))
}

/// A share names a folder to keep only if every Doma starts with it, if it is a hidden one where apps store their data,
/// or if it is included without encryption (docs/PROFILES.md, "Rules for folders and names").
fn may_be_named(
    folder: &str,
    rules: &BTreeMap<String, FileRule>,
    shared: &BTreeMap<Vec<u8>, Found>,
) -> bool {
    if default_folders().iter().any(|f| f == folder) {
        return true;
    }
    match file_rule(rules, folder) {
        // Only if something from it goes along. Its name is then in the share anyway.
        Some((_, rule)) if goes_along(rule) => something_goes(shared, in_home(folder)),
        // The owner said that this one is nobody's business.
        Some(_) => false,
        None => folder.starts_with("~/."),
    }
}

/// Calls `f` with every file of the profile that a setting names.
fn each_asset(kind: &Kind, value: &mut Json, f: &mut dyn FnMut(&mut String)) {
    match (kind, value) {
        (Kind::Text { format }, Json::String(text)) if format.names_file(text) => f(text),
        (Kind::List { of, .. }, Json::Array(items)) => {
            items.iter_mut().for_each(|item| each_asset(of, item, f));
        }
        (Kind::Map { of, .. }, Json::Object(items)) => {
            items.values_mut().for_each(|item| each_asset(of, item, f));
        }
        (Kind::Table { fields, .. }, Json::Object(items)) => {
            for field in fields {
                if let Some(item) = items.get_mut(&field.key) {
                    each_asset(&field.value, item, f);
                }
            }
        }
        _ => {}
    }
}

/// `hosts/thinkpad/assets/harbor.jpg` becomes `assets/harbor.jpg`, because the computer's name stays behind.
fn new_place(asset: &str, assets: &mut BTreeMap<String, String>) -> String {
    if let Some(there) = assets.get(asset) {
        return there.clone();
    }
    let name = asset.rsplit('/').next().unwrap_or(asset);
    let name = match git_refuses(name.as_bytes()) {
        true => "file",
        false => name,
    };
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    };
    let mut there = format!("assets/{name}");
    let mut number = 1;
    while assets.values().any(|taken| *taken == there) {
        number += 1;
        there = format!("assets/{stem}-{number}{extension}");
    }
    assets.insert(asset.into(), there.clone());
    there
}

fn asset(profile: &Path, sources: &Root, from: &str, to: &str) -> Result<Found, Error> {
    let file = sources
        .file(from, Links::Inside)
        .map_err(|e| io_error(from)(e.into()))?;
    // Where it really is: a link in assets/ could lead to any other place in the profile.
    let real = |path: &Path| std::fs::canonicalize(path).map_err(io_error(from));
    let (root, place) = (real(profile)?, real(&profile.join(from))?);
    let place = place.strip_prefix(&root).unwrap_or(&place);
    let names: Vec<&[u8]> = place.iter().map(OsStr::as_bytes).collect();
    let stays = match names.as_slice() {
        [b"secrets", ..] | [b"hosts", _, b"secrets", ..] => true,
        [b"hosts", _, b"hardware.toml"] => true,
        names => names.iter().any(|name| is_git_folder(name)),
    };
    if stays {
        return Err(Error::Refused(format!(
            "{from} is in a part of your profile that is never shared. Copy it to assets/ and use it from there."
        )));
    }
    let metadata = file.metadata().map_err(io_error(from))?;
    Ok(Found {
        item: Item {
            path: to.into(),
            what: What::File {
                size: metadata.len(),
                sha256: [0; 32],
            },
            mode: 0o644,
            modified: None,
        },
        from: Origin::Profile(from.into()),
    })
}

fn lock_file(sources: &Root) -> Result<Option<Vec<u8>>, Error> {
    let file = match sources.file(lock::FILE, Links::Never) {
        Ok(file) => file,
        Err(Trouble::Missing) => return Ok(None),
        Err(error) => return Err(io_error(lock::FILE)(error.into())),
    };
    let limit = Limits::default().text;
    let mut text = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut text)
        .map_err(io_error(lock::FILE))?;
    if text.len() as u64 > limit {
        return Err(Error::Refused(format!(
            "{} is larger than {}, so nobody could open the share.",
            lock::FILE,
            size(limit)
        )));
    }
    Ok(Some(text))
}

/// Writes settings the way people write them: single ones first, then sections, then tables that can repeat, and lists
/// with one entry per line.
fn in_toml(settings: &[(&str, Json)]) -> String {
    let mut top = String::new();
    let mut sections: Vec<(&str, String)> = Vec::new();
    let mut repeated = String::new();
    for (key, value) in settings {
        let (section, key) = match key.rsplit_once('.') {
            Some((section, key)) => (section, key),
            None => ("", *key),
        };
        let mut line =
            |section, line: String| match sections.iter_mut().find(|(s, _)| *s == section) {
                Some((_, lines)) => *lines += &line,
                None => sections.push((section, line)),
            };
        match value {
            Json::Array(items) if items.is_empty() => {}
            Json::Object(items) if items.is_empty() => {}
            // `[[shortcut]]`
            Json::Array(items) if section.is_empty() && items.iter().all(Json::is_object) => {
                for item in items {
                    repeated += &format!("\n[[{key}]]\n");
                    for (key, value) in item.as_object().into_iter().flatten() {
                        repeated += &format!("{} = {}\n", toml_key(key), toml_value(value));
                    }
                }
            }
            Json::Array(items) => {
                let items: String = items
                    .iter()
                    .map(|item| format!("  {},\n", toml_value(item)))
                    .collect();
                line(section, format!("{key} = [\n{items}]\n"));
            }
            // `[files]`
            Json::Object(items) if section.is_empty() => {
                for (name, value) in items {
                    line(key, format!("{} = {}\n", toml_key(name), toml_value(value)));
                }
            }
            value if section.is_empty() => top += &format!("{key} = {}\n", toml_value(value)),
            value => line(section, format!("{key} = {}\n", toml_value(value))),
        }
    }
    for (name, lines) in sections {
        top += &format!("\n[{name}]\n{lines}");
    }
    top + &repeated
}

fn toml_key(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if bare { key.into() } else { toml_text(key) }
}

/// A basic string on a single line, whatever is in it.
fn toml_text(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\t' => out += "\\t",
            c if c.is_control() => out += &format!("\\u{:04X}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

fn toml_value(value: &Json) -> String {
    match value {
        Json::String(text) => toml_text(text),
        Json::Array(items) => {
            let items: Vec<String> = items.iter().map(toml_value).collect();
            format!("[{}]", items.join(", "))
        }
        Json::Object(items) => {
            let items: Vec<String> = items
                .iter()
                .map(|(key, value)| format!("{} = {}", toml_key(key), toml_value(value)))
                .collect();
            format!("{{ {} }}", items.join(", "))
        }
        // Numbers and switches look the same in both.
        value => value.to_string(),
    }
}

// The home folder

/// Reads the home folder without ever following a link.
struct Home {
    folder: OwnedFd,
    root: Root,
    /// Folders of Doma's own, told apart by what they are and not by their names: a kept folder can be reached under
    /// two of them.
    doma: Vec<Own>,
}

struct Own {
    id: (u64, u64),
    why: &'static str,
    /// The profile repository. The owner can add it as an other file, for a move to a new computer.
    movable: bool,
}

/// Which files of a folder count.
enum Rules<'a> {
    /// The ones that this entry decides about.
    Shared {
        entry: &'a str,
        rules: &'a BTreeMap<String, FileRule>,
        git: bool,
    },
    /// All of them, as they are, but not in these places.
    Other { not: &'a BTreeSet<PathBuf> },
}

const TOO_LONG: &str = "Its path is too long to be written anywhere else.";

/// What Doma calls something that it is still writing, such as the bundle or image that this share becomes.
const UNFINISHED: &[u8] = b".doma-";

impl Home {
    fn open(request: &Request) -> Result<Home, Error> {
        let folder = rustix::fs::open(
            &request.home,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| io_error(&request.home)(e.into()))?;
        let mut doma = Vec::new();
        let mut own = |path: &Path, why, movable| match std::fs::metadata(path) {
            Ok(there) => {
                doma.push(Own {
                    id: (there.dev(), there.ino()),
                    why,
                    movable,
                });
                Ok(())
            }
            // What isn't there can't go along by accident.
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_error(path)(e)),
        };
        own(
            &request.profile,
            "This is your profile repository, with your secrets, your computers and your history. What others may see of it is in the share already.",
            true,
        )?;
        if let Some(state) = &request.state {
            own(
                state,
                "This folder holds the key of this computer, which belongs to no other.",
                false,
            )?;
        }
        Ok(Home {
            folder,
            root: Root::open(&request.home).map_err(io_error(&request.home))?,
            doma,
        })
    }

    /// A handle for whatever is at a path, links included.
    fn handle(&self, path: &Path, flags: OFlags) -> rustix::io::Result<OwnedFd> {
        let path = if path == Path::new("") {
            Path::new(".")
        } else {
            path
        };
        loop {
            let handle = rustix::fs::openat2(
                &self.folder,
                path,
                flags | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
            );
            // The kernel asks to try again if something was renamed while it looked.
            if !matches!(handle, Err(Errno::AGAIN | Errno::INTR)) {
                return handle;
            }
        }
    }

    fn look(&self, path: &Path) -> rustix::io::Result<rustix::fs::Stat> {
        rustix::fs::fstat(self.handle(path, OFlags::PATH)?)
    }

    fn own(&self, stat: &rustix::fs::Stat) -> Option<&Own> {
        let id = (stat.st_dev, stat.st_ino);
        self.doma.iter().find(|own| own.id == id)
    }

    /// The names in a folder. Any of them can be gone by the time somebody looks.
    fn names(&self, path: &Path) -> rustix::io::Result<BTreeSet<Vec<u8>>> {
        let folder = self.handle(path, OFlags::RDONLY | OFlags::DIRECTORY)?;
        let mut names = BTreeSet::new();
        for entry in Dir::new(folder)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                names.insert(name.to_vec());
            }
        }
        Ok(names)
    }

    /// What is beside these places and in none of them, named by the topmost folder.
    fn others(&self, places: &BTreeSet<PathBuf>) -> Result<Vec<String>, Error> {
        let above: BTreeSet<&Path> = places
            .iter()
            .flat_map(|place| place.ancestors().skip(1))
            .collect();
        let mut others = Vec::new();
        for folder in &above {
            let names = match self.names(folder) {
                Ok(names) => names,
                // Nothing goes along from there, and nothing could.
                Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP | Errno::ACCESS) => continue,
                Err(e) => return Err(io_error(shown(folder))(e.into())),
            };
            let paths = names.iter().map(|n| folder.join(OsStr::from_bytes(n)));
            others.extend(
                paths
                    .filter(|path| !places.contains(path) && !above.contains(&**path))
                    .map(|path| shown(&path)),
            );
        }
        Ok(others)
    }

    /// Adds a file, or everything in a folder.
    fn collect(
        &self,
        start: &Path,
        rules: &Rules,
        into: &mut BTreeMap<Vec<u8>, Found>,
        stays: &mut Vec<Warning>,
    ) -> Result<(), Error> {
        let own = |own: &Own| match rules {
            Rules::Shared { .. } => true,
            Rules::Other { .. } => !own.movable,
        };
        for place in start.ancestors() {
            if let Ok(stat) = self.look(place)
                && let Some(found) = self.own(&stat).filter(|o| own(o))
            {
                stays.push(Warning::new("stays-behind", Some(&shown(start)), found.why));
                return Ok(());
            }
        }
        if let Rules::Shared { .. } = rules
            && start.iter().any(|name| is_git_folder(name.as_bytes()))
        {
            stays.push(Warning::new(
                "stays-behind",
                Some(&shown(start)),
                "This is the history of a Git repository, and history is never shared.",
            ));
            return Ok(());
        }
        let mut todo = vec![start.to_owned()];
        while let Some(path) = todo.pop() {
            let mut stay = |why: String| {
                stays.push(Warning::new("stays-behind", Some(&shown(&path)), why));
            };
            if let Rules::Shared { entry, rules, git } = rules {
                if !decides(entry, rules, &path) {
                    // No entry can bring Doma's own folders along. If none keeps them out either, the owner may expect
                    // them.
                    if !rules.contains_key(&shown(&path))
                        && let Ok(stat) = self.look(&path)
                        && let Some(found) = self.own(&stat)
                    {
                        stay(found.why.into());
                    }
                    continue;
                }
                let name = path.file_name().unwrap_or_default().as_bytes();
                if is_git_folder(name) {
                    continue;
                }
                if *git && path.iter().any(|name| git_refuses(name.as_bytes())) {
                    stay(
                        "Git can't store anything with this name. Rename it, or share a bundle."
                            .into(),
                    );
                    continue;
                }
            }
            let handle = match self.handle(&path, OFlags::PATH) {
                Ok(handle) => handle,
                // Deleted a moment ago.
                Err(Errno::NOENT | Errno::NOTDIR) => continue,
                Err(Errno::NAMETOOLONG) => {
                    stay(TOO_LONG.into());
                    continue;
                }
                Err(Errno::ACCESS) => {
                    stay(
                        "Doma may not read it. Change its permissions if it should go along."
                            .into(),
                    );
                    continue;
                }
                Err(Errno::LOOP) => {
                    stay("It is reached through a link, and a link brings nothing along from behind it.".into());
                    continue;
                }
                Err(e) => return Err(io_error(shown(&path))(e.into())),
            };
            let failed = |e: Errno| io_error(shown(&path))(e.into());
            let stat = rustix::fs::fstat(&handle).map_err(failed)?;
            if let Some(found) = self.own(&stat).filter(|o| own(o)) {
                stay(found.why.into());
                continue;
            }
            let bytes = path.as_os_str().as_bytes();
            let (to, mode, modified) = match rules {
                // As in Git: a file can be run or it can't, and nothing else is worth telling.
                Rules::Shared { .. } => (
                    [b"home/", bytes].concat(),
                    if stat.st_mode & 0o100 != 0 {
                        0o755
                    } else {
                        0o644
                    },
                    None,
                ),
                Rules::Other { .. } => (
                    bytes.to_vec(),
                    stat.st_mode & 0o777,
                    Some(stat.st_mtime as i64),
                ),
            };
            if to.len() > bundle::LONGEST_PATH {
                stay(TOO_LONG.into());
                continue;
            }
            let mut add = |what, mode, from| {
                let item = Item {
                    path: to.clone(),
                    what,
                    mode,
                    modified,
                };
                into.insert(to.clone(), Found { item, from });
            };
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::RegularFile => {
                    match self.root.file(&path, Links::Never) {
                        Ok(_) => {
                            let what = What::File {
                                size: stat.st_size as u64,
                                sha256: [0; 32],
                            };
                            add(what, mode, Origin::Home(path.clone()));
                        }
                        Err(Trouble::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied => {
                            stay("Doma may not read it. Change its permissions if it should go along.".into());
                        }
                        Err(Trouble::Io(e)) => return Err(io_error(shown(&path))(e)),
                        // Replaced a moment ago. The export notices if that goes on.
                        Err(_) => {}
                    }
                }
                FileType::Symlink => {
                    let target = rustix::fs::readlinkat(&handle, "", Vec::new()).map_err(failed)?;
                    let what = What::Link {
                        target: target.into_bytes(),
                    };
                    add(what, 0o777, Origin::Nothing);
                }
                FileType::Directory => {
                    let names = match self.names(&path) {
                        Ok(names) => names,
                        Err(Errno::ACCESS) => {
                            stay("Doma may not look into it. Change its permissions if it should go along.".into());
                            continue;
                        }
                        Err(Errno::NOENT | Errno::NOTDIR) => continue,
                        Err(e) => return Err(failed(e)),
                    };
                    match rules {
                        Rules::Shared { .. } => {
                            let bare = [&b"HEAD"[..], b"objects", b"refs"];
                            if bare.iter().all(|name| names.contains(*name)) {
                                stays.push(Warning::new(
                                    "history",
                                    Some(&shown(&path)),
                                    "This is a Git repository without a working folder. Its whole history goes along.",
                                ));
                            }
                        }
                        Rules::Other { .. } if !bytes.is_empty() => {
                            add(What::Folder, mode, Origin::Nothing)
                        }
                        Rules::Other { .. } => {}
                    }
                    let names = names.iter().rev().filter(|n| !n.starts_with(UNFINISHED));
                    let inside = names.map(|n| path.join(OsStr::from_bytes(n)));
                    todo.extend(inside.filter(|path| match rules {
                        Rules::Other { not } => !not.contains(path),
                        Rules::Shared { .. } => true,
                    }));
                }
                _ => {
                    // Programs leave sockets lying around everywhere. In a copy of a whole home folder, that is noise.
                    if matches!(rules, Rules::Shared { .. }) {
                        stay("It is a connection to a program or device, not a file.".into());
                    }
                }
            }
        }
        Ok(())
    }
}

fn shown(path: &Path) -> String {
    place(&[b"home/", path.as_os_str().as_bytes()].concat())
}

/// Whether this entry is the closest one for a path in the home folder.
fn decides(entry: &str, rules: &BTreeMap<String, FileRule>, path: &Path) -> bool {
    // A name that isn't text can't have an entry of its own, so its folder decides.
    path.ancestors()
        .find_map(Path::to_str)
        .and_then(|path| file_rule(rules, &format!("~/{path}")))
        .is_some_and(|(from, rule)| {
            goes_along(rule) && check_folder(&from).is_ok_and(|f| f == entry)
        })
}

/// Names that Git takes for its own folder on some system, and therefore refuses on all of them. The host would turn
/// down the whole share.
fn git_refuses(name: &[u8]) -> bool {
    // macOS ignores these characters in names.
    let plain: String = String::from_utf8_lossy(name)
        .chars()
        .filter(|c| {
            !matches!(c,
                '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}')
        })
        .collect::<String>()
        .to_ascii_lowercase();
    // Windows ignores dots and spaces at the end, and everything after a colon.
    let plain = plain.split(':').next().unwrap_or_default();
    let plain = plain.trim_end_matches(['.', ' ']);
    plain == ".git" || plain == "git~1"
}

// The review

/// The setup in plain words, taken from the text that goes along. Whatever has no words of its own is quoted.
fn in_words(listing: &Listing) -> Result<Vec<String>, Error> {
    let nothing = serde_json::json!({
        "schema": listing.setup.schema,
        "name": "",
        "build": "",
    });
    let internal = |e: serde_json::Error| io_error("The review")(e.into());
    let nothing: Setup = serde_json::from_value(nothing).map_err(internal)?;
    let said = differences(&nothing, &listing.setup);

    // Files are listed one by one.
    let mut words: Vec<String> = said
        .iter()
        .filter(|d| !d.key.starts_with("files."))
        .map(|d| d.text.clone())
        .collect();
    let table: toml::Table = toml::from_str(&listing.toml).map_err(unreadable)?;
    let mut leaves = Vec::new();
    for (key, value) in &table {
        match value {
            toml::Value::Table(inner) if key != "files" => {
                leaves.extend(inner.iter().map(|(k, v)| (format!("{key}.{k}"), v)));
            }
            value => leaves.push((key.clone(), value)),
        }
    }
    for (key, value) in leaves {
        let known = ["schema", "files"].contains(&key.as_str())
            || said.iter().any(|d| {
                let rest = d.key.strip_prefix(&key);
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            });
        if !known {
            words.push(format!("{key}: {}", plain(&value.to_string())));
        }
    }
    if let Some(author) = &listing.author {
        words.push(format!("Your name on the commit: {}", plain(author)));
    }
    Ok(words)
}

/// Nothing in a review may pretend to be something else.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

fn own_picture(request: &Request, listing: &Listing) -> Option<Warning> {
    let wallpaper = &listing.setup.appearance.wallpaper.as_ref()?.file;
    let found = listing
        .shared
        .iter()
        .find(|f| f.item.path == wallpaper.as_bytes())?;
    if comes_with_doma(request.pictures.as_deref(), &found.item) {
        return None;
    }
    Some(Warning::new(
        "own-picture",
        Some(wallpaper),
        "This wallpaper is a picture of your own. Whoever gets the share can see it and keep it.",
    ))
}

fn comes_with_doma(pictures: Option<&Path>, item: &Item) -> bool {
    let What::File { size, sha256 } = &item.what else {
        return false;
    };
    let Some(pictures) = pictures else {
        return false;
    };
    // If they can't be read, nothing is known to be Doma's, and a warning too many does no harm.
    walkdir::WalkDir::new(pictures)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| {
            std::fs::metadata(entry.path()).is_ok_and(|m| m.is_file() && m.len() == *size)
        })
        .any(|entry| hash_of(entry.path()).is_ok_and(|hash| hash == *sha256))
}

fn hash_of(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(hash.finalize().into()),
            Ok(n) => hash.update(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Names that say something about the owner.
fn private_names(
    request: &Request,
    computers: &[String],
    full: &Setup,
) -> Vec<(String, &'static str)> {
    let mut names: Vec<(String, &'static str)> = Vec::new();
    let mut add = |name: Option<&str>, what| {
        if let Some(name) = name
            && !name.is_empty()
            && !names.iter().any(|(known, _)| known == name)
        {
            names.push((name.into(), what));
        }
    };
    add(
        full.account.as_ref().map(|a| a.name.as_str()),
        "the name of your account",
    );
    add(
        request.home.file_name().and_then(OsStr::to_str),
        "the name of your home folder",
    );
    for computer in computers.iter().chain(&request.computer) {
        add(Some(computer), "the name of one of your computers");
    }
    names
}

/// Looks for the owner's names in everything that goes along and that the owner wrote or named.
fn names(request: &Request, listing: &Listing) -> Vec<Warning> {
    // What a link says is a name, too, and it goes along whether or not its target does.
    let goes = |path: &[u8]| {
        let folder = [path, b"/"].concat();
        let first_from = |start: &[u8]| {
            let at = listing.shared.partition_point(|f| f.item.path[..] < *start);
            listing.shared.get(at).map(|f| &f.item.path[..])
        };
        first_from(path) == Some(path)
            || first_from(&folder).is_some_and(|p| p.starts_with(&folder))
    };
    let leads_out = |link: &Item, target: &[u8]| {
        !leads_to(request, &link.path, target).is_some_and(|path| goes(&path))
    };

    let mut links = Vec::new();
    let mut warnings = BTreeMap::new();
    let mut look = |path: String, text: &str, subject: &str| {
        for (name, what) in &listing.private_names {
            if holds_word(text, name) {
                let text = format!("{subject} contains “{}”, {what}.", plain(name));
                let warning = Warning::new("name", Some(&path), text.clone());
                warnings.insert((path.clone(), text), warning);
            }
        }
    };
    let setup = &listing.setup;
    let doma = || "doma.toml".to_owned();
    look(doma(), &setup.name, "The name of the setup");
    look(doma(), &setup.build, "The address of the Doma build");
    let commands = setup.shortcuts.iter().filter_map(|s| s.run.as_ref());
    for run in commands.chain(setup.startup.iter().filter_map(|s| s.run.as_ref())) {
        look(doma(), run, &format!("The command “{}”", plain(run)));
    }
    let network = &setup.network;
    for server in network.proxy.iter().chain(&network.dns) {
        look(
            doma(),
            server,
            &format!("The address \"{}\"", plain(server)),
        );
    }
    for cache in &setup.nix.caches {
        // A key begins with the name of the computer that signs with it.
        let subject = format!("The package cache \"{}\"", plain(&cache.url));
        look(doma(), &format!("{} {}", cache.url, cache.key), &subject);
    }
    for folder in &setup.keep.folders {
        // Included ones follow with their files.
        if file_rule(&setup.files, folder).is_none() {
            look(
                doma(),
                folder,
                &format!("The folder to keep \"{}\"", plain(folder)),
            );
        }
    }
    for found in &listing.shared {
        // A folder is named once, and not again for each file in it.
        let path = &found.item.path;
        let ends = path
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'/')
            .map(|(at, _)| at);
        let mut start = 0;
        for end in ends.chain([path.len()]) {
            let name = String::from_utf8_lossy(&path[start..end]);
            look(place(&path[..end]), &name, "Its name");
            start = end + 1;
        }
        if let What::Link { target } = &found.item.what {
            let shown = plain(&String::from_utf8_lossy(target));
            if leads_out(&found.item, target) {
                links.push(Warning::new(
                    "name",
                    Some(&place(path)),
                    format!("This is a link to {shown}, which doesn't go along. Its name does."),
                ));
            } else {
                look(place(path), &shown, "Where it leads to");
            }
        }
        if let Origin::Text(text) = &found.from
            && path == lock::FILE.as_bytes()
        {
            look(lock::FILE.into(), &String::from_utf8_lossy(text), "It");
        }
    }
    warnings.into_values().chain(links).collect()
}

/// Where in the share a link leads, or `None` if it leads out of it.
fn leads_to(request: &Request, link: &[u8], target: &[u8]) -> Option<Vec<u8>> {
    let target = Path::new(OsStr::from_bytes(target));
    let path = match target.strip_prefix(&request.home) {
        Ok(inside) => Path::new("home").join(inside),
        Err(_) if target.is_absolute() => return None,
        Err(_) => Path::new(OsStr::from_bytes(link)).parent()?.join(target),
    };
    let path = crate::beneath::inside(&path)?;
    Some(path.as_os_str().as_bytes().to_vec())
}

/// Whether a text contains a whole word. `ada` isn't in `Canada`.
fn holds_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        ![before, after]
            .iter()
            .flatten()
            .any(|c| c.is_alphanumeric())
    })
}

/// What any computer needs for this setup and nobody can send along. Also for a setup from someone else.
pub fn needs(setup: &Setup) -> Vec<String> {
    /// Services that do nothing without something that isn't in a profile.
    const NEEDS: &[(&str, &str)] = &[("tailscale", "A sign-in to Tailscale")];
    NEEDS
        .iter()
        .filter(|(service, _)| setup.services.get(*service) == Some(&true))
        .map(|(_, need)| (*need).into())
        .collect()
}

/// What the setup needs and can't bring.
fn missing(request: &Request, listing: &Listing) -> Vec<String> {
    let setup = &listing.setup;
    let mut missing = needs(setup);
    if matches!(Remote::parse(&setup.build), Ok(Remote::Folder(_))) {
        missing.push(format!(
            "The Doma build, because {} is a folder on this computer",
            plain(&setup.build)
        ));
    }
    let runs = setup.shortcuts.iter().map(|s| (s.keys.as_str(), &s.run));
    let runs = runs.chain(setup.startup.iter().map(|s| ("Sign-in", &s.run)));
    for (when, run) in runs {
        for path in run.iter().flat_map(|run| own_files(run, &request.home)) {
            let shared = [b"home/", path.as_os_str().as_bytes()].concat();
            let goes = listing.shared.iter().any(|f| f.item.path == shared);
            // Only what exists: the rest of a command can look like a path, too.
            if !goes && request.home.join(&path).exists() {
                missing.push(format!(
                    "{}, which {} runs",
                    shown(&path),
                    when.replace('+', " + ")
                ));
            }
        }
    }
    missing.extend(listing.left_out.iter().cloned());
    let mut seen = BTreeSet::new();
    missing.retain(|need| seen.insert(need.clone()));
    missing
}

/// Files in the home folder that a command names.
fn own_files(command: &str, home: &Path) -> Vec<PathBuf> {
    let home = home.to_string_lossy();
    command
        .split(|c: char| c.is_whitespace() || "\"';|&()<>=".contains(c))
        .filter_map(|word| {
            ["~", "$HOME", "${HOME}", &*home]
                .iter()
                .find_map(|start| word.strip_prefix(start)?.strip_prefix('/'))
        })
        .filter_map(|path| crate::beneath::inside(Path::new(path)))
        .filter(|path| path != Path::new(""))
        .collect()
}

// Exports

impl Review {
    /// The size of all files together.
    pub fn size(&self) -> u64 {
        let files = self.files.iter().chain(&self.other_files);
        files.map(|f| f.size).sum()
    }

    /// Freezes the setup of this share, the way everyone who opens it will: with the same ID. The files from the home
    /// folder aren't part of a snapshot. Waits for the network if the Doma build is there.
    pub fn snapshot(&self, store: &Path, options: &Options) -> Result<Snapshot, Error> {
        self.check_unchanged()?;
        let sources = self.sources()?;
        let folder = tempfile::tempdir().map_err(io_error("A temporary folder"))?;
        let path = folder.path().join("share");
        let mut new = NewFolder::shared(&path)?;
        let files = self.listing.shared.iter();
        for found in files.filter(|f| !f.item.path.starts_with(b"home/")) {
            new.put(
                &found.item,
                sources.open(found)?,
                &mut |_| true,
                bundle::Error::Changed,
            )?;
        }
        new.finish()?;
        let options = Options {
            computer: Computer::Common,
            along: Some(false),
            ..options.clone()
        };
        let snapshot = resolve_with(&Source::Folder { path, entry: None }, store, &options)
            .map_err(|e| Error::Refused(e.to_string()))?;
        Ok(Snapshot {
            // The copy is gone in a moment.
            source: Source::Folder {
                path: self.request.profile.clone(),
                entry: self.request.entry.clone(),
            },
            ..snapshot
        })
    }

    /// Whether anything is different from what was reviewed. Compares everything but the content of files, which
    /// every export compares with its hash while it copies.
    pub fn check_unchanged(&self) -> Result<(), Error> {
        self.now().map(|_| ())
    }

    /// What there is now, if it is what was reviewed. Only a whole home folder may differ, see [`Review::other_now`].
    fn now(&self) -> Result<Listing, Error> {
        let now = list(&self.request)?;
        let differ = self.listing.differences(&now, !self.takes_home());
        if differ.is_empty() {
            Ok(now)
        } else {
            Err(Error::Changed(differ))
        }
    }

    /// Whether the owner added all their files.
    fn takes_home(&self) -> bool {
        let mut other = self.request.other_files.iter();
        other.any(|path| check_folder(path).is_ok_and(|path| path == "~/"))
    }

    /// The other files with their hashes. Those of a whole home folder go along as they are now: programs write there all the
    /// time, and an image takes an hour to build, so it would never be what it was in the review.
    fn other_now(
        &self,
        now: Vec<Found>,
        sources: &Sources,
        progress: &mut Progress,
    ) -> Result<Vec<Found>, Error> {
        let known = &self.listing.other;
        if !self.takes_home() {
            return Ok(known.clone());
        }
        let mut other = Vec::with_capacity(now.len());
        for mut found in now {
            let at = known.binary_search_by(|f| f.item.path.cmp(&found.item.path));
            match at {
                Ok(at) if known[at].same(&found) => other.push(known[at].clone()),
                _ => {
                    let mut go_on = |_| progress(0);
                    let head = found.read(&sources.home, &sources.profile, &mut go_on)?;
                    other.extend(head.map(|_| found));
                }
            }
        }
        Ok(other)
    }

    fn begin(&self, forms: &[Form]) -> Result<(Sources, Listing), Error> {
        if !forms.contains(&self.form) {
            return Err(Error::Refused(
                "This was reviewed for another way of sharing. Look at the review again.".into(),
            ));
        }
        let now = self.now()?;
        Ok((self.sources()?, now))
    }

    fn sources(&self) -> Result<Sources, Error> {
        Ok(Sources {
            home: Root::open(&self.request.home).map_err(io_error(&self.request.home))?,
            profile: Root::open(&self.request.profile).map_err(io_error(&self.request.profile))?,
        })
    }

    /// Writes the share as a folder. `folder` must not exist or be empty.
    pub fn to_folder(&self, folder: &Path, progress: &mut Progress) -> Result<(), Error> {
        let (sources, _) = self.begin(&[Form::Folder])?;
        let mut new = NewFolder::shared(folder)?;
        for found in &self.listing.shared {
            let content = sources.open(found)?;
            new.put(&found.item, content, progress, bundle::Error::Changed)?;
        }
        Ok(new.finish()?)
    }

    /// Writes the share, and other files if there are any, into a single file that must not exist yet.
    pub fn to_bundle(&self, file: &Path, progress: &mut Progress) -> Result<(), Error> {
        let (sources, now) = self.begin(&[Form::Bundle, Form::Image])?;
        let others = self.other_now(now.other, &sources, progress)?;
        // Other files can be keys. If nothing protects them, at least the permissions do.
        let private = self.request.unencrypted && !others.is_empty();
        let mut out = new_file(file, if private { 0o600 } else { 0o666 })?;
        let items = self.listing.items();
        let other: Vec<Item> = others.iter().map(|f| f.item.clone()).collect();
        let open_from = |list: &[Found], item: &Item| {
            let at = list.binary_search_by(|f| f.item.path.cmp(&item.path));
            match at {
                Ok(at) => sources.open(&list[at]),
                Err(_) => Err(bundle::Error::Changed(item.shown())),
            }
        };
        let mut open_other = |item: &Item| open_from(&others, item);
        let extra = (!other.is_empty()).then(|| bundle::Extra {
            items: &other,
            open: &mut open_other,
            passphrase: self.request.passphrase.as_ref(),
        });
        let written = bundle::write(
            BufWriter::with_capacity(1024 * 1024, out.as_file_mut()),
            &items,
            &mut |item| open_from(&self.listing.shared, item),
            extra,
            progress,
        )
        .and_then(|mut buffer| {
            buffer.flush().map_err(|error| bundle::Error::Io {
                path: file.into(),
                error,
            })
        });
        written.map_err(|error| match error {
            // The archive doesn't know what it is called.
            bundle::Error::Io { error, .. } => io_error(file)(error),
            error => error.into(),
        })?;
        finish_file(out, file)
    }

    /// The setup alone, as text. Also writes it to a file if there is one, which must not exist yet.
    pub fn to_single_file(&self, file: Option<&Path>) -> Result<String, Error> {
        self.begin(&[Form::SingleFile])?;
        if let Some(file) = file {
            let mut out = new_file(file, 0o666)?;
            out.write_all(self.toml.as_bytes())
                .map_err(io_error(file))?;
            finish_file(out, file)?;
        }
        Ok(self.toml.clone())
    }

    /// Publishes the share as one commit on top of the versions shared before.
    pub fn to_git(&self, target: &GitTarget, progress: &mut Progress) -> Result<Published, Error> {
        let (sources, _) = self.begin(&[Form::Git])?;
        let author = self.listing.author.as_deref().ok_or_else(|| {
            Error::Refused(
                "A shared version carries your name, and Doma doesn't know it yet. Enter it in your profile.".into(),
            )
        })?;
        let remote = target.remote.as_deref().map(Remote::parse).transpose();
        let remote = remote.map_err(|e| Error::Refused(e.to_string()))?;
        if let (Some(remote), Some(private)) = (&remote, &self.listing.private_repository)
            && Remote::parse(private).is_ok_and(|private| private.same_as(remote))
        {
            return Err(private_repository());
        }
        let repository = Repository::open(&target.repository, target.ssh_key.as_deref())?;
        let tree = repository.write_tree(&self.listing.shared, &sources, progress)?;
        let message: String = target.message.as_deref().unwrap_or_default().trim().into();
        let message = if message.is_empty() {
            self.name.clone()
        } else {
            message
        };
        // Git refuses some of them, and none has a place in a message.
        let message = message.replace(|c: char| c.is_control() && c != '\n' && c != '\t', "");
        let seconds = target
            .time
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());

        // Another computer of the owner may share something at the same moment. The version then goes on top of it.
        for _ in 0..5 {
            let Tip {
                mut branch,
                commit: parent,
                opens,
            } = match &remote {
                Some(remote) => repository.tip_there(remote)?,
                None => repository.tip_here()?,
            };
            if let Some(parent) = &parent
                && (repository.is_private(parent)? || belongs_to(&self.request.profile, parent)?)
            {
                return Err(private_repository());
            }
            let same = match &parent {
                Some(parent) => repository.tree_of(parent)? == tree,
                None => false,
            };
            let commit = match (&parent, same) {
                (Some(parent), true) => parent.clone(),
                _ => repository.commit(&tree, parent.as_deref(), author, &message, seconds)?,
            };
            let there = same
                || match &remote {
                    Some(remote) => repository.push(remote, &commit, &branch, progress)?,
                    None => true,
                };
            if there {
                if let Some(remote) = &remote
                    && !opens
                {
                    branch = repository.reach(remote, &commit, branch, parent.is_none(), progress);
                }
                repository.remember(&branch, &commit)?;
                return Ok(Published {
                    link: remote.as_ref().and_then(|remote| link(remote, &commit)),
                    commit,
                    branch,
                    new: !same,
                });
            }
        }
        Err(Error::Host(
            "The repository keeps changing while Doma shares to it. Try again in a moment.".into(),
        ))
    }
}

fn private_repository() -> Error {
    Error::Refused(
        "This is your private repository, with your whole history and all your computers. Choose another one for what you share.".into(),
    )
}

/// The files of a share, opened again.
struct Sources {
    home: Root,
    profile: Root,
}

impl Sources {
    fn open(&self, found: &Found) -> Result<Box<dyn Read>, bundle::Error> {
        open(&found.from, &self.home, &self.profile).map_err(|trouble| match trouble {
            Trouble::Io(error) => bundle::Error::Io {
                path: place(&found.item.path).into(),
                error,
            },
            _ => bundle::Error::Changed(found.item.shown()),
        })
    }
}

/// A file that only appears once it is complete.
fn new_file(file: &Path, mode: u32) -> Result<tempfile::NamedTempFile, Error> {
    // Asked again at the end. This only saves the work.
    if std::fs::symlink_metadata(file).is_ok() {
        return Err(taken(file));
    }
    let folder = match file.parent() {
        Some(folder) if folder != Path::new("") => folder,
        _ => Path::new("."),
    };
    tempfile::Builder::new()
        .prefix(".doma-")
        .suffix(".part")
        .permissions(PermissionsExt::from_mode(mode))
        .tempfile_in(folder)
        .map_err(io_error(folder))
}

fn finish_file(out: tempfile::NamedTempFile, file: &Path) -> Result<(), Error> {
    // "Done" means that a USB drive can be unplugged.
    out.as_file().sync_all().map_err(io_error(file))?;
    out.persist_noclobber(file)
        .map_err(|e| match e.error.kind() {
            io::ErrorKind::AlreadyExists => taken(file),
            _ => io_error(file)(e.error),
        })?;
    Ok(())
}

fn taken(file: &Path) -> Error {
    Error::Refused(format!(
        "{} already exists. Choose another name.",
        file.display()
    ))
}

// Git

/// Where shared versions go, and the last one there.
#[derive(Debug, PartialEq, Eq)]
struct Tip {
    branch: String,
    commit: Option<String>,
    /// Whether this is what someone gets who only knows the address of the repository.
    opens: bool,
}

/// What a Git host has.
struct There {
    /// The branch that the repository opens with, if it exists.
    opens_with: Option<String>,
    /// The commits of `HEAD`, `refs/heads/main` and `refs/heads/master`.
    refs: BTreeMap<String, String>,
}

/// What `git init` calls the first branch: today's name in Doma and on the big hosts, and the one that Git still uses
/// if nobody tells it otherwise.
const FIRST: [&str; 2] = ["main", "master"];

/// A repository that holds nothing but shared versions.
struct Repository<'a> {
    path: &'a Path,
    ssh_key: Option<&'a Path>,
}

/// No question to a repository on this disk takes longer than that.
const LOCAL: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(60 * 60);
const LONGEST_ANSWER: u64 = 1024 * 1024;

impl<'a> Repository<'a> {
    fn open(path: &'a Path, ssh_key: Option<&'a Path>) -> Result<Repository<'a>, Error> {
        let repository = Repository { path, ssh_key };
        if !path.join("HEAD").is_file() {
            std::fs::create_dir_all(path).map_err(io_error(path))?;
            let mut command = git::command(path);
            command
                .args([
                    "init",
                    "--quiet",
                    "--bare",
                    "--initial-branch=main",
                    "--template=",
                ])
                .arg("--end-of-options")
                .arg(path);
            repository.run(&mut command, None, LOCAL)?;
        }
        Ok(repository)
    }

    fn git(&self) -> Command {
        let mut command = git::command(self.path);
        command.env("GIT_DIR", self.path).current_dir(self.path);
        command
    }

    fn git_with(&self, remote: &Remote) -> Command {
        let mut command = self.git();
        let protocol = match remote {
            Remote::Web(url) if url.scheme() == "http" => "http",
            Remote::Web(_) => "https",
            Remote::Ssh { .. } => "ssh",
            Remote::Folder(_) => "file",
        };
        command.env("GIT_ALLOW_PROTOCOL", protocol);
        if protocol == "ssh" {
            // Never ask, and never wait forever. A host that was never seen before is remembered, any other has to be
            // the one it was.
            let mut ssh = String::from(
                "ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=20 -o ServerAliveCountMax=3 \
                 -o StrictHostKeyChecking=accept-new -o ForwardAgent=no -o ForwardX11=no \
                 -o ClearAllForwardings=yes -o PermitLocalCommand=no",
            );
            if let Some(key) = self.ssh_key.and_then(Path::to_str) {
                ssh += &format!(" -o IdentitiesOnly=yes -i '{}'", key.replace('\'', r"'\''"));
            }
            command
                .env("GIT_SSH_COMMAND", ssh)
                .env("GIT_SSH_VARIANT", "ssh");
        }
        command
    }

    fn run(
        &self,
        command: &mut Command,
        input: Option<&[u8]>,
        time: Duration,
    ) -> Result<String, Error> {
        let (good, out, said) = self.ask(command, input, time)?;
        if good {
            Ok(out)
        } else {
            Err(Error::Host(format!(
                "Git couldn't do its part: {}",
                last_words(&said)
            )))
        }
    }

    /// Whether it worked, what came out and what Git had to say.
    fn ask(
        &self,
        command: &mut Command,
        input: Option<&[u8]>,
        time: Duration,
    ) -> Result<(bool, String, String), Error> {
        let output = git::run(
            command,
            input,
            Instant::now() + time,
            LONGEST_ANSWER,
            |_| Ok(()),
        )
        .map_err(|e| Error::Refused(e.to_string()))?
        .ok_or_else(|| Error::Host("Git took too long. Try again.".into()))?;
        let out = String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned();
        Ok((output.status.success(), out, output.stderr))
    }

    /// Stores exactly these files and returns their tree. Git gets them through a pipe, one after the other, so it
    /// never looks at a folder of the owner by itself.
    fn write_tree(
        &self,
        files: &[Found],
        sources: &Sources,
        progress: &mut Progress,
    ) -> Result<String, Error> {
        // Two shares at the same time must not get in each other's way.
        static SHARES: AtomicU64 = AtomicU64::new(0);
        let number = SHARES.fetch_add(1, Ordering::Relaxed);
        let name = format!("refs/doma/{}-{number}", std::process::id());
        // Everything goes into a folder of its own first, as when Git receives a push. If the share is canceled, large
        // files don't stay behind in the repository.
        let objects = self.path.join("objects");
        let incoming = tempfile::Builder::new()
            .prefix("tmp_objdir-doma-")
            .tempdir_in(&objects)
            .map_err(io_error(&objects))?;
        let child = self
            .git()
            .env("GIT_OBJECT_DIRECTORY", incoming.path())
            .env(
                "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                quoted(objects.as_os_str().as_bytes()),
            )
            .args(["-c", "fastimport.unpackLimit=0"])
            .args(["fast-import", "--quiet", "--force", "--done"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map_err(io_error("git"))?;
        let mut child = Running(child);
        let written = child
            .0
            .stdin
            .take()
            .ok_or_else(|| io::ErrorKind::BrokenPipe.into())
            .map_err(bundle_error)
            .and_then(|stdin| {
                let mut out = BufWriter::with_capacity(256 * 1024, stdin);
                write_stream(&mut out, &name, files, sources, progress)?;
                out.flush().map_err(bundle_error)
            });
        match written {
            // Git gave up. Its own words say more than a broken pipe does.
            Err(bundle::Error::Io { error, .. }) if error.kind() == io::ErrorKind::BrokenPipe => {}
            Err(error) => return Err(error.into()),
            Ok(()) => {}
        }
        let mut said = String::new();
        if let Some(stderr) = child.0.stderr.take() {
            let _ = stderr.take(LONGEST_ANSWER).read_to_string(&mut said);
        }
        if !child.0.wait().map_err(io_error("git"))?.success() {
            return Err(Error::Host(format!(
                "Git couldn't store the share: {}",
                last_words(&said)
            )));
        }
        move_in(incoming.path(), &objects).map_err(io_error(&objects))?;
        let mut command = self.git();
        command
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("{name}^{{tree}}"));
        let tree = self.run(&mut command, None, LOCAL)?;
        let mut command = self.git();
        command.args(["update-ref", "-d", &name]);
        self.run(&mut command, None, LOCAL)?;
        Ok(tree)
    }

    fn look_there(&self, remote: &Remote) -> Result<There, Error> {
        let mut command = self.git_with(remote);
        command
            .args(["ls-remote", "--symref", "--end-of-options"])
            .arg(address(remote))
            .arg("HEAD")
            .args(FIRST.map(|branch| format!("refs/heads/{branch}")));
        let (good, out, said) = self.ask(&mut command, None, Duration::from_secs(120))?;
        if !good {
            return Err(host_error(remote, &said));
        }
        let mut there = There {
            opens_with: None,
            refs: BTreeMap::new(),
        };
        for line in out.lines() {
            let Some((value, name)) = line.split_once('\t') else {
                continue;
            };
            if let Some(branch) = value.strip_prefix("ref: refs/heads/") {
                if name == "HEAD" {
                    there.opens_with = Some(branch.to_owned());
                }
            } else if let Some(id) = crate::address::commit(value) {
                there.refs.insert(name.to_owned(), id);
            }
        }
        Ok(there)
    }

    /// The branch that shared versions go to, and the last one there.
    fn tip_there(&self, remote: &Remote) -> Result<Tip, Error> {
        let there = self.look_there(remote)?;
        let opens = there.refs.contains_key("HEAD");
        let (branch, tip) = match there.refs.get("HEAD") {
            Some(tip) => (
                there.opens_with.unwrap_or_else(|| FIRST[0].into()),
                Some(tip),
            ),
            // It says nothing about a branch that nobody has pushed yet. Versions can be on another one all the same.
            None => FIRST
                .iter()
                .find_map(|branch| {
                    let tip = there.refs.get(&format!("refs/heads/{branch}"))?;
                    Some(((*branch).to_owned(), Some(tip)))
                })
                .unwrap_or_else(|| (FIRST[0].into(), None)),
        };
        let at = |commit| Tip {
            branch: branch.clone(),
            commit,
            opens,
        };
        let Some(tip) = tip else {
            return Ok(at(None));
        };
        let mut command = self.git();
        command.args(["cat-file", "-e", &format!("{tip}^{{commit}}")]);
        if self.ask(&mut command, None, LOCAL)?.0 {
            return Ok(at(Some(tip.clone())));
        }
        // Shared from another computer. Only the last version matters.
        let mut command = self.git_with(remote);
        command
            .args([
                "fetch",
                "--quiet",
                "--depth=1",
                "--no-tags",
                "--force",
                "--end-of-options",
            ])
            .arg(address(remote))
            .arg(format!("refs/heads/{branch}:refs/doma/there"));
        let (good, _, said) = self.ask(&mut command, None, LONG)?;
        if !good {
            return Err(host_error(remote, &said));
        }
        let mut command = self.git();
        command.args([
            "rev-parse",
            "--verify",
            "--quiet",
            "refs/doma/there^{commit}",
        ]);
        Ok(at(Some(self.run(&mut command, None, LOCAL)?)))
    }

    /// Makes a version that has arrived the one that the address of the repository opens. Returns the branch it is on.
    ///
    /// A repository from a plain `git init --bare` opens with `master`. While nobody pushes to that, whoever opens the
    /// address finds nothing. The hosts everybody knows open with whatever arrives first, so for them this only asks.
    fn reach(
        &self,
        remote: &Remote,
        commit: &str,
        branch: String,
        first: bool,
        progress: &mut Progress,
    ) -> String {
        // The version is there already. Whatever goes wrong from here on doesn't change that.
        let Ok(there) = self.look_there(remote) else {
            return branch;
        };
        let taken = |branch: &str| there.refs.contains_key(&format!("refs/heads/{branch}"));
        if let Some(opens_with) = there.opens_with {
            return opens_with;
        }
        let Some(other) = FIRST.iter().find(|other| !taken(other)) else {
            return branch;
        };
        if !matches!(self.push(remote, commit, other, progress), Ok(true)) {
            return branch;
        }
        let opens_with = self.look_there(remote).ok().and_then(|t| t.opens_with);
        if opens_with.as_deref() == Some(other) {
            // A branch from before this share can be somebody else's.
            if first {
                self.take_back(remote, commit, &branch);
            }
            return (*other).into();
        }
        self.take_back(remote, commit, other);
        branch
    }

    /// Removes a branch that was made a moment ago, if nobody has touched it since. It does no harm if it stays.
    fn take_back(&self, remote: &Remote, commit: &str, branch: &str) {
        let mut command = self.git_with(remote);
        command
            .args(["push", "--quiet", "--no-verify"])
            .arg(format!("--force-with-lease=refs/heads/{branch}:{commit}"))
            .arg("--end-of-options")
            .arg(address(remote))
            .arg(format!(":refs/heads/{branch}"));
        let _ = self.ask(&mut command, None, Duration::from_secs(120));
    }

    /// The same without a Git host.
    fn tip_here(&self) -> Result<Tip, Error> {
        let mut command = self.git();
        command.args([
            "rev-parse",
            "--verify",
            "--quiet",
            "refs/heads/main^{commit}",
        ]);
        let (good, out, _) = self.ask(&mut command, None, LOCAL)?;
        Ok(Tip {
            branch: FIRST[0].into(),
            commit: good.then_some(out),
            opens: true,
        })
    }

    /// Whether a version holds what no share ever does. It could come from another computer, so that nobody here knows
    /// the commit itself.
    fn is_private(&self, commit: &str) -> Result<bool, Error> {
        let mut command = self.git();
        command.args(["ls-tree", "--name-only", commit, "--", "hosts", "secrets"]);
        Ok(!self.run(&mut command, None, LOCAL)?.is_empty())
    }

    fn tree_of(&self, commit: &str) -> Result<String, Error> {
        let mut command = self.git();
        command.args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{commit}^{{tree}}"),
        ]);
        self.run(&mut command, None, LOCAL)
    }

    /// One commit with the owner's name and nothing else about them: no address, and no time zone, which would say
    /// where they live.
    fn commit(
        &self,
        tree: &str,
        parent: Option<&str>,
        author: &str,
        message: &str,
        seconds: u64,
    ) -> Result<String, Error> {
        let mut command = self.git();
        command.args(["commit-tree", tree, "-F", "-"]);
        if let Some(parent) = parent {
            command.args(["-p", parent]);
        }
        let date = format!("@{seconds} +0000");
        for who in ["AUTHOR", "COMMITTER"] {
            command
                .env(format!("GIT_{who}_NAME"), author)
                .env(format!("GIT_{who}_EMAIL"), "")
                .env(format!("GIT_{who}_DATE"), &date);
        }
        self.run(&mut command, Some(format!("{message}\n").as_bytes()), LOCAL)
    }

    /// Whether the version arrived. False if somebody was faster.
    fn push(
        &self,
        remote: &Remote,
        commit: &str,
        branch: &str,
        progress: &mut Progress,
    ) -> Result<bool, Error> {
        let mut command = self.git_with(remote);
        command
            .args([
                "push",
                "--progress",
                "--porcelain",
                "--no-verify",
                "--end-of-options",
            ])
            .arg(address(remote))
            .arg(format!("{commit}:refs/heads/{branch}"));
        let mut child = Running(command.spawn().map_err(io_error("git"))?);
        // Git reports its progress here. Every report is a chance to stop.
        let mut said = Vec::new();
        if let Some(mut stderr) = child.0.stderr.take() {
            let mut buffer = [0; 4096];
            loop {
                // Git says nothing while the host thinks. Whoever cancels shouldn't have to wait for that.
                let moment = Timespec {
                    tv_sec: 0,
                    tv_nsec: 300_000_000,
                };
                let quiet = poll(&mut [PollFd::new(&stderr, PollFlags::IN)], Some(&moment));
                if quiet == Ok(0) {
                    if !progress(0) {
                        return Err(Error::Cancelled);
                    }
                    continue;
                }
                match stderr.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) if said.len() < LONGEST_ANSWER as usize => said.extend(&buffer[..n]),
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
                if !progress(0) {
                    return Err(Error::Cancelled);
                }
            }
        }
        let mut out = String::new();
        if let Some(stdout) = child.0.stdout.take() {
            let _ = stdout.take(LONGEST_ANSWER).read_to_string(&mut out);
        }
        if child.0.wait().map_err(io_error("git"))?.success() {
            return Ok(true);
        }
        // The last three are for a version that arrived while this one was on its way.
        const FASTER: [&str; 5] = [
            "(fetch first)",
            "(non-fast-forward)",
            "(incorrect old value provided)",
            " but expected ",
            "reference already exists",
        ];
        let rejected = out
            .lines()
            .any(|line| line.starts_with('!') && FASTER.iter().any(|why| line.contains(why)));
        if rejected {
            return Ok(false);
        }
        Err(host_error(
            remote,
            &format!("{}\n{out}", String::from_utf8_lossy(&said)),
        ))
    }

    /// Notes the version here, too, so that the next one needs no download.
    fn remember(&self, branch: &str, commit: &str) -> Result<(), Error> {
        let mut command = self.git();
        command
            .args(["update-ref", "--end-of-options"])
            .arg(format!("refs/heads/{branch}"))
            .arg(commit);
        self.run(&mut command, None, LOCAL).map(|_| ())
    }
}

/// Moves finished objects to where Git looks for them.
fn move_in(incoming: &Path, objects: &Path) -> io::Result<()> {
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(incoming) {
        let entry = entry?;
        if entry.file_type().is_file() {
            files.push(entry.into_path());
        }
    }
    // Git finds a pack by its index, so that one comes last.
    files.sort_by_key(|file| file.extension() == Some(OsStr::new("idx")));
    for file in files {
        let to = objects.join(file.strip_prefix(incoming).unwrap_or(&file));
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::rename(&file, to)?;
    }
    Ok(())
}

/// Stops Git and its helpers when something goes wrong.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = rustix::process::kill_process_group(
                rustix::process::Pid::from_child(&self.0),
                rustix::process::Signal::KILL,
            );
        }
        let _ = self.0.wait();
    }
}

fn bundle_error(error: io::Error) -> bundle::Error {
    // What `Checked` reports comes through a reader.
    match error.downcast::<bundle::Error>() {
        Ok(inner) => inner,
        Err(error) => bundle::Error::Io {
            path: "git".into(),
            error,
        },
    }
}

/// The files as Git's fast-import reads them (git-fast-import(1)).
fn write_stream(
    out: &mut impl Write,
    name: &str,
    files: &[Found],
    sources: &Sources,
    progress: &mut Progress,
) -> Result<(), bundle::Error> {
    // This commit only carries the tree and never leaves this repository.
    write!(
        out,
        "feature done\nreset {name}\ncommit {name}\ncommitter Doma <> 0 +0000\ndata 0\n"
    )
    .map_err(bundle_error)?;
    for found in files {
        let item = &found.item;
        let mode = match (&item.what, item.mode & 0o100 != 0) {
            (What::Link { .. }, _) => "120000",
            (_, true) => "100755",
            (_, false) => "100644",
        };
        writeln!(out, "M {mode} inline {}", quoted(&item.path)).map_err(bundle_error)?;
        match &item.what {
            What::Link { target } => {
                writeln!(out, "data {}", target.len()).map_err(bundle_error)?;
                out.write_all(target).map_err(bundle_error)?;
            }
            _ => {
                writeln!(out, "data {}", item.size()).map_err(bundle_error)?;
                let content = sources.open(found)?;
                let mut content = Checked::new(content, item, progress, bundle::Error::Changed);
                io::copy(&mut content, out).map_err(bundle_error)?;
            }
        }
        out.write_all(b"\n").map_err(bundle_error)?;
    }
    out.write_all(b"done\n").map_err(bundle_error)
}

/// A path in quotes, with everything that isn't plain text as a number.
fn quoted(path: &[u8]) -> String {
    let mut out = String::from("\"");
    for &byte in path {
        match byte {
            b'"' | b'\\' => out.extend(['\\', byte as char]),
            b' '..=b'~' => out.push(byte as char),
            byte => out += &format!("\\{byte:03o}"),
        }
    }
    out + "\""
}

fn address(remote: &Remote) -> std::ffi::OsString {
    match remote {
        Remote::Web(url) => url.as_str().into(),
        Remote::Ssh { address, .. } => address.into(),
        Remote::Folder(path) => path.into(),
    }
}

/// Whether a commit is one of the profile repository. A public repository that holds it was never only for shares.
fn belongs_to(profile: &Path, commit: &str) -> Result<bool, Error> {
    if !profile.join(".git").exists() {
        return Ok(false);
    }
    let mut command = git::command(profile);
    command
        .current_dir(profile)
        // Without this, Git would look for a repository further up.
        .env(
            "GIT_CEILING_DIRECTORIES",
            profile.parent().unwrap_or(profile),
        )
        .args(["cat-file", "--batch-check"]);
    let output = git::run(
        &mut command,
        Some(format!("{commit}\n").as_bytes()),
        Instant::now() + LOCAL,
        LONGEST_ANSWER,
        |_| Ok(()),
    )
    .map_err(|e| Error::Refused(e.to_string()))?;
    // Without an answer, nothing is shared: it could be the wrong repository.
    match output {
        Some(output) if output.status.success() => Ok(!output.stdout.ends_with(b" missing\n")),
        output => Err(Error::Refused(format!(
            "Doma can't read the history of your profile, so it can't tell your private repository from the public one. {}",
            last_words(&output.map(|output| output.stderr).unwrap_or_default())
        ))),
    }
}

/// What Git said when it gave up, without its progress.
fn last_words(said: &str) -> String {
    let lines: Vec<String> = said
        .lines()
        .map(|line| plain(line.trim()))
        .filter(|line| !line.is_empty())
        .collect();
    let telling: Vec<String> = lines
        .iter()
        .filter_map(|line| {
            let line = line
                .strip_prefix("remote:")
                .map_or(line.as_str(), str::trim);
            ["fatal:", "error:"]
                .iter()
                .find_map(|start| line.strip_prefix(start))
                .map(|line| line.trim().to_owned())
        })
        .collect();
    match (telling.is_empty(), lines.last()) {
        (false, _) => telling.join(" "),
        (true, Some(last)) => last.clone(),
        (true, None) => "it gave no reason.".into(),
    }
}

/// Lines from a host that only say how far it is.
const PROGRESS: [&str; 6] = [
    "Enumerating objects:",
    "Counting objects:",
    "Compressing objects:",
    "Resolving deltas:",
    "Processing changes:",
    "Total ",
];

/// What the host itself said, line by line, without decoration. Empty if only Git had something to say.
fn words_of_host(said: &str) -> Vec<String> {
    // A host that ends the session before Git's own protocol begins has nobody to put `remote:` in front of its words.
    // What Git adds after this line is advice for everybody.
    let before_git = said.split_once("fatal: Could not read from remote repository");
    let before_git = before_git.map_or("", |(before, _)| before);
    let direct = before_git
        .lines()
        .filter(|line| !line.starts_with("remote:") && !line.starts_with("Warning: Permanently"));
    let remote = said
        .split(['\n', '\r'])
        .filter_map(|line| line.strip_prefix("remote:"));
    let mut words = Vec::new();
    for line in remote.chain(direct) {
        let looks = |c: char| c.is_whitespace() || "=-\u{2014}\u{2500}*|".contains(c);
        let line = plain(line.trim_matches(looks));
        let line = ["error:", "ERROR:", "fatal:", "FATAL:"]
            .iter()
            .find_map(|start| line.strip_prefix(start))
            .unwrap_or(&line)
            .trim();
        if line.chars().any(char::is_alphanumeric) && !PROGRESS.iter().any(|p| line.starts_with(p))
        {
            words.push(line.to_owned());
        }
    }
    words
}

/// Plain words for what usually goes wrong with a Git host, and the host's own for the rest.
fn host_error(remote: &Remote, said: &str) -> Error {
    /// Some hosts add a whole page of advice.
    const LONGEST: usize = 500;
    let host = remote.host();
    let has = |text: &str| said.contains(text);
    let words = words_of_host(said);
    let quote = || {
        let all = words.join(" ");
        match all.char_indices().nth(LONGEST) {
            Some((end, _)) => format!("{}\u{2026}", &all[..end]),
            None => all,
        }
    };
    // `! [remote rejected] main -> main (pre-receive hook declined)`: the host was reached and has the repository. It
    // doesn't want what is in the share, and its words can be about anything.
    if let Some((_, why)) = said.split_once("[remote rejected]") {
        let paths: BTreeSet<&str> = words
            .iter()
            .filter_map(|line| line.strip_prefix("path:"))
            .map(str::trim)
            .collect();
        if has("Push cannot contain secrets") && !paths.is_empty() {
            let paths: Vec<String> = paths.into_iter().map(Into::into).collect();
            let allow = words
                .iter()
                .flat_map(|line| line.split_whitespace())
                .find(|word| word.starts_with("https://") && word.contains("/unblock-secret/"))
                .map(|address| format!(", or allow it at {address}"))
                .unwrap_or_default();
            return Error::Host(format!(
                "{host} didn't take the share, because it found a key or password in {}. Exclude the file{allow}.",
                some(&paths)
            ));
        }
        let why = why.lines().next().unwrap_or_default();
        let why = why.trim().trim_matches(['(', ')']);
        return Error::Host(match words.is_empty() {
            false => format!("{host} didn't take the share: {}", quote()),
            true => format!("{host} didn't take the share: {}", plain(why)),
        });
    }
    Error::Host(
        if has("Could not resolve host")
            || has("Connection refused")
            || has("timed out")
            || has("unreachable")
        {
            format!("{host} can't be reached. Check your connection and try again.")
        } else if has("Permission denied (") {
            format!("{host} doesn't know the key of this computer. Add it to your account there.")
        } else if has("Host key verification failed") {
            format!(
                "{host} isn't the computer it was before, so nothing was sent. If its owner announced a new key, remove the old one from ~/.ssh/known_hosts."
            )
        } else if has("could not read Username") || has("Authentication failed") {
            format!(
                "{host} asks for a sign-in. Use the SSH address of the repository instead, such as git@{host}:owner/repository.git."
            )
        } else if has("not found")
            || has("could not be found")
            || has("does not appear to be a git repository")
            || has("does not exist")
        {
            format!(
                "There is no repository at {remote}, or this computer may not write to it. Create it on {host} first."
            )
        } else if has(" denied to ") || has("read only") || has("not allowed to push") {
            format!(
                "{host} doesn't let this computer write to {remote}: {} Allow it there, or choose another repository.",
                quote()
            )
        } else if words.is_empty() {
            format!("{host} didn't take the share: {}", last_words(said))
        } else {
            format!("{host} didn't take the share: {}", quote())
        },
    )
}

/// A link to one version, in the form that the host shows in a browser. Doma understands all of them.
fn link(remote: &Remote, commit: &str) -> Option<String> {
    let (host, path) = match remote {
        Remote::Folder(_) => return None,
        Remote::Web(url) => {
            let host = url.host_str()?;
            let port = url
                .port()
                .map(|port| format!(":{port}"))
                .unwrap_or_default();
            (format!("{host}{port}"), url.path().to_owned())
        }
        Remote::Ssh { address, host } => {
            let path = match address.split_once("://") {
                Some((_, rest)) => rest.split_once('/')?.1,
                None => address.split_once(':')?.1,
            };
            (host.clone(), path.to_owned())
        }
    };
    let path = path.trim_matches('/');
    let short = path.strip_suffix(".git").unwrap_or(path);
    let scheme = match remote {
        Remote::Web(url) => url.scheme(),
        _ => "https",
    };
    Some(match host.as_str() {
        "github.com" | "git.sr.ht" => format!("https://{host}/{short}/tree/{commit}"),
        "gitlab.com" => format!("https://{host}/{short}/-/tree/{commit}"),
        "codeberg.org" | "gitea.com" => format!("https://{host}/{short}/src/commit/{commit}"),
        "bitbucket.org" => format!("https://{host}/{short}/src/{commit}"),
        // Nobody knows what its pages look like. Doma opens this form for any repository.
        _ => format!("{scheme}://{host}/{path}#{commit}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn a_link_opens_the_version_it_was_made_for() {
        for (address, page) in [
            (
                "git@github.com:ada/desk.git",
                "https://github.com/ada/desk/tree/",
            ),
            (
                "https://github.com/ada/desk",
                "https://github.com/ada/desk/tree/",
            ),
            (
                "ssh://git@github.com/ada/desk.git",
                "https://github.com/ada/desk/tree/",
            ),
            (
                "git@gitlab.com:group/sub/desk.git",
                "https://gitlab.com/group/sub/desk/-/tree/",
            ),
            (
                "git@codeberg.org:ada/desk.git",
                "https://codeberg.org/ada/desk/src/commit/",
            ),
            (
                "git@git.sr.ht:~ada/desk",
                "https://git.sr.ht/~ada/desk/tree/",
            ),
            (
                "git@bitbucket.org:ada/desk.git",
                "https://bitbucket.org/ada/desk/src/",
            ),
            (
                "ssh://git@git.example.org:2222/ada/desk.git",
                "https://git.example.org/ada/desk.git#",
            ),
            (
                "https://git.example.org:8443/desk.git",
                "https://git.example.org:8443/desk.git#",
            ),
        ] {
            let link = link(&Remote::parse(address).unwrap(), COMMIT).unwrap();
            assert_eq!(link, format!("{page}{COMMIT}"), "{address}");
            // And Doma understands its own links.
            match crate::parse_source(&link).unwrap() {
                Source::Repository {
                    revision, entry, ..
                } => {
                    assert_eq!((revision.as_deref(), entry), (Some(COMMIT), None), "{link}");
                }
                other => panic!("{link}: {other:?}"),
            }
        }
        assert_eq!(link(&Remote::parse("/srv/desk.git").unwrap(), COMMIT), None);
    }

    /// Somebody else was faster between the question and the push.
    #[test]
    fn a_push_never_replaces_a_version_it_does_not_know() {
        let folder = tempfile::tempdir().unwrap();
        let there = folder.path().join("there");
        Repository::open(&there, None).unwrap();
        let remote = Remote::Folder(there.clone());
        let here = folder.path().join("here");
        let here = Repository::open(&here, None).unwrap();
        let tree = |text: &str| {
            let sources = Sources {
                home: Root::open(folder.path()).unwrap(),
                profile: Root::open(folder.path()).unwrap(),
            };
            let files = [Found::text("doma.toml", text.into())];
            here.write_tree(&files, &sources, &mut |_| true).unwrap()
        };
        let first = here.commit(&tree("1"), None, "Ada", "one", 1).unwrap();
        assert!(here.push(&remote, &first, "main", &mut |_| true).unwrap());
        let second = here
            .commit(&tree("2"), Some(&first), "Ada", "two", 2)
            .unwrap();
        assert!(here.push(&remote, &second, "main", &mut |_| true).unwrap());
        // On top of the first one, and too late.
        let late = here
            .commit(&tree("3"), Some(&first), "Ada", "three", 3)
            .unwrap();
        assert!(!here.push(&remote, &late, "main", &mut |_| true).unwrap());
        assert_eq!(
            here.tip_there(&remote).unwrap(),
            Tip {
                branch: "main".into(),
                commit: Some(second),
                opens: true
            }
        );
    }

    #[test]
    fn a_profile_repository_is_recognized_by_what_is_in_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("here");
        let here = Repository::open(&path, None).unwrap();
        let commit = |path: &str| {
            let sources = Sources {
                home: Root::open(folder.path()).unwrap(),
                profile: Root::open(folder.path()).unwrap(),
            };
            let tree =
                here.write_tree(&[Found::text(path, b"x".to_vec())], &sources, &mut |_| true);
            here.commit(&tree.unwrap(), None, "Ada", "x", 1).unwrap()
        };
        assert!(here.is_private(&commit("hosts/a/doma.toml")).unwrap());
        assert!(here.is_private(&commit("secrets/a.age")).unwrap());
        assert!(!here.is_private(&commit("home/secrets/hosts")).unwrap());
    }

    #[test]
    fn names_that_git_takes_for_its_own_folder() {
        for name in [
            ".git",
            ".GIT",
            ".git.",
            ".git ",
            ".git::$INDEX_ALLOCATION",
            "git~1",
            "GIT~1",
            ".g\u{200c}it",
        ] {
            assert!(git_refuses(name.as_bytes()), "{name:?}");
        }
        for name in [
            ".gitignore",
            ".github",
            "git",
            "x.git",
            "git~2",
            ".gitattributes",
            ".gi",
        ] {
            assert!(!git_refuses(name.as_bytes()), "{name:?}");
        }
    }

    /// The review and the check before an export look at a path first and open it later. In between, anything can happen.
    #[test]
    fn a_link_that_takes_the_place_of_a_file_is_not_followed() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("key"), "private").unwrap();
        std::os::unix::fs::symlink("key", folder.path().join("notes")).unwrap();
        std::os::unix::fs::symlink(".", folder.path().join("here")).unwrap();
        let root = Root::open(folder.path()).unwrap();
        for path in ["notes", "here/key"] {
            let opened = super::open(&Origin::Home(path.into()), &root, &root);
            assert!(matches!(opened, Err(Trouble::Leaves)), "{path}");
        }
        assert!(super::open(&Origin::Home("key".into()), &root, &root).is_ok());
    }

    #[test]
    fn words_are_found_as_words() {
        assert!(holds_word("/home/ada/x", "ada"));
        assert!(holds_word("ada", "ada"));
        assert!(holds_word("canada-ada", "ada"));
        assert!(!holds_word("canada", "ada"));
        assert!(!holds_word("ada2", "ada"));
        assert!(!holds_word("\u{e4}ada", "ada"));
    }

    #[test]
    fn files_in_commands_are_found() {
        let home = Path::new("/home/ada");
        let found = |command| own_files(command, home);
        assert_eq!(
            found(
                "sh -c '~/a.sh; $HOME/b' >${HOME}/c \"/home/ada/d\" --in=~/e /home/adam/f ~ ~/ ~/../g x~/h"
            ),
            ["a.sh", "b", "c", "d", "e"].map(PathBuf::from)
        );
    }

    #[test]
    fn toml_can_be_read_back_whatever_is_in_it() {
        let hard = "a\"b\\c\nd\te\u{7f}\u{1b}\u{e4}#'";
        let text = in_toml(&[
            ("name", hard.into()),
            ("software.apps", serde_json::json!([hard, "b"])),
            ("software.none", serde_json::json!([])),
            ("files", serde_json::json!({ hard: { "include": true } })),
            (
                "shortcut",
                serde_json::json!([{ "keys": "a", "run": hard }, { "keys": "b" }]),
            ),
        ]);
        let table: toml::Table = toml::from_str(&text).unwrap();
        assert_eq!(table["name"].as_str(), Some(hard));
        assert_eq!(table["software"]["apps"][0].as_str(), Some(hard));
        assert_eq!(table["files"][hard]["include"].as_bool(), Some(true));
        assert_eq!(table["shortcut"][0]["run"].as_str(), Some(hard));
        assert_eq!(table["shortcut"][1]["keys"].as_str(), Some("b"));
        assert_eq!(table.len(), 4);
    }

    #[test]
    fn what_git_says_is_put_into_words() {
        let github = Remote::parse("git@github.com:ada/desk.git").unwrap();
        let says = |said: &str| host_error(&github, said).to_string();
        assert_eq!(
            says(
                "git@github.com: Permission denied (publickey).\r\nfatal: Could not read from remote repository."
            ),
            "github.com doesn't know the key of this computer. Add it to your account there."
        );
        assert_eq!(
            says("ERROR: Repository not found.\nfatal: Could not read from remote repository."),
            "There is no repository at git@github.com:ada/desk.git, or this computer may not write to it. Create it on github.com first."
        );
        assert_eq!(
            says(
                "remote: error: File a is 150 MB\x1b[31m\nremote: error: See the help\n ! [remote rejected]\nerror: failed to push"
            ),
            "github.com didn't take the share: File a is 150 MB\u{fffd}[31m See the help"
        );
        assert_eq!(
            says(""),
            "github.com didn't take the share: it gave no reason."
        );
    }

    /// Wording like that of the hosts, written from memory. It was never recorded from a real one.
    #[test]
    fn a_host_is_quoted_with_its_reason() {
        let says = |address: &str, said: &str| {
            host_error(&Remote::parse(address).unwrap(), said).to_string()
        };
        let github = "git@github.com:ada/desk.git";
        let gitlab = "git@gitlab.com:ada/desk.git";
        let advice = "fatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.\n";
        assert_eq!(
            says(
                github,
                &format!("ERROR: Permission to ada/desk.git denied to bob.\n{advice}")
            ),
            "github.com doesn't let this computer write to git@github.com:ada/desk.git: Permission to ada/desk.git denied to bob. Allow it there, or choose another repository."
        );
        assert!(
            says(
                github,
                &format!("ERROR: The key you are authenticating with has been marked as read only.\n{advice}")
            )
            .contains("marked as read only. Allow it there")
        );
        let line = "=".repeat(72);
        assert_eq!(
            says(
                gitlab,
                &format!(
                    "remote: \nremote: {line}\nremote: \nremote: ERROR: The project you were looking for could not be found or you don't have permission to view it.\nremote: \nremote: {line}\nremote: \n{advice}"
                )
            ),
            "There is no repository at git@gitlab.com:ada/desk.git, or this computer may not write to it. Create it on gitlab.com first."
        );
        let rejected = "error: failed to push some refs to 'gitlab.com:ada/desk.git'\nTo gitlab.com:ada/desk.git\n!\t0123:refs/heads/main\t[remote rejected] (pre-receive hook declined)\nDone\n";
        assert_eq!(
            says(
                gitlab,
                &format!(
                    "remote: Resolving deltas:  50% (1/2)\rremote: Resolving deltas: 100% (2/2), done.\nremote: GitLab: You are not allowed to push code to protected branches on this project.\n{rejected}"
                )
            ),
            "gitlab.com didn't take the share: GitLab: You are not allowed to push code to protected branches on this project."
        );
        // Even if its words sound like something else.
        assert!(
            says(
                gitlab,
                &format!("remote: GitLab: LFS objects are missing: a.mov not found\n{rejected}")
            )
            .ends_with("a.mov not found")
        );
        assert_eq!(
            says(gitlab, rejected),
            "gitlab.com didn't take the share: pre-receive hook declined"
        );
        let found = "remote: error: GH013: Repository rule violations found for refs/heads/main.\nremote: \nremote: - GITHUB PUSH PROTECTION\nremote:   \u{2014}\u{2014}\u{2014}\u{2014}\nremote:     Resolve the following violations before pushing again\nremote: \nremote:     - Push cannot contain secrets\nremote: \nremote:       \u{2014}\u{2014} Amazon AWS Access Key ID \u{2014}\u{2014}\nremote:        locations:\nremote:          - commit: 0123\nremote:            path: home/film/.env:1\nremote: \nremote:        (?) To push, remove secret from commit(s) or follow this URL to allow the secret.\nremote:        https://github.com/ada/desk/security/secret-scanning/unblock-secret/2abc\n";
        assert_eq!(
            says(github, &format!("{found}{rejected}")),
            "github.com didn't take the share, because it found a key or password in home/film/.env:1. Exclude the file, or allow it at https://github.com/ada/desk/security/secret-scanning/unblock-secret/2abc."
        );
    }

    #[test]
    fn a_share_that_nobody_can_open_is_pointed_out() {
        assert_eq!(too_much(50_000, 4_000_000_000), None);
        let text = |files, bytes| too_much(files, bytes).unwrap().text;
        assert!(text(50_001, 1).contains("50001 files"));
        assert!(text(1, 4_000_000_001).contains("larger than 4 GB"));
    }

    #[test]
    fn many_names_are_shortened() {
        let names = |n: usize| (1..=n).map(|i| i.to_string()).collect::<Vec<_>>();
        assert_eq!(some(&names(1)), "1");
        assert_eq!(some(&names(3)), "1, 2, 3");
        assert_eq!(some(&names(4)), "1, 2, 3 and 1 more");
    }
}
