//! Reads the owner's own profile and says what it would mean here: the one in their repository, to get everything back, or the one
//! of this computer with another Doma build. Nothing in it runs (docs/SECURITY.md, rule 2).

use super::Here;
use super::calls::local_build;
use crate::places::{Places, write_whole};
use crate::{Failure, Result};
use doma_bus::types::{Opened, Unchecked};
use doma_history::Root;
use doma_profile::{Activation, Difference, Profile, Setup, differences, is_official_build};
use doma_snapshot::{
    Build, Computer, Frozen, Manifest, Options, Snapshot, Source, parse_source, pinned_commit,
    resolve_with,
};
use doma_updates::updates::{Quiet, Watch, World, is_released, lock_of_release};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

const LOCK: &str = "flake.lock";

/// Remembers what a source with several computers was pinned to while the owner chooses one. Otherwise a branch that
/// moves in between would show one version and open another.
#[derive(Debug, Default)]
pub struct Opener {
    asked: Mutex<Vec<(String, Source)>>,
    /// Whether these really are official releases. `None` if nobody could find out.
    checked: Mutex<HashMap<Release, Option<bool>>>,
    /// The lock files of releases that somebody chose and that this computer doesn't use.
    releases: Mutex<HashMap<String, Vec<u8>>>,
}

/// What a profile calls an official release: its number, and the hash of the lock file that says what it is made of.
type Release = (String, String);

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing in here is ever half done.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a Doma build is called that has no other name.
const FOLDER: &str = "a folder on this computer";
/// More than anybody has open at the same time.
const MOST_ASKED: usize = 16;

impl Opener {
    /// Reads the profile in a repository, or the one of this computer. With several computers in it and none chosen, the
    /// result has no snapshot and lists them.
    ///
    /// `build` puts it together with another Doma build than the one it names.
    pub fn open(
        &self,
        here: Here,
        source: &str,
        computer: Option<&str>,
        build: Option<&str>,
    ) -> Result<Opened> {
        self.open_with(here, source, computer, build, None)
    }

