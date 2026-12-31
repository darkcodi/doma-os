//! Files of the owner that are in the repository, too (docs/PROFILES.md, "Files in your repository").
//!
//! The truth is the file in the home folder. `home/` in the repository holds a copy of what was last committed or
//! received, and everything that compares or commits brings these copies up to date first. Encrypted files are the
//! business of [`crate::others`]. What of it is protected, and what that means here, is in [`crate::held`].

use crate::arrivals;
use crate::error::{Failure, Result};
use crate::held::{self, Held};
use crate::others::place::{Content, Home, Placed, copy, open, open_in, same_bytes, way};
use crate::others::{Here, secrets};
use crate::places::{Places, boot};
use crate::service::{Loaded, News, Now, Service, Writer};
use doma_guard::files::{Closed, Include};
use doma_history::FileChange;
use doma_profile::{FileEntry, FileRule, FolderState, Setup, file_rule, folder_state};
use rustix::fs::{AtFlags, CWD, Mode, OFlags, ResolveFlags, Timespec, Timestamps, futimens};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use walkdir::{DirEntry, WalkDir};

/// How often a file is copied again that changes at the same moment.
const TRIES: usize = 3;

/// Longer than any file system waits before the time moves on, in nanoseconds.
const TICK: i128 = 50_000_000;

/// `files.json`: what this computer remembers about files in the repository. Only whoever holds the writer changes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Seen {
    /// Every included file that has been here, by the start of the computer in which it was last seen.
    ///
    /// On a new computer all included files are missing at first. Without this, that would look as if somebody had
    /// deleted them.
    here: BTreeMap<String, String>,
    /// What each file looked like when it was last copied into the repository. If it still does and the copy is gone,
    /// another computer has left it out. It then goes back only once the owner changes it.
    copied: BTreeMap<String, Stamp>,
    /// The same for encrypted files.
    encrypted: BTreeMap<String, Stamp>,
    /// Files from other computers that can't be written here yet. What is in their place stays out of the repository,
    /// or it would replace the work of the other computer there.
    pub waiting: BTreeMap<String, Waiting>,
}

/// A file that has arrived in the repository and not in the home folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Waiting {
    pub change: FileChange,
    /// A sentence for the owner.
    pub why: String,
}

/// Tells whether somebody has written to a file: its size, and when it last changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp(u64, i64, i64);

impl Stamp {
    /// `None` if there is no file or link.
    pub fn of(path: &Path) -> Option<Stamp> {
        let about = std::fs::symlink_metadata(path).ok()?;
        let fits = about.is_file() || about.is_symlink();
        fits.then(|| Stamp(about.len(), about.mtime(), about.mtime_nsec()))
    }
}

/// What a look at the included files found that the owner should know.
#[derive(Debug, Default)]
pub struct Found {
    /// Entries whose file is gone.
    pub gone: Vec<String>,
    /// Files that another computer left out of the repository. Nothing here keeps them, so the next start of the
    /// computer clears them away.
    pub cleared_soon: Vec<String>,
    /// Encrypted files that can't go into the repository, and why.
    pub not_encrypted: Vec<(String, Failure)>,
    /// What the owner should know about files that can't be written here yet.
    pub waiting: Option<String>,
    pub protected: LeftOut,
}

/// Protected files that an entry includes and that stay out of the repository, or in there. By the names of their entries, or of the protected
/// folders in those: `~/.config/gh`.
#[derive(Debug, Default)]
pub struct LeftOut {
    /// Nobody has asked for an encrypted copy. `true`: the repository has one from before, for everybody to read.
    pub plain: BTreeMap<String, bool>,
    /// The owner hasn't clicked on these entries, or not on this computer. `true`: the repository has a copy from before.
    pub sealed: BTreeMap<String, bool>,
    /// They are in the repository and not here.
    pub not_here: BTreeSet<String>,
}

