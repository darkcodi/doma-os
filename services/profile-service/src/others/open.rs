//! Reads somebody's profile and says what it would mean here. Nothing in it runs (docs/SECURITY.md, rule 2).

use super::copies::{self, Origin};
use super::use_here::Assets;
use super::{Here, save_as};
use crate::{Failure, Result};
use doma_bus::types::{Opened, SharedFile};
use doma_profile::{
    Activation, Difference, Profile, Schema, Scope, Setup, differences, is_official_build,
};
use doma_snapshot::{
    Build, Computer, Options, Snapshot, Source, parse_source, resolve_with, share,
};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The two lists that belong to a person's files, although they go along in a share.
const FOLDERS: &str = "keep.folders";
const FILES: &str = "files";
const LOCK: &str = "flake.lock";

/// Remembers what a source with several computers was pinned to while the owner chooses one. Otherwise a branch that
/// moves in between would show one version and open another.
#[derive(Debug, Default)]
pub struct Opener {
    asked: Mutex<Vec<(String, Source)>>,
    /// The folders of Doma builds on this computer, by the snapshot they went into. No profile can name such a folder.
    folders: Mutex<HashMap<String, String>>,
}

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing in here is ever half done.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a Doma build is called that has no other name.
const FOLDER: &str = "a folder on this computer";
/// More than anybody has open at the same time.
const MOST_ASKED: usize = 16;

impl Opener {
    /// Reads a profile from a file, folder, bundle, repository or link. With several computers in it and none chosen,
    /// the result has no snapshot and lists them. The source can also be a snapshot that is open already.
    ///
    /// `build` puts it together with another Doma build than the one it names.
    pub fn open(
        &self,
        here: Here,
        source: &str,
        computer: Option<&str>,
        build: Option<&str>,
    ) -> Result<Opened> {
        let argument = source.trim();
        if argument.starts_with("sha256-") {
            let snapshot = Snapshot::open(&here.places.snapshots(), argument)?;
            return self.open_again(here, &snapshot, build);
        }
        let mut asked = hold(&self.asked);
        let known = asked.iter().position(|(name, _)| name == argument);
        let pinned = match (computer, known) {
            (Some(_), Some(at)) => Some(asked.remove(at).1),
            _ => None,
        };
        drop(asked);
        let source = match pinned {
            Some(source) => source,
            None => parse(here, argument)?,
        };
        let options = Options {
            computer: computer.map_or(Computer::Ask, Computer::Named),
            build,
            ssh_key: here.ssh_key,
            // The files that came along stay what they were when the owner looked at them.
            along: Some(true),
            ..Options::default()
        };
        let store = here.places.snapshots();
        // On a new computer of the owner, their own repository is no choice between the others. This one gets what all of
        // them have, or what it had before.
        let is_new = |snapshot: &Snapshot| {
            here.profile.is_none() && computer.is_none() && is_the_owners_own(snapshot)
        };
        match resolve_with(&source, &store, &options) {
            Ok(mut snapshot) => {
                let of_another = |name: &str| name != here.computer;
                if is_new(&snapshot) && snapshot.computer.as_deref().is_some_and(of_another) {
                    let common = Options {
                        computer: Computer::Common,
                        ..options
                    };
                    snapshot = resolve_with(&snapshot.pinned_source(), &store, &common)?;
                }
                let snapshot = with_versions(here, snapshot)?;
                let opened = describe(here, &snapshot)?;
                if let (Some(folder), Build::Folder) = (build, snapshot.manifest()?.build) {
                    self.remember_build(&snapshot.id, folder);
                }
                Ok(opened)
            }
            Err(doma_snapshot::Error::ChooseComputer(computers)) => {
                let common = Options {
                    computer: Computer::Common,
                    ..options
                };
                let mut snapshot = resolve_with(&source, &store, &common)?;
                if is_new(&snapshot) {
                    if computers.iter().any(|name| name == here.computer) {
                        let named = Options {
                            computer: Computer::Named(here.computer),
                            ..common
                        };
                        snapshot = resolve_with(&snapshot.pinned_source(), &store, &named)?;
                    }
                    return describe(here, &with_versions(here, snapshot)?);
                }
                let mut asked = hold(&self.asked);
                asked.retain(|(name, _)| name != argument);
                if asked.len() == MOST_ASKED {
                    asked.remove(0);
                }
                asked.push((argument.to_owned(), snapshot.pinned_source()));
                Ok(Opened {
                    snapshot: String::new(),
                    computers,
                    differences: Vec::new(),
                    files: Vec::new(),
                    missing: Vec::new(),
                    wallpaper: None,
                    gone: Vec::new(),
                    ..describe(here, &snapshot)?
                })
            }
            Err(error) => Err(error.into()),
        }
    }

