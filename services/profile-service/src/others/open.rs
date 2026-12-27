//! Reads somebody's profile and says what it would mean here. Nothing in it runs (docs/SECURITY.md, rule 2).

use super::calls::local_build;
use super::copies::{self, Origin};
use super::place::same_bytes;
use super::use_here::Assets;
use super::{Here, save_as};
use crate::places::Places;
use crate::{Failure, Result};
use doma_bus::types::{Opened, SharedFile, Unchecked};
use doma_profile::{
    Activation, Difference, Profile, Schema, Scope, Setup, differences, from_doma,
    is_official_build,
};
use doma_snapshot::{
    Along, Build, Computer, Frozen, Manifest, Options, Snapshot, Source, parse_source,
    pinned_commit, resolve_with, share,
};
use doma_updates::updates::{Quiet, Watch, World, is_released, lock_of_release};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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
        if argument.starts_with("sha256-") {
            let snapshot = Snapshot::open(&here.places.snapshots(), argument)?;
            return self.open_again(here, &snapshot, build, versions);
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
            versions,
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
                let opened = self.show(here, &snapshot)?;
                if let (Some(folder), Build::Folder) = (build, snapshot.manifest()?.build) {
                    self.remember_build(&opened.snapshot, folder);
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
                    return self.show(here, &with_versions(here, snapshot)?);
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
                    ..self.show(here, &snapshot)?
                })
            }
            Err(error) => Err(error.into()),
        }
    }

    /// What was opened before, put together with another Doma build. A branch or link leads to what it was then. A file or
    /// folder has to be unchanged, because the owner has seen it as it was.
    fn open_again(
        &self,
        here: Here,
        snapshot: &Snapshot,
        build: Option<&str>,
        versions: Option<&[u8]>,
    ) -> Result<Opened> {
        let Some(build) = build else {
            return self.show(here, snapshot);
        };
        let computer = snapshot.computer.as_deref();
        let source = snapshot.pinned_source();
        let with = |build: Option<&str>, versions: Option<&[u8]>| {
            let options = Options {
                computer: computer.map_or(Computer::Common, Computer::Named),
                build,
                versions,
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
                    self.build_folder(&snapshot.reference())
                        .ok_or_else(|| copies::lost_build(snapshot))?,
                ),
                _ => chosen_build(snapshot)?,
            };
            let lock = lock_in(&snapshot.folder)?;
            let now = with(before.as_deref(), lock.as_deref())?;
            unchanged(here.places, snapshot, &now)?;
        }
        let snapshot = with(Some(build), versions)?;
        if snapshot.manifest()?.build == Build::Folder {
            self.remember_build(&snapshot.reference(), build);
        }
        self.show(here, &snapshot)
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
        // The same picture in another folder is no difference.
        let assets = Assets::plan(here, snapshot).and_then(|assets| assets.renamed(&theirs));
        let theirs_here = match assets {
            Ok(renamed) => serde_json::from_value(renamed)?,
            Err(_) => theirs.clone(),
        };
        let mut said = differences(here.setup, &with_own_things(here.setup, &theirs_here)?);
        let (official, unchecked) = self.standing(snapshot)?;
        let other = other_versions(here, snapshot, &theirs, official, unchecked);
        let build = |difference: &Difference| difference.key == "build";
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
        let origin = Origin::of(here.places, snapshot);
        let wallpaper = &snapshot.setup.appearance.wallpaper;
        Ok(Opened {
            // With the files that came along. The ID alone doesn't cover them.
            snapshot: snapshot.reference(),
            name: theirs.name.clone(),
            source: origin.source,
            revision: origin.revision,
            official_build: official,
            unchecked,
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
            wallpaper: wallpaper.as_ref().map(|w| match from_doma(&w.file) {
                Some(_) => w.file.clone(),
                None => snapshot.folder.join(&w.file).display().to_string(),
            }),
        })
    }

    pub fn remember_build(&self, snapshot: &str, folder: &str) {
        hold(&self.folders).insert(snapshot.to_owned(), folder.to_owned());
    }

    /// The folder on this computer that the Doma build of a snapshot was read from, if it was.
    /// The lock file of a release that somebody chose for a profile: the owner's own if they use this release, or what
    /// the release was made with. `None` if the build isn't a release, or if there is nobody to ask.
    fn versions(
        &self,
        here: Here,
        build: &str,
        world: Option<&dyn World>,
    ) -> Result<Option<Vec<u8>>> {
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

    pub fn build_folder(&self, snapshot: &str) -> Option<String> {
        hold(&self.folders).get(snapshot).cloned()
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
        "{name} names only the settings of \"{}\". The files that came along may have changed since you looked at them. \
         Open {} again, and use the whole name that you get.",
        snapshot.setup.name,
        Origin::of(places, &snapshot).source
    )))
}

/// Refuses if a file or folder of this computer isn't any more what the owner reviewed. `now` is the same source, just
/// resolved again with its files along.
pub(super) fn unchanged(places: &Places, reviewed: &Snapshot, now: &Snapshot) -> Result<()> {
    let same_setup = reviewed.id == now.id || same_but_for_doma(reviewed, now)?;
    if same_setup && reviewed.beside == now.beside {
        return Ok(());
    }
    let source = Origin::of(places, reviewed).source;
    let file = match same_setup {
        true => changed_file(&reviewed.along()?, &now.along()?),
        false => None,
    };
    let what = match file {
        Some(file) => format!("{file} in {source}"),
        None => source,
    };
    Err(Failure::new(
        "changed",
        format!("{what} has changed since you opened it. Open it again."),
    ))
}