impl LeftOut {
    /// For a list of names: `~/.ssh`, `~/.ssh and ~/.config/gh`, `~/.ssh and 2 more`.
    fn names<'a>(names: impl Iterator<Item = &'a String>) -> Option<(String, bool)> {
        let names: Vec<&String> = names.collect();
        Some(match names.as_slice() {
            [] => return None,
            [one] => ((*one).clone(), false),
            [one, other] => (format!("{one} and {other}"), true),
            [one, more @ ..] => (format!("{one} and {} more", more.len()), true),
        })
    }

    /// Whether the first of the [sentences](LeftOut::sentences) is about an encrypted copy that no longer follows its file.
    pub fn is_out_of_date(&self) -> bool {
        self.sealed.values().any(|has_copy| *has_copy)
    }

    /// What **Your changes** says about it.
    pub fn sentences(&self) -> Vec<String> {
        let mut all = Vec::new();
        let of = |names: &BTreeMap<String, bool>, has_copy: bool| {
            LeftOut::names(
                names
                    .iter()
                    .filter(|(_, has)| **has == has_copy)
                    .map(|(name, _)| name),
            )
        };
        let is = |many: bool| if many { "are" } else { "is" };
        let it = |many: bool| if many { "them" } else { "it" };
        // Nobody may take that copy for a backup of what is here now, so this comes first.
        if let Some((names, many)) = of(&self.sealed, true) {
            all.push(format!(
                "{names} {} protected now, so the encrypted {} in your repository no longer {} {} and {} out of date. To update {}, turn Encrypted off and on again for {} in Explorer.",
                is(many),
                if many { "copies" } else { "copy" },
                if many { "follow" } else { "follows" },
                it(many),
                is(many),
                it(many),
                it(many)
            ));
        }
        if let Some((names, many)) = of(&self.plain, true) {
            all.push(format!(
                "{names} {} protected now, so changes to {} stay out of your repository. It still has an older copy without encryption. In Explorer, turn on Encrypted for {}.",
                is(many), it(many), it(many)
            ));
        }
        if let Some((names, many)) = of(&self.plain, false) {
            all.push(format!(
                "{names} {} protected, so no copy goes into your repository. To include {}, turn on Encrypted for {} in Explorer.",
                is(many), it(many), it(many)
            ));
        }
        if let Some((names, many)) = of(&self.sealed, false) {
            all.push(format!(
                "{names} {} protected, so no copy goes into your repository. To include {}, turn Encrypted off and on again for {} in Explorer.",
                is(many), it(many), it(many)
            ));
        }
        if let Some((names, many)) = LeftOut::names(self.not_here.iter()) {
            all.push(format!(
                "{names} from your repository {}n't here. {} protected, and Doma writes nothing there without you.",
                is(many),
                if many { "They are" } else { "It is" }
            ));
        }
        all
    }
}

/// How to name a protected file that an entry includes: the entry, if it is about nothing else, or the protected folder in it.
pub fn name_of_place(held: &Held, places: &Places, entry: &str, path: &str) -> Option<String> {
    let place = held.at(places, path)?;
    Some(match held.at(places, entry) {
        Some(_) => entry.trim_end_matches('/').to_owned(),
        None => place.name.clone(),
    })
}

impl Seen {
    fn path(places: &Places) -> PathBuf {
        places.state.join("files.json")
    }

    pub fn read(places: &Places) -> Seen {
        let text = places.read_own(&Seen::path(places)).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    pub fn write(&self, places: &Places) -> Result<()> {
        places.write_own(&Seen::path(places), &serde_json::to_vec(self)?)
    }

    /// This file is in the home folder now.
    pub fn is_here(&mut self, path: &str) {
        self.here.insert(path.to_owned(), boot());
    }

    /// Whether this encrypted file was in the repository as it is now. `None` if it isn't there.
    pub fn was_encrypted(&self, path: &str, now: Option<Stamp>) -> bool {
        now.is_some() && self.encrypted.get(path) == now.as_ref()
    }

    /// The encrypted copy of this file is the one of `now`, or there is none any more.
    pub fn note_encrypted(&mut self, path: &str, now: Option<Stamp>) {
        match now {
            Some(now) => self.encrypted.insert(path.to_owned(), now),
            None => self.encrypted.remove(path),
        };
    }

    /// Files that were in the repository, still are in the home folder, and that no entry here covers any more. If the
    /// owner had taken them out on this computer, nobody would remember them.
    pub fn cleared_soon(&self, places: &Places, setup: &Setup) -> Vec<String> {
        let paths: BTreeSet<&String> = self.copied.keys().chain(self.encrypted.keys()).collect();
        let lost = paths.into_iter().filter(|path| {
            !file_rule(&setup.files, path).is_some_and(|(_, rule)| rule.include)
                && folder_state(&setup.keep.all(), path) == FolderState::Temporary
                && std::fs::symlink_metadata(places.at_home(path)).is_ok()
        });
        lost.cloned().collect()
    }
}

/// One of the two folders with copies: what all computers have in common, or what is only for this one.
struct Layer {
    /// In the repository.
    folder: PathBuf,
    /// Whose entries count here.
    computer: Option<String>,
    /// All entries of this layer, whether they win on this computer or not.
    rules: BTreeMap<String, FileRule>,
}

struct Included<'a> {
    places: &'a Places,
    loaded: &'a Loaded,
    /// The entries that count on this computer.
    entries: Vec<FileEntry>,
    layers: Vec<Layer>,
}

/// What becomes of a copy in the repository.
#[derive(Debug, PartialEq)]
enum Fate {
    /// It isn't about this computer, or the file has never been here.
    Stays,
    /// Nobody includes it any more, or the owner deleted the file.
    Goes,
    /// The file isn't here yet, or the last start of the computer has cleared it away.
    IsMissing,
}