    /// The same, with somebody to ask what a release is made of that this computer doesn't know.
    pub fn open_with(
        &self,
        here: Here,
        source: &str,
        computer: Option<&str>,
        build: Option<&str>,
        world: Option<&dyn World>,
    ) -> Result<Opened> {
        let argument = source.trim();
        let versions = build
            .map(|build| self.versions(here, build.trim(), world))
            .transpose()?
            .flatten();
        let versions = versions.as_deref();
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
            versions,
            ssh_key: here.ssh_key,
            // They come with the repository itself.
            along: Some(false),
            ..Options::default()
        };
        let store = here.places.snapshots();
        // On a freshly installed computer, the owner's own repository is no choice between somebody's computers. This one takes
        // the place of the computer in it, and has its name from then on.
        let is_new = |snapshot: &Snapshot| {
            here.profile.is_none() && computer.is_none() && repository_of(snapshot).is_some()
        };
        match resolve_with(&source, &store, &options) {
            Ok(snapshot) => {
                if here.profile.is_none() && repository_of(&snapshot).is_none() {
                    return Err(no_repository(argument));
                }
                self.show(here, &snapshot)
            }
            Err(doma_snapshot::Error::ChooseComputer(computers)) => {
                let common = Options {
                    computer: Computer::Common,
                    ..options
                };
                let mut snapshot = match resolve_with(&source, &store, &common) {
                    // Independent setups have no common desktop to display or apply.
                    Err(doma_snapshot::Error::ChooseComputer(_)) => {
                        return Ok(Opened {
                            snapshot: String::new(),
                            name: String::new(),
                            source: source.to_string(),
                            revision: None,
                            build: String::new(),
                            official_build: false,
                            unchecked: None,
                            computers,
                            differences: Vec::new(),
                        });
                    }
                    result => result?,
                };
                if is_new(&snapshot) && computers.iter().any(|name| name == here.computer) {
                    let named = Options {
                        computer: Computer::Named(here.computer),
                        ..common
                    };
                    snapshot = resolve_with(&snapshot.pinned_source(), &store, &named)?;
                    return self.show(here, &snapshot);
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
                    ..self.show(here, &snapshot)?
                })
            }
            Err(error) => Err(error.into()),
        }
    }

    /// For somebody who opens a profile. If Doma couldn't check its build the last time, it may try again.
    fn show(&self, here: Here, snapshot: &Snapshot) -> Result<Opened> {
        if let Some(release) = release(snapshot)? {
            let mut checked = hold(&self.checked);
            if checked.get(&release) == Some(&None) {
                checked.remove(&release);
            }
        }
        self.describe(here, snapshot)
    }

    /// Whether the build of a snapshot is an official release, and if nobody knows, why not.
    fn standing(&self, snapshot: &Snapshot) -> Result<(bool, Option<Unchecked>)> {
        if !matches!(snapshot.manifest()?.build, Build::Release { .. }) {
            return Ok((false, None));
        }
        let Some(release) = release(snapshot)? else {
            // Nothing says what it would be made of. It can't be built either.
            return Ok((false, Some(Unchecked::CouldNot)));
        };
        Ok(match hold(&self.checked).get(&release) {
            Some(Some(official)) => (*official, None),
            Some(None) => (false, Some(Unchecked::CouldNot)),
            None => (false, Some(Unchecked::NotYet)),
        })
    }

    /// Finds out whether the build of an opened profile is the official release that it is called, and describes the
    /// profile once more. Asks nobody twice. Without a `world` there is nobody to ask, and that is the answer.
    pub fn check_build(
        &self,
        here: Here,
        snapshot: &str,
        world: Option<&dyn World>,
        watch: &dyn Watch,
    ) -> Result<Opened> {
        let snapshot = Snapshot::open(&here.places.snapshots(), snapshot)?;
        let known = |release: &Release| matches!(hold(&self.checked).get(release), Some(Some(_)));
        if let Some(release) = release(&snapshot)?.filter(|release| !known(release)) {
            let path = snapshot.folder.join(LOCK);
            let lock = std::fs::read(&path).map_err(Failure::io(&path))?;
            let answer = world.and_then(|world| {
                is_released(&release.0, &lock, world, watch)
                    .inspect_err(|error| {
                        tracing::warn!("Nobody knows whether this is Doma {}: {error}", release.0);
                    })
                    .ok()
            });
            if answer == Some(false)
                && let Err(error) = remember_other_code(here.places, &release.1)
            {
                tracing::warn!("Doma can't write down that this is no official release: {error:?}");
            }
            let mut checked = hold(&self.checked);
            // Somebody else may have got an answer in the meantime.
            if answer.is_some() || !matches!(checked.get(&release), Some(Some(_))) {
                checked.insert(release, answer);
            }
        }
        self.describe(here, &snapshot)
    }

    /// Everything the owner sees before they decide.
    pub fn describe(&self, here: Here, snapshot: &Snapshot) -> Result<Opened> {
        let mut theirs = chosen_setup(snapshot)?;
        let is_folder = snapshot.manifest()?.build == Build::Folder;
        if is_folder {
            theirs.build = FOLDER.into();
        }
        let mut said = differences(here.setup, &theirs);
        let (official, unchecked) = self.standing(snapshot)?;
        let other = other_versions(here, snapshot, &theirs, official, unchecked);
        let build = |difference: &Difference| difference.key == "build";
        // Where there is a profile, only another Doma build can be opened for it, and nothing else changes with that.
        if here.profile.is_some() {
            said.retain(build);
        }
        // The same name with another lock file can still be other code.
        if !official
            && matches!(snapshot.manifest()?.build, Build::Release { .. })
            && (other.is_some() || said.iter().any(build))
        {
            said.retain(|difference| !build(difference));
            said.insert(0, not_certain(&theirs.build, unchecked));
        }
        // What could be harmful comes first, and the build before anything else.
        let place = match &other {
            Some(other) if other.sensitive => said.iter().take_while(|said| build(said)).count(),
            _ => said.len(),
        };
        said.splice(place..place, other);
        Ok(Opened {
            snapshot: snapshot.reference(),
            name: theirs.name.clone(),
            source: snapshot.source.to_string(),
            revision: snapshot.revision.clone(),
            official_build: official,
            unchecked,
            build: theirs.build.clone(),
            computers: computers_in(snapshot),
            differences: said,
        })
    }

    /// The lock file of a release that somebody chose for a profile: the owner's own if they use this release, or what
    /// the release was made with. `None` if the build isn't a release, or if there is nobody to ask.
    fn versions(
        &self,
        here: Here,
        build: &str,
        world: Option<&dyn World>,
    ) -> Result<Option<Vec<u8>>> {
        if here.profile.is_some()
            && let Some(world) = world
            && matches!(
                doma_profile::Origin::of(build),
                doma_profile::Origin::Repository { .. }
            )
        {
            // Keep following a selected branch or the releases of a fork. The choice
            // and its resolved commit must both survive the review and activation.
            let present = own_lock(here.places)?.unwrap_or_default();
            let lock = doma_updates::updates::lock_for(build, &present, world, &Quiet)?;
            return Ok(Some(lock));
        }
        if !is_official_build(build) {
            return Ok(None);
        }
        if let Some(lock) = own_versions(here, build) {
            return Ok(Some(lock));
        }
        if let Some(lock) = hold(&self.releases).get(build) {
            return Ok(Some(lock.clone()));
        }
        let Some(world) = world else {
            return Ok(None);
        };
        let lock = lock_of_release(build, world, &Quiet).map_err(|error| {
            Failure::unavailable(format!(
                "Doma can't find out what Doma {build} is made of. {error}"
            ))
        })?;
        hold(&self.releases).insert(build.to_owned(), lock.clone());
        Ok(Some(lock))
    }
}