/// Whether two snapshots differ at most in the source of a Doma build that is in a folder here. Whoever works on that
/// build changes it all the time, and it is no part of the profile.
fn same_but_for_doma(one: &Snapshot, two: &Snapshot) -> Result<bool> {
    let (mut one, mut two) = (one.manifest()?, two.manifest()?);
    if one.build != Build::Folder || two.build != Build::Folder {
        return Ok(false);
    }
    for manifest in [&mut one, &mut two] {
        manifest
            .files
            .retain(|path, _| !Path::new(path).starts_with("doma-source"));
    }
    Ok((one.schema, one.entry, one.files) == (two.schema, two.entry, two.files))
}

/// The first of the files that came along that isn't what it was, is new, or is gone.
fn changed_file(before: &[Along], now: &[Along]) -> Option<String> {
    let same = |a: &Along, b: &Along| {
        let content = || {
            let open = |file: &Along| std::fs::File::open(&file.file);
            let (Ok(mut a), Ok(mut b)) = (open(a), open(b)) else {
                return false;
            };
            same_bytes(&mut a, &mut b).unwrap_or(false)
        };
        a.size == b.size && a.link == b.link && (a.link.is_some() || content())
    };
    let differs = |file: &&Along, others: &[Along]| {
        let other = others.iter().find(|other| other.path == file.path);
        !other.is_some_and(|other| same(file, other))
    };
    let changed = before.iter().find(|file| differs(file, now));
    let changed = changed.or_else(|| now.iter().find(|file| differs(file, before)));
    changed.map(|file| file.path.clone())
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
    let (Some(lock), Some(root)) = (own_versions(here, &version), snapshot.profile_folder()) else {
        return Ok(snapshot);
    };
    let parts = save_as::parts(&root, &snapshot.manifest()?.entry)?;
    copies::make(here, &snapshot, None, |copy| {
        save_as::copy_parts(&root, &parts, copy)?;
        let into = copy.join(LOCK);
        std::fs::write(&into, &lock).map_err(Failure::io(&into))
    })
}

/// The lock file of this release that the owner uses: in their profile, or in the system that runs.
fn own_versions(here: Here, version: &str) -> Option<Vec<u8>> {
    let places = here.places;
    let recorded = |name: &str| std::fs::read(places.recorded(name)).ok();
    // A build in a folder brings its source. What the lock file next to it says about a build has never counted, and
    // nobody has looked at it.
    let in_profile = here.setup.build == version && local_build(places).is_none();
    let own = in_profile.then(|| std::fs::read(places.profile.join(LOCK)).ok());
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

/// The lock file in the folder of a snapshot or profile.
pub(super) fn lock_in(folder: &Path) -> Result<Option<Vec<u8>>> {
    let path = folder.join(LOCK);
    match std::fs::read(&path) {
        Ok(lock) => Ok(Some(lock)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Failure::io(&path)(error)),
    }
}

/// What to ask for to get a snapshot with the same build again. `None` if that is the one that the profile names. A
/// release needs the [lock file](lock_in) of the snapshot as well.
pub(super) fn chosen_build(snapshot: &Snapshot) -> Result<Option<String>> {
    let build = chosen_setup(snapshot)?.build;
    let is_release = matches!(snapshot.manifest()?.build, Build::Release { .. });
    let is_theirs = || -> Result<bool> {
        let theirs = snapshot.profile_folder().map(|folder| lock_in(&folder));
        Ok(theirs.transpose()?.flatten() == lock_in(&snapshot.folder)?)
    };
    let same = build == snapshot.setup.build && (!is_release || is_theirs()?);
    Ok((!same).then_some(build))
}

/// The owner's own entries without a file. Something else may have its content now, under a name that nobody wrote a rule
/// for.
pub(crate) fn gone(here: Here) -> Vec<String> {
    let missing = |path: &&String| std::fs::symlink_metadata(here.places.at_home(path)).is_err();
    here.setup.files.keys().filter(missing).cloned().collect()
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
fn other_code(places: &Places) -> PathBuf {
    places.state.join("other-code")
}

fn remember_other_code(places: &Places, lock: &str) -> Result<()> {
    let path = other_code(places);
    let known = std::fs::read_to_string(&path).unwrap_or_default();
    if known.lines().any(|line| line == lock) {
        return Ok(());
    }
    std::fs::create_dir_all(&places.state).map_err(Failure::io(&places.state))?;
    std::fs::write(&path, format!("{known}{lock}\n")).map_err(Failure::io(&path))
}

/// Whether a check has found out that the release in this snapshot isn't one.
pub(super) fn is_other_code(places: &Places, manifest: &Manifest) -> bool {
    let (Build::Release { .. }, Some(Frozen::File { sha256, .. })) =
        (&manifest.build, manifest.files.get(LOCK))
    else {
        return false;
    };
    let known = std::fs::read_to_string(other_code(places)).unwrap_or_default();
    known.lines().any(|line| line == sha256)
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
    let lock = |folder: &Path| std::fs::read(folder.join(LOCK)).ok();
    let there = lock(&snapshot.folder);
    let own = lock(&here.places.profile);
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
    let mut text = String::from(match here.computers.len() {
        0 | 1 => "Other versions of your apps",
        _ => "Other versions of your apps, on all your computers",
    });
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