impl<'a> Included<'a> {
    fn of(places: &'a Places, loaded: &'a Loaded) -> Result<Included<'a>> {
        let known = loaded.known();
        let entries = loaded.profile.file_entries(known)?;
        let rules = |entries: &[FileEntry]| -> BTreeMap<String, FileRule> {
            entries
                .iter()
                .map(|entry| (entry.path.clone(), entry.rule))
                .collect()
        };
        let mut layers = vec![Layer {
            folder: places.active().join("home"),
            computer: None,
            rules: rules(&loaded.profile.file_entries(None)?),
        }];
        if let Some(name) = known
            && doma_profile::host_of(loaded.profile.root()).is_none()
        {
            let own: Vec<FileEntry> = entries
                .iter()
                .filter(|entry| entry.computer.is_some())
                .cloned()
                .collect();
            layers.push(Layer {
                folder: places.active().join("hosts").join(name).join("home"),
                computer: Some(name.to_owned()),
                rules: rules(&own),
            });
        }
        Ok(Included {
            places,
            loaded,
            entries,
            layers,
        })
    }

    /// The entry that decides about a file here, if it includes the file as it is.
    fn entry(&self, path: &str) -> Option<&FileEntry> {
        let (closest, rule) = file_rule(&self.loaded.setup.files, path)?;
        let entry = self.entries.iter().find(|entry| entry.path == closest)?;
        (rule.include && !rule.encrypted).then_some(entry)
    }

    /// Every file in the home folder that an entry of this layer includes.
    fn files<'b>(&'b self, layer: &'b Layer) -> impl Iterator<Item = (String, DirEntry)> + 'b {
        let entries = self.entries.iter().filter(move |entry| {
            entry.computer == layer.computer && entry.rule.include && !entry.rule.encrypted
        });
        entries.flat_map(move |entry| {
            walk(&self.places.at_home(&entry.path), self.places).filter_map(move |found| {
                let path = self.places.from_home(found.path())?;
                let closest = self.entry(&path)?;
                (closest.path == entry.path).then_some((path, found))
            })
        })
    }

    fn fate(&self, layer: &Layer, path: &str, seen: &Seen, now: &str) -> Fate {
        let included =
            file_rule(&layer.rules, path).is_some_and(|(_, rule)| rule.include && !rule.encrypted);
        if !included {
            return Fate::Goes;
        }
        let Some(entry) = self.entry(path) else {
            return Fate::Stays;
        };
        if entry.computer != layer.computer {
            return Fate::Stays;
        }
        let exists = |path: &str| std::fs::symlink_metadata(self.places.at_home(path)).is_ok();
        if exists(path) {
            // As a file it was copied a moment ago. Anything else, such as a folder, has taken its place.
            let about = std::fs::symlink_metadata(self.places.at_home(path));
            return match about.is_ok_and(|about| about.is_file() || about.is_symlink()) {
                true => Fate::Stays,
                false => Fate::Goes,
            };
        }
        let Some(last) = seen.here.get(path) else {
            return Fate::IsMissing;
        };
        let kept = folder_state(&self.loaded.setup.keep.all(), path) != FolderState::Temporary;
        if !kept && last != now {
            return Fate::IsMissing;
        }
        // If everything that an entry stands for is gone, it may only have moved, by a program that knows nothing of
        // Doma. The owner hears about it, and the copy stays.
        if exists(&entry.path) {
            Fate::Goes
        } else {
            Fate::Stays
        }
    }

    /// Whether another computer has left this file out of the repository, and nobody has written to it here since. A
    /// folder's entry still covers it, but doesn't bring it back. An entry of its own does.
    fn was_left_out(&self, path: &str, now: Option<Stamp>, seen: &Seen) -> bool {
        let below = path.trim_start_matches("~/");
        let has_copy = |layer: &Layer| std::fs::symlink_metadata(layer.folder.join(below)).is_ok();
        now.is_some()
            && seen.copied.get(path) == now.as_ref()
            && !self.layers.iter().any(has_copy)
            && self.entry(path).is_some_and(|entry| entry.path != path)
    }

    /// Entries whose file or folder was here and is gone.
    fn gone(&self, seen: &Seen) -> Vec<String> {
        let was_here = |entry: &FileEntry| {
            let inside = format!("{}/", entry.path);
            seen.here
                .keys()
                .any(|path| *path == entry.path || path.starts_with(&inside))
        };
        self.entries
            .iter()
            .filter(|entry| entry.rule.include)
            .filter(|entry| {
                std::fs::symlink_metadata(self.places.at_home(&entry.path)).is_err()
                    && was_here(entry)
            })
            .map(|entry| entry.path.clone())
            .collect()
    }
}