/// What the owner has reviewed, by the name that [`Opener::open`] gave it. The ID alone isn't enough: the same setup may
/// have been opened again since, with other files along.
pub fn reviewed(places: &Places, name: &str) -> Result<Snapshot> {
    let snapshot = Snapshot::open(&places.snapshots(), name)?;
    if snapshot.reference() == name {
        return Ok(snapshot);
    }
    Err(Failure::refused(format!(
        "{name} isn't the whole name of what you looked at. Open {} again, and use the name that you get.",
        snapshot.source
    )))
}

/// The address that a snapshot was read from, if that is a repository.
pub(super) fn repository_of(snapshot: &Snapshot) -> Option<String> {
    match snapshot.pinned_source() {
        Source::Repository { url, .. } => Some(url),
        _ => None,
    }
}

/// The address of the owner's repository: on a Git host, or a folder that has one, such as on a USB drive. A path has to be whole,
/// because the service isn't in the folder of whoever asks.
fn parse(here: Here, argument: &str) -> Result<Source> {
    if argument == here.places.active().to_string_lossy()
        || argument == here.places.profile.to_string_lossy()
    {
        return Ok(Source::Folder {
            path: here.places.active(),
            entry: None,
        });
    }
    let source = match argument.strip_prefix("~/") {
        _ if argument.is_empty() => None,
        Some(_) => Some(here.places.at_home(argument).to_string_lossy().into_owned()),
        None => Some(argument.to_owned()),
    };
    match source.map(|source| parse_source(&source)).transpose()? {
        Some(Source::Folder { path, .. }) if path.join(".git").exists() => Ok(Source::Repository {
            url: path.to_string_lossy().into_owned(),
            revision: None,
            entry: None,
        }),
        Some(source @ (Source::Repository { .. } | Source::Link { .. })) => Ok(source),
        _ => Err(no_repository(argument)),
    }
}

fn no_repository(address: &str) -> Failure {
    Failure::refused(match address {
        "" => "Enter the address of your repository.".into(),
        address => format!(
            "There is no repository at {address}. Enter the address of yours, such as git@example.org:me/doma.git."
        ),
    })
}

/// The lock file of this release that the owner uses: in their profile, or in the system that runs.
fn own_versions(here: Here, version: &str) -> Option<Vec<u8>> {
    let places = here.places;
    let recorded = |name: &str| std::fs::read(places.recorded(name)).ok();
    // A build in a folder brings its source. What the lock file next to it says about a build has never counted, and
    // nobody has looked at it.
    let in_profile = here.setup.build == version && local_build(places).is_none();
    let own = in_profile.then(|| own_lock(places).ok().flatten());
    own.flatten().or_else(|| {
        let is_running = match recorded("snapshot.json") {
            Some(manifest) => {
                let manifest: Manifest = serde_json::from_slice(&manifest).ok()?;
                matches!(manifest.build, Build::Release { version: running } if running == version)
            }
            None => {
                let setup: Setup = serde_json::from_slice(&recorded("setup.json")?).ok()?;
                setup.build == version
            }
        };
        is_running.then(|| recorded(LOCK)).flatten()
    })
}

/// The lock file in the folder of a snapshot.
pub(super) fn lock_in(folder: &Path) -> Result<Option<Vec<u8>>> {
    Ok(Root::open(folder)?.read(LOCK)?)
}

/// The lock file of the owner's profile. Every program can put a link there, and what it holds goes into a snapshot, so it has to be in the
/// profile itself.
pub(super) fn own_lock(places: &Places) -> Result<Option<Vec<u8>>> {
    let active = places.active();
    let (root, inside) = match active.strip_prefix(&places.profile) {
        Ok(inside) => (&places.profile, inside),
        Err(_) => (&active, Path::new("")),
    };
    Ok(Root::open(root)?.read_linked(inside.join(LOCK))?)
}

/// `None` for any other build, and without a lock file.
fn release(snapshot: &Snapshot) -> Result<Option<Release>> {
    let manifest = snapshot.manifest()?;
    Ok(match (manifest.build, manifest.files.get(LOCK)) {
        (Build::Release { version }, Some(Frozen::File { sha256, .. })) => {
            Some((version, sha256.clone()))
        }
        _ => None,
    })
}