    /// What was opened before, put together with another Doma build. A branch or link leads to what it was then. A file or
    /// folder has to be unchanged, because the owner has seen it as it was.
    fn open_again(&self, here: Here, snapshot: &Snapshot, build: Option<&str>) -> Result<Opened> {
        let Some(build) = build else {
            return describe(here, snapshot);
        };
        let computer = snapshot.computer.as_deref();
        let source = snapshot.pinned_source();
        let with = |build: Option<&str>| {
            let options = Options {
                computer: computer.map_or(Computer::Common, Computer::Named),
                build,
                ssh_key: here.ssh_key,
                along: Some(true),
                ..Options::default()
            };
            with_versions(
                here,
                resolve_with(&source, &here.places.snapshots(), &options)?,
            )
        };
        // The address of anything else says exactly which version it was.
        let on_disk = matches!(
            source,
            Source::File { .. } | Source::Folder { .. } | Source::Bundle { .. }
        );
        if on_disk {
            let before = match snapshot.manifest()?.build {
                Build::Folder => Some(
                    self.build_folder(&snapshot.id)
                        .ok_or_else(|| copies::lost_build(snapshot))?,
                ),
                _ => {
                    let build = chosen_setup(snapshot)?.build;
                    (build != snapshot.setup.build).then_some(build)
                }
            };
            if with(before.as_deref())?.reference() != snapshot.reference() {
                return Err(Failure::new(
                    "changed",
                    format!(
                        "{} has changed since you opened it. Open it again.",
                        Origin::of(here.places, snapshot).source
                    ),
                ));
            }
        }
        let snapshot = with(Some(build))?;
        if snapshot.manifest()?.build == Build::Folder {
            self.remember_build(&snapshot.id, build);
        }
        describe(here, &snapshot)
    }

    pub fn remember_build(&self, snapshot: &str, folder: &str) {
        hold(&self.folders).insert(snapshot.to_owned(), folder.to_owned());
    }

    /// The folder on this computer that the Doma build of a snapshot was read from, if it was.
    pub fn build_folder(&self, snapshot: &str) -> Option<String> {
        hold(&self.folders).get(snapshot).cloned()
    }
}

/// Whether this is the private repository of the owner, which they open on a new computer. Its own settings say where
/// it is, and a share never has those.
pub(super) fn is_the_owners_own(snapshot: &Snapshot) -> bool {
    let place = |address: &str| match parse_source(address) {
        Ok(Source::Repository { url, .. } | Source::Link { url }) => {
            let url = url.trim_end_matches('/');
            Some(url.strip_suffix(".git").unwrap_or(url).to_owned())
        }
        _ => None,
    };
    let private = snapshot.setup.git.private.as_deref().and_then(place);
    let opened = match &snapshot.source {
        Source::Repository { url, .. } => place(url),
        _ => None,
    };
    private.is_some() && private == opened
}

/// A path, repository or link. A path has to be whole, because the service isn't in the folder of whoever asks.
fn parse(here: Here, argument: &str) -> Result<Source> {
    if argument.is_empty() {
        return Err(Failure::refused(
            "Name a file, a folder, a repository or a link.",
        ));
    }
    let source = match argument.strip_prefix("~/") {
        Some(_) => parse_source(&here.places.at_home(argument).to_string_lossy())?,
        None => parse_source(argument)?,
    };
    let on_disk = matches!(
        source,
        Source::File { .. } | Source::Folder { .. } | Source::Bundle { .. }
    );
    if on_disk && !argument.starts_with(['/', '~']) {
        return Err(Failure::refused(format!(
            "{argument} could be in any folder. Name the whole path, starting with / or ~/."
        )));
    }
    Ok(source)
}