/// Files and links in a folder, or the one file that this is. Never follows a link.
fn walk(place: &Path, places: &Places) -> impl Iterator<Item = DirEntry> + use<> {
    let (profile, state) = (places.profile.clone(), places.state.clone());
    WalkDir::new(place)
        .follow_links(false)
        .follow_root_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(move |found| {
            // The history of a repository stays behind. Doma's own folders would go into themselves.
            !found.file_name().eq_ignore_ascii_case(".git")
                && found.path() != profile
                && found.path() != state
        })
        .filter_map(|found| match found {
            Ok(found) => Some(found),
            Err(error) => {
                let missing = error
                    .io_error()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound);
                if !missing {
                    tracing::warn!("An included file can't be read: {error}");
                }
                None
            }
        })
        .filter(|found| {
            let kind = found.file_type();
            let name = found.file_name().as_encoded_bytes();
            // Sockets, pipes and devices have no content. Drafts are Doma's own.
            (kind.is_file() || kind.is_symlink()) && !name.starts_with(b".doma-")
        })
}

/// Brings the copies in the repository up to date. Returns the entries whose file is gone. **A protected file never gets a copy here,** because
/// these aren't encrypted. One from before stays as it is.
pub fn collect(
    writer: &Writer,
    loaded: &Loaded,
    seen: &mut Seen,
    held: &Held,
    left: &mut LeftOut,
) -> Result<Vec<String>> {
    let places = &writer.service.places;
    let included = Included::of(places, loaded)?;
    let any_copies = included.layers.iter().any(|layer| layer.folder.is_dir());
    if included.entries.is_empty() && !any_copies && seen.copied.is_empty() {
        return Ok(Vec::new());
    }
    let now = boot();
    let mut there = BTreeSet::new();
    let mut leave_out = |included: &Included, layer: &Layer, path: &str| {
        let entry = included.entry(path).map_or(path, |entry| &entry.path);
        let copy = layer.folder.join(path.trim_start_matches("~/"));
        if let Some(name) = name_of_place(held, places, entry, path) {
            *left.plain.entry(name).or_default() |= copy.symlink_metadata().is_ok();
        }
    };
    for layer in &included.layers {
        let mut copies = None;
        for (path, found) in included.files(layer) {
            let stamp = Stamp::of(found.path());
            let stays_out =
                seen.waiting.contains_key(&path) || included.was_left_out(&path, stamp, seen);
            if held.at(places, &path).is_some() {
                leave_out(&included, layer, &path);
            } else if !stays_out {
                let below = path.trim_start_matches("~/");
                let copied = match &copies {
                    Some(copies) => Ok(copies),
                    None => {
                        Copies::open(&layer.folder, &held.closed).map(|new| &*copies.insert(new))
                    }
                };
                let copied = copied.and_then(|copies| {
                    update(found.path(), copies, Path::new(below), &held.closed)
                });
                match copied {
                    Ok(true) => {
                        seen.here.insert(path.clone(), now.clone());
                        seen.copied.extend(stamp.map(|stamp| (path.clone(), stamp)));
                    }
                    // Its name leads there only since a moment ago.
                    Ok(false) => leave_out(&included, layer, &path),
                    Err(error) => tracing::warn!("{path} can't go into the repository: {error}"),
                }
            }
            there.insert(path);
        }
        for copy in walk(&layer.folder, places) {
            let Some(path) = name_of(&layer.folder, copy.path()) else {
                continue;
            };
            match included.fate(layer, &path, seen, &now) {
                Fate::Goes => {
                    let below = Path::new(path.trim_start_matches("~/"));
                    Copies::open(&layer.folder, &held.closed)
                        .and_then(|copies| copies.remove(below))
                        .map_err(Failure::io(copy.path()))?;
                    seen.here.remove(&path);
                    seen.copied.remove(&path);
                }
                Fate::IsMissing if held.at(places, &path).is_some() => {
                    let entry = included.entry(&path).map_or(&*path, |entry| &entry.path);
                    left.not_here
                        .extend(name_of_place(held, places, entry, &path));
                }
                Fate::IsMissing | Fate::Stays => {}
            }
        }
    }
    // What is neither here nor in the repository is nobody's business any more.
    seen.copied.retain(|path, _| {
        there.contains(path)
            || std::fs::symlink_metadata(places.at_home(path)).is_ok()
            || included.layers.iter().any(|layer| {
                let copy = layer.folder.join(path.trim_start_matches("~/"));
                std::fs::symlink_metadata(copy).is_ok()
            })
    });
    Ok(included.gone(seen))
}

/// A copy in the repository, for writing it into the home folder.
enum Copy {
    Link(PathBuf),
    File(File),
}

impl Copy {
    /// Any program can change what is there, so this opens it once and without a link on the way.
    fn open(layer: &Layer, copy: &DirEntry, closed: &Closed) -> io::Result<Copy> {
        if copy.file_type().is_symlink() {
            return std::fs::read_link(copy.path()).map(Copy::Link);
        }
        let below = copy.path().strip_prefix(&layer.folder);
        let below = below.map_err(io::Error::other)?;
        open_in(&layer.folder, below, closed).map(Copy::File)
    }