/// The lock files that say they are a release and turned out to be other code, one hash in each line. Once such a build
/// runs, nobody has opened its profile any more, and it still isn't official.
const OTHER_CODE: &str = "other-code";

/// Only what is in the file itself: a link there would lead anywhere.
fn other_code(places: &Places) -> String {
    let known = Root::open(&places.state).and_then(|state| state.read(OTHER_CODE));
    let known = known.ok().flatten().unwrap_or_default();
    String::from_utf8(known).unwrap_or_default()
}

fn remember_other_code(places: &Places, lock: &str) -> Result<()> {
    let known = other_code(places);
    if known.lines().any(|line| line == lock) {
        return Ok(());
    }
    let path = places.state.join(OTHER_CODE);
    write_whole(&path, format!("{known}{lock}\n").as_bytes())
}

/// Whether a check has found out that the release in this snapshot isn't one.
pub(super) fn is_other_code(places: &Places, manifest: &Manifest) -> bool {
    let (Build::Release { .. }, Some(Frozen::File { sha256, .. })) =
        (&manifest.build, manifest.files.get(LOCK))
    else {
        return false;
    };
    other_code(places).lines().any(|line| line == sha256)
}

/// A build that is called like an official release and isn't one, or may not be one. It comes first, like any other
/// build that isn't official (docs/SECURITY.md, "Sensitive settings").
fn not_certain(build: &str, unchecked: Option<Unchecked>) -> Difference {
    let text = match unchecked {
        None => "Its lock file names other code, so this is not an official release",
        Some(Unchecked::NotYet) => "Doma hasn't checked yet whether this is an official release",
        Some(Unchecked::CouldNot) => "Doma couldn't check whether this is an official release",
    };
    Difference {
        key: "build".into(),
        text: format!("Doma {build}. {text}"),
        activation: Activation::Rebuild,
        sensitive: true,
        computers: Vec::new(),
    }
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
            let lock = lock_in(&snapshot.folder)?;
            let pinned = pinned_commit(&setup.build, lock.as_deref());
            // The same repository can still be another commit than the one that the author uses.
            if !names(&setup.build, &url) || pinned.is_some_and(|pinned| pinned != commit) {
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
pub(super) fn names(build: &str, url: &str) -> bool {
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

/// All computers of a profile use the same versions, so somebody else's come to all of them.
///
/// GitHub hands out the commits of a fork of nixpkgs under the address of the original. Only the check of an `official`
/// release asks NixOS about them, so with any other build the review says that nobody did.
fn other_versions(
    here: Here,
    snapshot: &Snapshot,
    theirs: &Setup,
    official: bool,
    unchecked: Option<Unchecked>,
) -> Option<Difference> {
    let there = lock_in(&snapshot.folder).ok().flatten();
    let own = own_lock(here.places).ok().flatten();
    if there == own || (there.is_none() && theirs.build == here.setup.build) {
        return None;
    }
    let running = std::fs::read(here.places.recorded(LOCK)).ok();
    let known: Vec<String> = [own, running]
        .iter()
        .flatten()
        .flat_map(|lock| contents(lock))
        .flatten()
        .collect();
    let is_known = |content: &Option<String>| content.as_ref().is_some_and(|c| known.contains(c));
    let strange = !official && there.is_some_and(|lock| !contents(&lock).iter().all(is_known));
    let mut text = String::from("Other versions of your apps");
    if strange {
        text.push_str(match unchecked {
            Some(Unchecked::NotYet) => ". Doma hasn't checked yet whether they come from NixOS",
            _ => ". Doma couldn't check whether they come from NixOS",
        });
    }
    Some(Difference {
        key: "lock".into(),
        text,
        activation: Activation::Rebuild,
        sensitive: strange,
        computers: Vec::new(),
    })
}

/// The hash of everything that a lock file brings beside the Doma build, which the review names by itself. `None` for
/// something without one.
fn contents(lock: &[u8]) -> Vec<Option<String>> {
    let lock: Value = serde_json::from_slice(lock).unwrap_or_default();
    let root = lock["root"].as_str().unwrap_or("root");
    let build = lock["nodes"][root]["inputs"]["doma"].as_str();
    let nodes = lock["nodes"].as_object().into_iter().flatten();
    nodes
        .filter(|(name, _)| Some(name.as_str()) != build)
        .filter_map(|(_, node)| node.get("locked"))
        // A part of another one, which has the hash.
        .filter(|locked| locked["type"] != "path")
        .map(|locked| locked["narHash"].as_str().map(String::from))
        .collect()
}