/// A single `doma.toml` names no versions. It gets those that this computer uses with the same Doma build, so that there
/// is something to build, and so that nothing changes that its author didn't ask for.
fn with_versions(here: Here, snapshot: Snapshot) -> Result<Snapshot> {
    let Build::Release { version } = snapshot.manifest()?.build else {
        // Any other build brings its own.
        return Ok(snapshot);
    };
    if snapshot.folder.join(LOCK).exists() {
        return Ok(snapshot);
    }
    let running = || {
        let text = std::fs::read(here.places.recorded("setup.json")).ok()?;
        let setup: Setup = serde_json::from_slice(&text).ok()?;
        (setup.build == version).then(|| here.places.recorded(LOCK))
    };
    let own = here.places.profile.join(LOCK);
    let lock = match here.setup.build == version && own.exists() {
        true => Some(own),
        false => running().filter(|lock| lock.exists()),
    };
    let (Some(lock), Some(root)) = (lock, snapshot.profile_folder()) else {
        return Ok(snapshot);
    };
    let parts = save_as::parts(&root, &snapshot.manifest()?.entry)?;
    copies::make(here, &snapshot, None, |copy| {
        save_as::copy_parts(&root, &parts, copy)?;
        std::fs::copy(&lock, copy.join(LOCK))
            .map(drop)
            .map_err(Failure::io(&lock))
    })
}

/// Everything the owner sees before they decide.
pub fn describe(here: Here, snapshot: &Snapshot) -> Result<Opened> {
    let mut theirs = chosen_setup(snapshot)?;
    let is_folder = snapshot.manifest()?.build == Build::Folder;
    if is_folder {
        theirs.build = FOLDER.into();
    }
    // The same picture in another folder is no difference.
    let assets = Assets::plan(here, snapshot).and_then(|assets| assets.renamed(&theirs));
    let theirs_here = match assets {
        Ok(renamed) => serde_json::from_value(renamed)?,
        Err(_) => theirs.clone(),
    };
    let mut said = differences(here.setup, &with_own_things(here.setup, &theirs_here)?);
    said.extend(other_versions(here, snapshot, &theirs));
    let origin = Origin::of(here.places, snapshot);
    let wallpaper = &snapshot.setup.appearance.wallpaper;
    Ok(Opened {
        // With the files that came along. The ID alone doesn't cover them.
        snapshot: snapshot.reference(),
        name: theirs.name.clone(),
        source: origin.source,
        revision: origin.revision,
        official_build: is_official_build(&theirs.build),
        build: theirs.build.clone(),
        computers: computers_in(snapshot),
        differences: said,
        files: snapshot
            .along()?
            .into_iter()
            .map(|file| SharedFile {
                path: file.path,
                size: file.size,
            })
            .collect(),
        missing: share::needs(&theirs),
        gone: gone(here),
        wallpaper: wallpaper
            .as_ref()
            .map(|w| snapshot.folder.join(&w.file).display().to_string()),
    })
}

/// The owner's own entries without a file. Something else may have its content now, under a name that nobody wrote a rule
/// for.
pub(crate) fn gone(here: Here) -> Vec<String> {
    let missing = |path: &&String| std::fs::symlink_metadata(here.places.at_home(path)).is_err();
    here.setup.files.keys().filter(missing).cloned().collect()
}

/// The computers in the profile a snapshot was made from, whichever of them it is for.
fn computers_in(snapshot: &Snapshot) -> Vec<String> {
    let load = || {
        let entry = snapshot.manifest().ok()?.entry;
        Profile::load(&snapshot.profile_folder()?, Some(&entry)).ok()
    };
    let computers = load().map(|profile| profile.computers());
    computers.unwrap_or_else(|| snapshot.computer.iter().cloned().collect())
}