    /// All of it, and its hash. For a protected place, only what was looked at is written.
    fn read(&self) -> io::Result<(String, Vec<u8>)> {
        let bytes = match self {
            Copy::Link(target) => target.as_os_str().as_bytes().to_vec(),
            Copy::File(file) => {
                let mut bytes = Vec::new();
                { file }.read_to_end(&mut bytes)?;
                bytes
            }
        };
        let is_link = matches!(self, Copy::Link(_));
        Ok((held::hash(is_link, &bytes), bytes))
    }
}

/// What the repository has for these files of the home folder, by their hashes.
pub fn hashes(
    places: &Places,
    loaded: &Loaded,
    closed: &Closed,
    is_wanted: &dyn Fn(&str) -> bool,
) -> Result<BTreeMap<String, String>> {
    let included = Included::of(places, loaded)?;
    let mut found = BTreeMap::new();
    for layer in &included.layers {
        for copy in walk(&layer.folder, places) {
            let Some(path) = name_of(&layer.folder, copy.path()) else {
                continue;
            };
            let entry = included.entry(&path);
            if entry.is_none_or(|entry| entry.computer != layer.computer) || !is_wanted(&path) {
                continue;
            }
            match Copy::open(layer, &copy, closed).and_then(|copy| copy.read()) {
                Ok((hash, _)) => _ = found.insert(path, hash),
                Err(error) => tracing::warn!("{path} can't be read in the repository: {error}"),
            }
        }
    }
    for (path, hash) in secrets::hashes(places, &loaded.computer, is_wanted)? {
        found.entry(path).or_insert(hash);
    }
    Ok(found)
}

/// Writes included files into the home folder that aren't there yet: on a new computer, and those that a start of the
/// computer has cleared away. Never replaces anything.
pub fn place(writer: &Writer, loaded: &Loaded, held: &mut Held) -> Result<Vec<String>> {
    let places = &writer.service.places;
    let included = Included::of(places, loaded)?;
    let mut seen = Seen::read(places);
    let now = boot();
    let home = Home::open(&places.home, &held.closed)?;
    let with_the_owner = Home::with_the_owner(&places.home)?;
    let kept = loaded.setup.keep.all();
    let mut placed = Vec::new();
    let mut arrived = Vec::new();
    for layer in &included.layers {
        for copy in walk(&layer.folder, places) {
            let Some(path) = name_of(&layer.folder, copy.path()) else {
                continue;
            };
            if included.fate(layer, &path, &seen, &now) != Fate::IsMissing {
                continue;
            }
            let from = "from your repository";
            let copy = match Copy::open(layer, &copy, &held.closed) {
                Ok(copy) => copy,
                Err(error) => {
                    tracing::warn!("{path} can't be read in the repository: {error}");
                    continue;
                }
            };
            let is_protected = held.at(places, &path).is_some();
            let done = if is_protected {
                let (hash, bytes) = copy.read().map_err(Failure::io(&path))?;
                if !held.expects(&path, &hash) {
                    continue;
                }
                let content = match &copy {
                    Copy::Link(target) => Content::Link(target),
                    Copy::File(_) => Content::Bytes {
                        bytes: &bytes,
                        mode: 0o600,
                    },
                };
                with_the_owner.put(&path, content, from)
            } else {
                match &copy {
                    Copy::Link(target) => home.put(&path, Content::Link(target), from),
                    Copy::File(file) => home.put(&path, Content::File(file), from),
                }
            };
            match done {
                Ok(Placed::InTheWay) => {
                    tracing::warn!("{path} has no place here, because something is in the way.");
                }
                Ok(Placed::Protected) => {
                    tracing::warn!("{path} stays in the repository, because it is protected here.");
                }
                Ok(_) => {
                    // Until it is really here, the owner's word about it holds.
                    if is_protected && folder_state(&kept, &path) != FolderState::Temporary {
                        arrived.push(Include::Arrived { path: path.clone() });
                    }
                    seen.here.insert(path.clone(), now.clone());
                    placed.push(path);
                }
                Err(failure) => tracing::warn!("{path} can't be written: {failure}"),
            }
        }
    }
    let opened = secrets::open_agreed(places, &loaded.computer, held);
    let opened = opened.unwrap_or_else(|failure| {
        tracing::warn!("Encrypted files stay in the repository: {failure}");
        Vec::new()
    });
    for path in opened {
        if folder_state(&kept, &path) != FolderState::Temporary {
            arrived.push(Include::Arrived { path: path.clone() });
        }
        crate::written::note(&path);
        placed.push(path);
    }
    held.say(writer.service, arrived);
    if !placed.is_empty() {
        seen.write(places)?;
    }
    Ok(placed)
}

/// When the service starts: everything that belongs in the home folder and isn't there.
pub fn settle(service: &Service) -> Result<()> {
    let writer = service.write()?;
    let mut held = Held::now(service);
    if let Now::Good(loaded) = service.now() {
        held.begin(&writer, &loaded);
    }
    // First what the last Get changes didn't get to. That is known even if only a newer Doma can read the profile.
    let (_, mut news) = arrivals::bring_in(&writer, &mut held)?;
    if let Now::Good(loaded) = service.now() {
        news |= !place(&writer, &loaded, &mut held)?.is_empty();
    }
    if news {
        service.tell(News::Status);
    }
    Ok(())
}

