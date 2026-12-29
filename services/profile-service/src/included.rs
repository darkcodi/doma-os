//! Files of the owner that are in the repository, too (docs/PROFILES.md, "Files in your repository").
//!
//! The truth is the file in the home folder. `home/` in the repository holds a copy of what was last committed or
//! received, and everything that compares or commits brings these copies up to date first. Encrypted files are the
//! business of [`crate::others`].

use crate::arrivals;
use crate::error::{Failure, Result};
use crate::others::place::{Content, Home, Placed, copy, open, same_bytes};
use crate::others::{Here, secrets};
use crate::places::{Places, boot, write_whole};
use crate::service::{Loaded, News, Now, Service, Writer};
use doma_history::FileChange;
use doma_profile::{FileEntry, FileRule, FolderState, Setup, file_rule, folder_state};
use rustix::fs::{Timespec, Timestamps, futimens};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, Metadata};
use std::io;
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
}

impl Seen {
    fn path(places: &Places) -> PathBuf {
        places.state.join("files.json")
    }

    pub fn read(places: &Places) -> Seen {
        let text = std::fs::read(Seen::path(places)).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    pub fn write(&self, places: &Places) -> Result<()> {
        write_whole(&Seen::path(places), &serde_json::to_vec(self)?)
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

/// Brings the copies in the repository up to date. Returns the entries whose file is gone.
pub fn collect(writer: &Writer, loaded: &Loaded, seen: &mut Seen) -> Result<Vec<String>> {
    let places = &writer.service.places;
    let included = Included::of(places, loaded)?;
    let any_copies = included.layers.iter().any(|layer| layer.folder.is_dir());
    if included.entries.is_empty() && !any_copies && seen.copied.is_empty() {
        return Ok(Vec::new());
    }
    let now = boot();
    let mut there = BTreeSet::new();
    for layer in &included.layers {
        for (path, found) in included.files(layer) {
            let stamp = Stamp::of(found.path());
            let stays_out =
                seen.waiting.contains_key(&path) || included.was_left_out(&path, stamp, seen);
            if !stays_out {
                let below = path.trim_start_matches("~/");
                match update(found.path(), &layer.folder, Path::new(below)) {
                    Ok(()) => {
                        seen.here.insert(path.clone(), now.clone());
                        seen.copied.extend(stamp.map(|stamp| (path.clone(), stamp)));
                    }
                    Err(error) => tracing::warn!("{path} can't go into the repository: {error}"),
                }
            }
            there.insert(path);
        }
        for copy in walk(&layer.folder, places) {
            let Some(path) = name_of(&layer.folder, copy.path()) else {
                continue;
            };
            if included.fate(layer, &path, seen, &now) == Fate::Goes {
                remove(&layer.folder, copy.path()).map_err(Failure::io(copy.path()))?;
                seen.here.remove(&path);
                seen.copied.remove(&path);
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

/// Writes included files into the home folder that aren't there yet: on a new computer, and those that a start of the
/// computer has cleared away. Never replaces anything.
pub fn place(writer: &Writer, loaded: &Loaded) -> Result<Vec<String>> {
    let places = &writer.service.places;
    let included = Included::of(places, loaded)?;
    let mut seen = Seen::read(places);
    let now = boot();
    let home = Home::open(&places.home)?;
    let mut placed = Vec::new();
    for layer in &included.layers {
        for copy in walk(&layer.folder, places) {
            let Some(path) = name_of(&layer.folder, copy.path()) else {
                continue;
            };
            if included.fate(layer, &path, &seen, &now) != Fate::IsMissing {
                continue;
            }
            let target;
            let content = if copy.file_type().is_symlink() {
                target = std::fs::read_link(copy.path()).map_err(Failure::io(copy.path()))?;
                Content::Link(&target)
            } else {
                Content::File(copy.path())
            };
            match home.put(&path, content, "from your repository") {
                Ok(Placed::InTheWay) => {
                    tracing::warn!("{path} has no place here, because something is in the way.");
                }
                Ok(_) => {
                    seen.here.insert(path.clone(), now.clone());
                    placed.push(path);
                }
                Err(failure) => tracing::warn!("{path} can't be written: {failure}"),
            }
        }
    }
    if !placed.is_empty() {
        seen.write(places)?;
    }
    Ok(placed)
}

/// When the service starts: everything that belongs in the home folder and isn't there.
pub fn settle(service: &Service) -> Result<()> {
    let writer = service.write()?;
    // First what the last Get changes didn't get to. That is known even if only a newer Doma can read the profile.
    let (_, mut news) = arrivals::bring_in(&writer)?;
    if let Now::Good(loaded) = service.now() {
        news |= !place(&writer, &loaded)?.is_empty();
    }
    if news {
        service.tell(News::Status);
    }
    Ok(())
}

/// Removes drafts from the profile folder. Doma gives a file its name once it is complete, so these are what is left of
/// a program that was killed. Nobody else writes while this has the writer.
pub fn sweep(writer: &Writer) {
    let drafts = WalkDir::new(&writer.service.places.active())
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
pub fn open_secrets(here: Here) {
    let own = here
        .places
        .active()
        .join("hosts")
        .join(here.computer)
        .join("secrets");
    if !here.places.active().join("secrets").is_dir() && !own.is_dir() {
        return;
    }
    match secrets::open_files(here) {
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

/// Removes a copy, and the folders that are empty without it.
fn remove(top: &Path, copy: &Path) -> io::Result<()> {
    std::fs::remove_file(copy)?;
    for folder in copy.ancestors().skip(1) {
        // The first one that still holds something ends this.
        if !folder.starts_with(top) || std::fs::remove_dir(folder).is_err() {
            break;
        }
    }
    Ok(())
}

/// Makes the copy the same as the file, if it isn't.
fn update(file: &Path, top: &Path, below: &Path) -> io::Result<()> {
    let place = top.join(below);
    let about = std::fs::symlink_metadata(file)?;
    let there = std::fs::symlink_metadata(&place).ok();
    if about.is_symlink() {
        let target = std::fs::read_link(file)?;
        let same = there.is_some_and(|there| there.is_symlink())
            && std::fs::read_link(&place).is_ok_and(|there| there == target);
        if !same {
            clear(top, below)?;
            if there_is_a_file(&place) {
                std::fs::remove_file(&place)?;
            }
            std::os::unix::fs::symlink(target, &place)?;
        }
        return Ok(());
    }
    let there = there.filter(Metadata::is_file);
    if let Some(there) = &there {
        let program = |about: &Metadata| about.mode() & 0o100 != 0;
        let alike = there.len() == about.len() && program(there) == program(&about);
        // A copy gets the time of its file. If both are still the same, and the copy was made well after the file last
        // changed, nobody has written to either. The clock of a file system only ticks every few milliseconds.
        let changed = |about: &Metadata| {
            i128::from(about.ctime()) * 1_000_000_000 + i128::from(about.ctime_nsec())
        };
        if alike
            && (there.mtime(), there.mtime_nsec()) == (about.mtime(), about.mtime_nsec())
            && changed(there) - changed(&about) > TICK
        {
            return Ok(());
        }
        if alike && same_bytes(&mut open(file)?, &mut open(&place)?)? {
            // Only the time was different. The next look is a short one.
            return set_time(&File::options().append(true).open(&place)?, &about);
        }
    }
    clear(top, below)?;
    let folder = place.parent().unwrap_or(top);
    for _ in 0..TRIES {
        let from = open(file)?;
        let before = from.metadata()?;
        let mode = if before.mode() & 0o100 != 0 {
            0o755
        } else {
            0o644
        };
        let draft = tempfile::Builder::new()
            .prefix(".doma-")
            .permissions(std::fs::Permissions::from_mode(mode))
            .tempfile_in(folder)?;
        copy(from, draft.as_file())?;
        let after = std::fs::symlink_metadata(file)?;
        let stamp =
            |about: &Metadata| (about.ino(), about.len(), about.mtime(), about.mtime_nsec());
        if stamp(&before) != stamp(&after) {
            continue;
        }
        set_time(draft.as_file(), &before)?;
        draft.persist(&place).map_err(|error| error.error)?;
        return Ok(());
    }
    Err(io::Error::other("a program keeps writing to it"))
}

fn there_is_a_file(place: &Path) -> bool {
    std::fs::symlink_metadata(place).is_ok()
}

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

/// Makes room for a copy. Whatever is in the way goes: a file or link with the name of a folder, or a folder with the
/// name of the file. A link must not lead the copy out of the repository.
fn clear(top: &Path, below: &Path) -> io::Result<()> {
    let mut place = top.to_owned();
    let folders = below.parent().into_iter().flat_map(Path::components);
    let mut names = vec![None];
    names.extend(folders.map(Some));
    for name in names {
        if let Some(name) = name {
            place.push(name);
        }
        match std::fs::symlink_metadata(&place) {
            Ok(about) if about.is_dir() => continue,
            Ok(_) => std::fs::remove_file(&place)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        std::fs::create_dir_all(&place)?;
    }
    let place = top.join(below);
    match std::fs::symlink_metadata(&place) {
        Ok(about) if about.is_dir() => std::fs::remove_dir_all(&place),
        Ok(about) if about.is_symlink() => std::fs::remove_file(&place),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_never_leaves_the_repository() {
        let folder = tempfile::tempdir().unwrap();
        let at = |path: &str| folder.path().join(path);
        for path in ["repo/home", "outside", "home/x"] {
            std::fs::create_dir_all(at(path)).unwrap();
        }
        std::os::unix::fs::symlink(at("outside"), at("repo/home/x")).unwrap();
        std::fs::write(at("home/x/a.txt"), "mine").unwrap();
        update(&at("home/x/a.txt"), &at("repo/home"), Path::new("x/a.txt")).unwrap();
        assert!(!at("outside/a.txt").exists());
        assert_eq!(
            std::fs::read_to_string(at("repo/home/x/a.txt")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn a_copy_follows_its_file() {
        let folder = tempfile::tempdir().unwrap();
        let (file, top) = (folder.path().join("run.sh"), folder.path().join("home"));
        let place = top.join("bin/run.sh");
        let go = || update(&file, &top, Path::new("bin/run.sh")).unwrap();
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
        assert_eq!(std::fs::metadata(&place).unwrap().mode() & 0o777, 0o755);
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink("elsewhere", &file).unwrap();
        go();
        assert_eq!(std::fs::read_link(&place).unwrap(), Path::new("elsewhere"));
    }
}