/// The setup of a snapshot with the Doma build it was really put together with. That can be another one than its author
/// wrote down.
pub fn chosen_setup(snapshot: &Snapshot) -> Result<Setup> {
    let mut setup = snapshot.setup.clone();
    match snapshot.manifest()?.build {
        Build::Release { version } => setup.build = version,
        Build::Repository { url, commit } => {
            if !names(&setup.build, &url) {
                // The commit goes along in the address, because the lock file of the profile is for another build.
                setup.build = format!("{url}#{commit}");
            }
        }
        // Only the owner can choose one, by its path. The profile goes on naming the build it was made with.
        Build::Folder => {}
    }
    Ok(setup)
}

/// Whether the address of a build in a profile is this one, apart from the branch or commit in it.
fn names(build: &str, url: &str) -> bool {
    let place = |address: &str| {
        let address = address.split(['#', '?']).next().unwrap_or_default();
        let address = address.trim_end_matches('/');
        address.strip_suffix(".git").unwrap_or(address).to_owned()
    };
    match parse_source(build) {
        Ok(Source::Repository { url: named, .. }) => place(&named) == place(url),
        _ => place(build) == place(url),
    }
}

/// The author's setup with everything that belongs to the owner of this computer: their account, language, keyboard,
/// networks and how long things stay. Their own folders to keep are still there and the author's are added, and so are
/// the entries for files.
pub fn with_own_things(mine: &Setup, theirs: &Setup) -> Result<Setup> {
    let json = |setup: &Setup| {
        serde_json::to_value(setup)
            .map_err(|error| Failure::failed(format!("Doma can't compare the setups: {error}.")))
    };
    let (own, mut result) = (json(mine)?, json(theirs)?);
    for entry in &Schema::current().profile {
        if entry.scope != Scope::System {
            set(&mut result, &entry.key, get(&own, &entry.key).cloned());
        }
    }
    // An account is there as a whole or not at all: without a name, it isn't one.
    if let Some(result) = result.as_object_mut() {
        match own.get("account") {
            Some(account) => result.insert("account".into(), account.clone()),
            None => result.remove("account"),
        };
    }
    let mut setup: Setup = serde_json::from_value(result)
        .map_err(|error| Failure::failed(format!("Doma can't compare the setups: {error}.")))?;
    let mut folders = mine.keep.folders.clone();
    for folder in &theirs.keep.folders {
        if !folders.contains(folder) {
            folders.push(folder.clone());
        }
    }
    folders.sort();
    setup.keep.folders = folders;
    for (path, rule) in &mine.files {
        setup.files.insert(path.clone(), *rule);
    }
    Ok(setup)
}

/// The value of a dotted key.
pub(crate) fn get<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    let value = key
        .split('.')
        .try_fold(value, |value, key| value.get(key))?;
    (!value.is_null()).then_some(value)
}

fn set(value: &mut Value, key: &str, new: Option<Value>) {
    let (section, name) = key.rsplit_once('.').unwrap_or(("", key));
    let mut table = value;
    for part in section.split('.').filter(|part| !part.is_empty()) {
        let Some(inner) = table.get_mut(part) else {
            return;
        };
        table = inner;
    }
    if let Some(table) = table.as_object_mut() {
        match new {
            Some(new) => table.insert(name.to_owned(), new),
            None => table.remove(name),
        };
    }
}

/// Whether a setting is one of the author's that **Use on This Machine** takes over as it is.
pub(crate) fn is_the_authors(entry: &doma_profile::Entry) -> bool {
    entry.scope == Scope::System && ![FOLDERS, FILES, "schema"].contains(&entry.key.as_str())
}

/// All computers of a profile use the same versions, so somebody else's come to all of them.
fn other_versions(here: Here, snapshot: &Snapshot, theirs: &Setup) -> Option<Difference> {
    let lock = |folder: &Path| std::fs::read(folder.join(LOCK)).ok();
    let there = lock(&snapshot.folder);
    if there == lock(&here.places.profile) || (there.is_none() && theirs.build == here.setup.build)
    {
        return None;
    }
    Some(Difference {
        key: "lock".into(),
        text: match here.computers.len() {
            0 | 1 => "Other versions of your apps".into(),
            _ => "Other versions of your apps, on all your computers".into(),
        },
        activation: Activation::Rebuild,
        sensitive: false,
        computers: Vec::new(),
    })
}