/// Removes drafts from the profile folder. Doma gives a file its name once it is complete, so these are what is left of
/// a program that was killed. Nobody else writes while this has the writer.
pub fn sweep(writer: &Writer) {
    let drafts = WalkDir::new(writer.service.places.active())
        .into_iter()
        .filter_entry(|found| found.depth() == 0 || found.file_name() != ".git")
        .flatten()
        .filter(|found| {
            let name = found.file_name().as_encoded_bytes();
            found.file_type().is_file() && name.starts_with(b".doma-")
        });
    for draft in drafts {
        if let Err(error) = std::fs::remove_file(draft.path()) {
            tracing::warn!("{}: {error}", draft.path().display());
        }
    }
}

/// Puts encrypted files that this computer can read and doesn't have into the home folder. Never replaces one.
pub fn open_secrets(here: Here, held: &Held) {
    let own = here
        .places
        .active()
        .join("hosts")
        .join(here.computer)
        .join("secrets");
    if !here.places.active().join("secrets").is_dir() && !own.is_dir() {
        return;
    }
    match secrets::open_files(here, held) {
        Ok(differ) if differ.is_empty() => {}
        Ok(differ) => tracing::info!(
            "Other files stay in place of encrypted ones: {}",
            differ.join(", ")
        ),
        Err(failure) => tracing::warn!("Encrypted files stay closed: {failure}"),
    }
}

/// Remembers that these files are here now, after something else than [`place`] has written them.
pub fn are_here(places: &Places, paths: impl IntoIterator<Item = String>) -> Result<()> {
    let mut seen = Seen::read(places);
    let before = seen.clone();
    paths.into_iter().for_each(|path| seen.is_here(&path));
    if seen == before {
        return Ok(());
    }
    seen.write(places)
}

fn name_of(folder: &Path, copy: &Path) -> Option<String> {
    Some(format!("~/{}", copy.strip_prefix(folder).ok()?.to_str()?))
}

/// `home/` in the repository, or that of one computer. Any program can put a link in there, so everything is reached
/// through folders that are open, one after the other.
struct Copies {
    folder: OwnedFd,
    above: OwnedFd,
    name: std::ffi::OsString,
}

/// Opens a folder in another one. A file or link with its name goes, and if it isn't there, it is made.
fn enter(folder: &OwnedFd, name: &OsStr) -> io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let open = || rustix::fs::openat(folder, name, flags, Mode::empty());
    match open() {
        Ok(found) => return Ok(found),
        Err(Errno::NOENT) => {}
        Err(Errno::LOOP | Errno::NOTDIR) => rustix::fs::unlinkat(folder, name, AtFlags::empty())?,
        Err(error) => return Err(error.into()),
    }
    match rustix::fs::mkdirat(folder, name, Mode::from_raw_mode(0o755)) {
        Ok(()) | Err(Errno::EXIST) => Ok(open()?),
        Err(error) => Err(error.into()),
    }
}

impl Copies {
    /// Makes the folder if it isn't there. Refuses one that a link has led into a protected place.
    fn open(folder: &Path, closed: &Closed) -> io::Result<Copies> {
        let refused = || io::Error::other("your profile leads into a protected folder");
        let (Some(above), Some(name)) = (folder.parent(), folder.file_name()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        if closed.at(folder).is_some() {
            return Err(refused());
        }
        std::fs::create_dir_all(above)?;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let above = rustix::fs::openat(CWD, above, flags, Mode::empty())?;
        if closed.below(&above, name)?.is_some() {
            return Err(refused());
        }
        Ok(Copies {
            folder: enter(&above, name)?,
            above,
            name: name.to_owned(),
        })
    }

    /// A folder in it. `None` if it isn't there, or if a link or a file has its name.
    fn existing(&self, below: &Path) -> io::Result<Option<OwnedFd>> {
        let below = match below.as_os_str().is_empty() {
            true => Path::new("."),
            false => below,
        };
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let resolve = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS;
        match rustix::fs::openat2(&self.folder, below, flags, Mode::empty(), resolve) {
            Ok(found) => Ok(Some(found)),
            Err(Errno::NOENT | Errno::LOOP | Errno::NOTDIR) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The same, and makes it. Whatever is in the way goes.
    fn make(&self, below: &Path) -> io::Result<OwnedFd> {
        let mut folder = self.folder.try_clone()?;
        for name in below.components() {
            folder = enter(&folder, name.as_os_str())?;
        }
        Ok(folder)
    }

    /// Removes a copy, and the folders that are empty without it.
    fn remove(&self, below: &Path) -> io::Result<()> {
        let gone = |below: &Path, flags| -> io::Result<bool> {
            let (Some(above), Some(name)) = (below.parent(), below.file_name()) else {
                return Ok(false);
            };
            let Some(folder) = self.existing(above)? else {
                return Ok(false);
            };
            match rustix::fs::unlinkat(&folder, name, flags) {
                Ok(()) => Ok(true),
                Err(Errno::NOTEMPTY | Errno::EXIST | Errno::NOENT) => Ok(false),
                Err(error) => Err(error.into()),
            }
        };
        gone(below, AtFlags::empty())?;
        for folder in below.ancestors().skip(1) {
            // The first one that still holds something ends this.
            if folder.as_os_str().is_empty() {
                let _ = rustix::fs::unlinkat(&self.above, &self.name, AtFlags::REMOVEDIR);
            } else if !gone(folder, AtFlags::REMOVEDIR).unwrap_or(false) {
                break;
            }
        }
        Ok(())
    }
}

/// Makes the copy the same as the file, if it isn't. `false`: the file is protected, whatever its name says, and nothing
/// was copied.
fn update(file: &Path, copies: &Copies, below: &Path, closed: &Closed) -> io::Result<bool> {
    let above = below.parent().unwrap_or(Path::new(""));
    let name = below.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let about = std::fs::symlink_metadata(file)?;
    let folder = copies.existing(above)?;
    let there = folder.as_ref().map(|folder| way(folder, name));
    let there = there.and_then(|place| Some((place.symlink_metadata().ok()?, place)));
    if about.is_symlink() {
        let target = std::fs::read_link(file)?;
        let is_same = |place: &Path| std::fs::read_link(place).is_ok_and(|there| there == target);
        if !there.is_some_and(|(about, place)| about.is_symlink() && is_same(&place)) {
            // The path is good for as long as the folder is open.
            let (_folder, place) = cleared(copies, above, name)?;
            if place.symlink_metadata().is_ok() {
                std::fs::remove_file(&place)?;
            }
            std::os::unix::fs::symlink(target, &place)?;
        }
        return Ok(true);
    }
    if let Some((there, place)) = there.filter(|(about, _)| about.is_file()) {
        let program = |about: &Metadata| about.mode() & 0o100 != 0;
        let alike = there.len() == about.len() && program(&there) == program(&about);
        // A copy gets the time of its file. If both are still the same, and the copy was made well after the file last
        // changed, nobody has written to either. The clock of a file system only ticks every few milliseconds.
        let changed = |about: &Metadata| {
            i128::from(about.ctime()) * 1_000_000_000 + i128::from(about.ctime_nsec())
        };
        if alike
            && (there.mtime(), there.mtime_nsec()) == (about.mtime(), about.mtime_nsec())
            && changed(&there) - changed(&about) > TICK
        {
            return Ok(true);
        }
        if alike {
            let mut from = open(file)?;
            if closed.opened(&from)?.is_some() {
                return Ok(false);
            }
            if same_bytes(&mut from, &mut open(&place)?)? {
                // Only the time was different. The next look is a short one.
                set_time(&open(&place)?, &about)?;
                return Ok(true);
            }
        }
    }
    let (folder, place) = cleared(copies, above, name)?;
    for _ in 0..TRIES {
        let from = open(file)?;
        // Only now is it sure which file this is.
        if closed.opened(&from)?.is_some() {
            return Ok(false);
        }
        let before = from.metadata()?;
        let mode = if before.mode() & 0o100 != 0 {
            0o755
        } else {
            0o644
        };
        let draft = tempfile::Builder::new()
            .prefix(".doma-")
            .permissions(std::fs::Permissions::from_mode(mode))
            .tempfile_in(way(&folder, OsStr::new("")))?;
        copy(&from, draft.as_file())?;
        let after = std::fs::symlink_metadata(file)?;
        let stamp =
            |about: &Metadata| (about.ino(), about.len(), about.mtime(), about.mtime_nsec());
        if stamp(&before) != stamp(&after) {
            continue;
        }
        set_time(draft.as_file(), &before)?;
        draft.persist(&place).map_err(|error| error.error)?;
        return Ok(true);
    }
    Err(io::Error::other("a program keeps writing to it"))
}

/// Opens a file for one look at it, or to set its time. The owner of a file can do that also if it is only readable.
fn set_time(file: &File, like: &Metadata) -> io::Result<()> {
    let time = Timespec {
        tv_sec: like.mtime(),
        tv_nsec: like.mtime_nsec(),
    };
    let times = Timestamps {
        last_access: time,
        last_modification: time,
    };
    Ok(futimens(file, &times)?)
}

/// Makes room for a copy, and says where it goes. Whatever is in the way goes: a file or link with the name of a folder, or
/// a folder with the name of the file. The path is good for as long as the folder is open.
fn cleared(copies: &Copies, above: &Path, name: &OsStr) -> io::Result<(OwnedFd, PathBuf)> {
    let folder = copies.make(above)?;
    let place = way(&folder, name);
    match std::fs::symlink_metadata(&place) {
        Ok(about) if about.is_dir() => std::fs::remove_dir_all(&place)?,
        Ok(about) if about.is_symlink() => std::fs::remove_file(&place)?,
        _ => {}
    }
    Ok((folder, place))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_guard::files::Rules;

    fn copies(folder: &Path) -> Copies {
        Copies::open(folder, &Closed::default()).unwrap()
    }

    #[test]
    fn a_copy_never_leaves_the_repository() {
        let folder = tempfile::tempdir().unwrap();
        let at = |path: &str| folder.path().join(path);
        for path in ["repo/home", "outside", "home/x"] {
            std::fs::create_dir_all(at(path)).unwrap();
        }
        std::fs::write(at("outside/b.txt"), "mine").unwrap();
        std::fs::write(at("home/x/a.txt"), "mine").unwrap();
        let link = || std::os::unix::fs::symlink(at("outside"), at("repo/home/x")).unwrap();
        link();
        let top = copies(&at("repo/home"));
        top.remove(Path::new("x/b.txt")).unwrap();
        assert!(
            at("outside/b.txt").exists(),
            "nothing goes through a link either"
        );
        let none = Closed::default();
        assert!(update(&at("home/x/a.txt"), &top, Path::new("x/a.txt"), &none).unwrap());
        assert!(!at("outside/a.txt").exists());
        assert_eq!(
            std::fs::read_to_string(at("repo/home/x/a.txt")).unwrap(),
            "mine"
        );
        top.remove(Path::new("x/a.txt")).unwrap();
        assert!(!at("repo/home").exists() && at("repo").exists());
    }

    #[test]
    fn a_copy_follows_its_file() {
        let folder = tempfile::tempdir().unwrap();
        let (file, top) = (folder.path().join("run.sh"), folder.path().join("home"));
        let place = top.join("bin/run.sh");
        let none = Closed::default();
        let go = || assert!(update(&file, &copies(&top), Path::new("bin/run.sh"), &none).unwrap());
        std::fs::write(&file, "one").unwrap();
        go();
        let inode = std::fs::metadata(&place).unwrap().ino();
        go();
        assert_eq!(
            std::fs::metadata(&place).unwrap().ino(),
            inode,
            "nothing to do"
        );
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        go();
        let mode = std::fs::metadata(&place).unwrap().mode();
        assert_ne!(mode & 0o100, 0, "it can be run, too");
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink("elsewhere", &file).unwrap();
        go();
        assert_eq!(std::fs::read_link(&place).unwrap(), Path::new("elsewhere"));
    }

    /// As if a program had put a link there since somebody looked.
    #[test]
    fn whats_behind_a_name_counts_once_it_is_open() {
        let folder = tempfile::tempdir().unwrap();
        let at = |path: &str| folder.path().join(path);
        std::fs::create_dir_all(at(".ssh")).unwrap();
        std::fs::write(at(".ssh/id"), "the key").unwrap();
        std::os::unix::fs::symlink(".ssh", at("x")).unwrap();
        let closed = Closed::new(&Rules::default(), &[], folder.path());
        let top = copies(&at("repo/home"));
        assert!(!update(&at("x/id"), &top, Path::new("x/id"), &closed).unwrap());
        // With a copy that looks like it, for whoever wants to know what is in there.
        std::fs::create_dir_all(at("repo/home/x")).unwrap();
        std::fs::write(at("repo/home/x/id"), "the kex").unwrap();
        assert!(!update(&at("x/id"), &top, Path::new("x/id"), &closed).unwrap());
        assert_eq!(
            std::fs::read_to_string(at("repo/home/x/id")).unwrap(),
            "the kex"
        );
        // The repository itself leads there.
        std::fs::remove_dir_all(at("repo")).unwrap();
        std::os::unix::fs::symlink(".ssh", at("repo")).unwrap();
        assert!(Copies::open(&at("repo/home"), &closed).is_err());
        assert!(!at(".ssh/home").exists());
    }

    #[test]
    fn what_stays_out_is_said_in_plain_words() {
        let mut left = LeftOut::default();
        assert!(left.sentences().is_empty());
        left.plain.insert("~/.config/gh".into(), false);
        assert_eq!(
            left.sentences(),
            [
                "~/.config/gh is protected, so no copy goes into your repository. To include it, turn on Encrypted for it in Explorer."
            ]
        );
        for name in ["~/.ssh/a", "~/.ssh/b", "~/.ssh/c"] {
            left.sealed.insert(name.into(), true);
        }
        left.not_here.insert("~/.netrc".into());
        assert!(left.is_out_of_date());
        assert_eq!(
            left.sentences(),
            [
                "~/.ssh/a and 2 more are protected now, so the encrypted copies in your repository no longer follow them and are out of date. To update them, turn Encrypted off and on again for them in Explorer.",
                "~/.config/gh is protected, so no copy goes into your repository. To include it, turn on Encrypted for it in Explorer.",
                "~/.netrc from your repository isn't here. It is protected, and Doma writes nothing there without you."
            ]
        );
    }
}
