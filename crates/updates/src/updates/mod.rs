//! Updates (docs/DESIGN.md, "Updates"): checks for security fixes, and tests new versions before it offers them.
//!
//! All computers of a profile use the same versions, because there is one `flake.lock`. So an update is one new lock file,
//! an ordinary change of the profile that the owner commits, and that the other computers get like any other.
//!
//! 1. [`look`] asks whether there is a newer Doma build or package set, and what it would change here. It costs some
//!    megabytes to download and no memory to speak of: Nix, the expensive neighbor, isn't asked to work anything out.
//! 2. [`trial::try_out`] builds the whole system with the new versions and starts what is in it, apart from the running
//!    system. Only what has passed is offered.
//! 3. [`Found::proposal`] is the change. Until the owner takes it, nothing in the profile is different.
//!
//! Nothing here happens by itself. Whoever has a reason to look, such as a sign-in, asks [`is_due`] first.

mod compare;
mod fixes;
mod found;
mod lock;
mod parts;
mod run;
pub mod trial;
pub mod world;

pub use fixes::{Fix, Fixes};
pub use found::{Found, Proposal};
pub use lock::{Input, Lock};
pub use parts::Inside;
pub use world::{Internet, World};

use crate::Catalog;
use crate::catalog::make::{Listings, Maker};
use doma_bus::types::Update;
use doma_profile::is_official_build;
use doma_snapshot::Source;
use jiff::Timestamp;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use world::Release;

/// Where official releases of Doma come from. A tag names each one: `1.0`, or `v1.0`.
pub const OFFICIAL: (&str, &str) = ("darkcodi", "doma-os");

/// One look a day is enough, however often somebody signs in.
const EVERY: i64 = 20 * 60 * 60;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// There is no way to the network, or a server has a bad day. Later it can work.
    #[error("{0}")]
    Offline(String),
    /// It makes no sense, however often one tries.
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
    #[error("The profile has changed since Doma looked for updates. Check again.")]
    Changed,
    #[error("Stopped.")]
    Cancelled,
    #[error("{}: {error}", .path.display())]
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
}

impl Error {
    fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Error {
        let path = path.into();
        move |error| Error::Io { path, error }
    }
}

/// How slow work says how far it is, and hears that nobody wants it any more.
pub trait Watch: Sync {
    /// `percent` is `None` while nobody knows.
    fn say(&self, text: &str, percent: Option<u8>);
    fn is_cancelled(&self) -> bool;
}

/// Nobody is watching.
pub struct Quiet;

impl Watch for Quiet {
    fn say(&self, _: &str, _: Option<u8>) {}
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Folders of the owner and of the running Doma build.
#[derive(Debug, Clone)]
pub struct Places {
    /// Doma's state, `~/.local/state/doma`.
    pub state: PathBuf,
    /// Doma's cache, `~/.cache/doma`.
    pub cache: PathBuf,
    /// `share/doma` of the running Doma build.
    pub shipped: PathBuf,
}

/// The profile and the computer as they are.
#[derive(Debug, Clone, Copy)]
pub struct Now<'a> {
    /// The Doma build that the profile names.
    pub build: &'a str,
    /// The profile's `flake.lock`, if it has one.
    pub lock: Option<&'a [u8]>,
    /// The apps of all computers, by their names in nixpkgs.
    pub apps: &'a [String],
    /// What the running system is made of. Empty if nobody knows: then only apps are compared.
    pub running: &'a Inside,
}

/// Whether it is time to look again. To be asked when something happens anyway: at a sign-in, or when the computer wakes up.
pub fn is_due(found: Option<&Found>, now: Timestamp) -> bool {
    let checked = found.and_then(|found| found.checked.parse::<Timestamp>().ok());
    // A clock that was wrong for a while must not keep Doma from looking for years.
    checked.is_none_or(|checked| {
        (now.as_second() - checked.as_second()).unsigned_abs() >= EVERY as u64
    })
}

/// Everything the system at this path needs: what [`Now::running`] is made from. `nix` is the program.
pub fn inside(nix: &Path, system: &Path) -> Result<Inside, Error> {
    let mut list = run::nix(nix, &["path-info", "--recursive"]);
    list.arg(system);
    let list = run::run(list, "see what the system is made of", &Quiet)?;
    Ok(Inside::of(String::from_utf8_lossy(&list).lines()))
}

/// Looks for a newer Doma build and package set, and notes what was found in [`Places::state`]. Blocks while it asks the
/// network. The profile stays as it is.
pub fn look(
    now: &Now,
    at: Timestamp,
    places: &Places,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Found, Error> {
    let mut found = Found::new(at.to_string(), now.build, now.lock);
    watch.say("Looking for a newer Doma", None);
    let locked = now.lock.map(Lock::parse).transpose()?;
    let newer = newer_build(now.build, locked.as_ref(), world, watch);
    let present = match locked {
        Some(locked) => locked,
        // Until its first update, a profile uses the versions that its build was released with.
        None => build_lock(&this_build(now.build, world, watch)?, world, watch)?,
    };
    // Without a way to that repository, there still can be fixes for everything else.
    let newer = newer.unwrap_or_else(|error| {
        tracing::warn!(%error, "looking for a newer Doma");
        None
    });
    stop(watch)?;
    let mut next = match &newer {
        Some(build) => build_lock(build, world, watch)?,
        None => present.clone(),
    };

    watch.say("Looking for new versions", None);
    let release = newest_packages(&mut next, world, watch)?;
    stop(watch)?;

    if now.lock.is_none() {
        found.begin_with(present.to_bytes());
    }
    if next == present {
        // What was tried earlier is running by now, or was given up. Nix can clear it away.
        let _ = std::fs::remove_file(trial::link(&places.state));
    } else {
        let list = differences(
            now,
            &present,
            &next,
            release.as_ref(),
            newer.as_ref(),
            places,
            world,
            watch,
        )?;
        stop(watch)?;
        let build = newer.and_then(|build| build.name);
        found.offer(build, next.to_bytes(), list);
    }
    found.save(places)?;
    Ok(found)
}

fn stop(watch: &dyn Watch) -> Result<(), Error> {
    match watch.is_cancelled() {
        true => Err(Error::Cancelled),
        false => Ok(()),
    }
}

/// One version of a Doma build.
struct Build {
    /// What a profile calls it, if that is a release.
    name: Option<String>,
    /// Its address in a lock file.
    original: Value,
    commit: String,
    /// The versions before and after, for the owner.
    from: String,
    to: String,
}

/// Where a build comes from: its address for Git, the branch, tag or commit, and its address in a lock file.
struct Origin {
    url: String,
    revision: Option<String>,
    original: Value,
}

fn origin(build: &str) -> Result<Origin, Error> {
    if is_official_build(build) {
        let (owner, repo) = OFFICIAL;
        return Ok(Origin {
            url: format!("https://github.com/{owner}/{repo}"),
            revision: None,
            original: json!({"owner": owner, "ref": build, "repo": repo, "type": "github"}),
        });
    }
    let nowhere = || {
        Error::Refused(format!(
            "Doma can't look for a newer version of \"{build}\", because that isn't a release or the address of a fork."
        ))
    };
    let source = match build.contains([':', '/']) {
        true => doma_snapshot::parse_source(build).map_err(|_| nowhere())?,
        false => return Err(nowhere()),
    };
    let (url, revision) = match source {
        Source::Repository { url, revision, .. } => (url, revision),
        Source::Link { url } => match url.split_once('#') {
            Some((url, revision)) => (url.to_owned(), Some(revision.to_owned())),
            None => (url, None),
        },
        _ => return Err(nowhere()),
    };
    // The short forms are what Nix can download without Git. They have to say the same as the address in the profile, or a
    // snapshot wouldn't use them.
    let mut original = serde_json::Map::new();
    let path = url
        .strip_prefix("https://github.com/")
        .map(|path| path.strip_suffix(".git").unwrap_or(path));
    match path.and_then(|path| path.split_once('/')) {
        Some((owner, repo)) if !repo.contains('/') => {
            original.insert("owner".into(), owner.into());
            if let Some(revision) = &revision {
                original.insert("ref".into(), revision.as_str().into());
            }
            original.insert("repo".into(), repo.into());
            original.insert("type".into(), "github".into());
        }
        _ => {
            if let Some(revision) = &revision {
                original.insert("ref".into(), revision.as_str().into());
            }
            original.insert("type".into(), "git".into());
            original.insert("url".into(), url.as_str().into());
        }
    }
    Ok(Origin {
        url,
        revision,
        original: Value::Object(original),
    })
}

/// The numbers of a release, to tell which one is newer.
fn numbers(release: &str) -> Vec<u64> {
    let mut numbers: Vec<u64> = release
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect();
    // 1.0 and 1.0.0 are the same one.
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    numbers
}

/// The releases among the tags of a repository, each with its commit.
fn releases(branches: &[(String, String)]) -> impl Iterator<Item = (&str, &str)> {
    branches.iter().filter_map(|(name, commit)| {
        let tag = name.strip_prefix("refs/tags/")?;
        // A signed tag is listed twice. The second line has the commit it stands for.
        let tag = tag.strip_suffix("^{}").unwrap_or(tag);
        let release = tag.strip_prefix('v').unwrap_or(tag);
        is_official_build(release).then_some((release, commit.as_str()))
    })
}

fn branch<'a>(branches: &'a [(String, String)], name: Option<&str>) -> Option<&'a str> {
    let named = |wanted: &str| {
        let found = branches.iter().rfind(|(name, _)| name == wanted);
        found.map(|(_, commit)| commit.as_str())
    };
    match name {
        None => named("HEAD"),
        Some(name) => named(&format!("refs/heads/{name}")),
    }
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// The build that the profile names, as it is now.
fn this_build(build: &str, world: &dyn World, watch: &dyn Watch) -> Result<Build, Error> {
    let origin = origin(build)?;
    let branches = world.branches(&origin.url, watch)?;
    let commit = if is_official_build(build) {
        let wanted = numbers(build);
        let tags = releases(&branches).filter(|(release, _)| numbers(release) == wanted);
        tags.last().map(|(_, commit)| commit)
    } else {
        let revision = origin.revision.as_deref();
        let tag = revision.map(|name| format!("refs/tags/{name}"));
        let tag = tag.and_then(|tag| {
            let peeled = format!("{tag}^{{}}");
            let mut found = branches
                .iter()
                .filter(|(name, _)| *name == tag || *name == peeled);
            found.next_back().map(|(_, commit)| commit.as_str())
        });
        let commit = revision.filter(|revision| world::is_commit(revision));
        commit.or(branch(&branches, revision)).or(tag)
    };
    let commit = commit.ok_or_else(|| {
        Error::Failed(format!(
            "There is no Doma build \"{build}\" at {}.",
            origin.url
        ))
    })?;
    Ok(Build {
        name: None,
        commit: commit.into(),
        original: origin.original,
        from: build.into(),
        to: build.into(),
    })
}

/// A newer version of the build that the profile names: the next release, or what was added to the branch of a fork.
fn newer_build(
    build: &str,
    locked: Option<&Lock>,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Option<Build>, Error> {
    let origin = origin(build)?;
    if origin.revision.as_deref().is_some_and(world::is_commit) {
        // The owner chose exactly this one.
        return Ok(None);
    }
    let branches = world.branches(&origin.url, watch)?;
    if is_official_build(build) {
        let present = numbers(build);
        let newest = releases(&branches)
            .filter(|(release, _)| numbers(release) > present)
            // The last one of the same release, which is the commit behind a signed tag.
            .max_by_key(|(release, _)| numbers(release));
        return Ok(newest.map(|(release, commit)| Build {
            name: Some(release.into()),
            original: json!({
                "owner": OFFICIAL.0, "ref": release, "repo": OFFICIAL.1, "type": "github"
            }),
            commit: commit.into(),
            from: build.into(),
            to: release.into(),
        }));
    }
    let Some(newest) = branch(&branches, origin.revision.as_deref()) else {
        // A tag stays where it is.
        return Ok(None);
    };
    let present = locked.and_then(Lock::build);
    let present = present.as_ref().and_then(Input::revision);
    // Without a lock file, the newest one is what the profile uses anyway.
    let older = present.filter(|present| *present != newest);
    Ok(older.map(|present| Build {
        name: None,
        original: origin.original,
        commit: newest.into(),
        from: short(present).into(),
        to: short(newest).into(),
    }))
}

/// The lock file for a release: its commit, and the versions it was made with. This asks the network.
pub fn lock_of_release(
    release: &str,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Vec<u8>, Error> {
    if !is_official_build(release) {
        return Err(Error::Refused(format!(
            "\"{release}\" isn't a release of Doma."
        )));
    }
    let build = this_build(release, world, watch)?;
    Ok(build_lock(&build, world, watch)?.to_bytes())
}

/// Whether a profile's lock file holds an official release, and nothing that somebody else has put in its place.
///
/// GitHub hands out the commits of every fork under the address of the original. So a lock file can name Doma's own
/// repository and nixpkgs, and still bring a stranger's code. Only somebody who asks can tell, so this asks the network.
/// Whoever shows a review does that before calling a build official.
pub fn is_released(
    build: &str,
    lock: &[u8],
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<bool, Error> {
    if !is_official_build(build) {
        return Ok(false);
    }
    let lock = Lock::parse(lock)?;
    let release = build_lock(&this_build(build, world, watch)?, world, watch)?;
    let packages = match lock.unlike(&release).as_deref() {
        Some([]) => return Ok(true),
        // An update moves the package set along its channel, and nothing else.
        Some([one]) if lock.packages().as_ref() == Some(one) => one.clone(),
        _ => return Ok(false),
    };
    let own = release.packages();
    let channel = own.as_ref().and_then(|own| lock::channel(&own.original));
    let (Some(own), Some(channel), Some(revision)) = (own, channel, packages.revision()) else {
        return Ok(false);
    };
    // NixOS only ever lists what it has built and tested itself.
    let Some(listed) = world.earlier(&channel, revision)? else {
        return Ok(false);
    };
    Ok(listed.revision == revision && packages.place() == own.place())
}

/// Downloads a build and takes over the versions that it was made with.
fn build_lock(build: &Build, world: &dyn World, watch: &dyn Watch) -> Result<Lock, Error> {
    watch.say("Downloading Doma", None);
    let pinned = world.pin(&build.original, None, &build.commit, watch)?;
    let path = pinned.folder.join(found::LOCK);
    let own = std::fs::read(&path).map_err(|_| {
        Error::Refused("This Doma build can't be used: it has no flake.lock.".into())
    })?;
    Lock::of_build(&own, build.original.clone(), pinned.locked)
}

/// Moves the package set of a lock to the newest version of its channel. Returns that version if NixOS lists it.
fn newest_packages(
    lock: &mut Lock,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Option<Release>, Error> {
    let Some(packages) = lock.packages() else {
        return Ok(None);
    };
    let Some(channel) = lock::channel(&packages.original) else {
        tracing::info!(
            "the package set of this Doma build follows no channel, so it changes only with the build"
        );
        return Ok(None);
    };
    let release = world.newest(&channel)?;
    if packages.is_at(&release.revision) {
        return Ok(Some(release));
    }
    watch.say("Downloading the list of new versions", None);
    let pinned = world.pin(&packages.original, Some(&release), &release.revision, watch)?;
    // A new Doma can be ahead of the channel. Nobody gets older versions as an update. An archive says nothing about its
    // time, but it only ever comes from the channel itself.
    let time = pinned.locked["lastModified"].as_i64().unwrap_or(0);
    if pinned.locked["type"] != "tarball" && time <= packages.time() {
        return Ok(None);
    }
    lock.pin(&packages, &pinned.locked);
    Ok(Some(release))
}

/// What the new versions change, in lines for the owner.
#[allow(clippy::too_many_arguments)]
fn differences(
    now: &Now,
    present: &Lock,
    next: &Lock,
    release: Option<&Release>,
    newer: Option<&Build>,
    places: &Places,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Vec<Update>, Error> {
    let mut list = Vec::new();
    if let Some(build) = newer {
        list.push(Update {
            name: "doma".into(),
            title: "Doma".into(),
            from: build.from.clone(),
            to: build.to.clone(),
            ..Update::default()
        });
    }
    let (Some(from), Some(to)) = (present.packages(), next.packages()) else {
        return Ok(list);
    };
    if from.locked == to.locked {
        return Ok(list);
    }
    let Some(new) = catalog(&to, release, places, world, watch)? else {
        return Ok(list);
    };
    // What is installed can also be seen in the running system.
    let old = catalog(&from, None, places, world, watch).unwrap_or_else(|error| {
        tracing::warn!(%error, "the versions before the update");
        None
    });
    stop(watch)?;
    watch.say("Looking for security fixes", None);
    let earlier = match &old {
        Some(old) => old.revision(),
        None => from.revision().unwrap_or_default(),
    };
    let messages = world.messages(earlier, new.revision(), from.time(), watch);
    let messages = match messages {
        Ok(messages) => messages,
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        // The new versions close the holes all the same. It just isn't known which.
        Err(error) => {
            tracing::warn!(%error, "which updates are security fixes");
            Vec::new()
        }
    };
    let sides = compare::Sides {
        old: old.as_ref(),
        new: &new,
        apps: now.apps,
        running: now.running,
        fixes: &Fixes::read(messages.iter().map(String::as_str)),
    };
    list.extend(sides.list());
    compare::arrange(&mut list);
    Ok(list)
}

/// The catalog of one version of the package set: one that is here already, or a new one in the cache.
fn catalog(
    packages: &Input,
    release: Option<&Release>,
    places: &Places,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Option<Catalog>, Error> {
    let Some(revision) = packages.revision() else {
        return Ok(None);
    };
    let own = places.cache.join(waiting(revision));
    let known = [
        own.clone(),
        places.cache.join(crate::catalog::FILE),
        places.shipped.join(crate::catalog::FILE),
    ];
    let mut known = known.iter().filter_map(|path| Catalog::open(path).ok());
    if let Some(catalog) = known.find(|catalog| packages.is_at(catalog.revision())) {
        return Ok(Some(catalog));
    }
    let earlier;
    let release = match release {
        Some(release) => release,
        None => {
            let Some(channel) = lock::channel(&packages.original) else {
                return Ok(None);
            };
            earlier = world.earlier(&channel, revision)?;
            match &earlier {
                Some(release) => release,
                None => return Ok(None),
            }
        }
    };
    watch.say("Reading the list of new versions", None);
    let failed = |error: crate::catalog::make::Error| Error::Failed(error.to_string());
    let maker = match Catalog::newest(&places.shipped, &places.cache) {
        Ok(known) => Maker::after(&known),
        Err(_) => Maker::new(Listings::new()),
    };
    let mut maker = maker.map_err(failed)?;
    world.packages(release, &mut |package| maker.add(package), watch)?;
    let made = maker
        .finish(&release.revision, packages.time())
        .map_err(failed)?;
    found::replace(&own, &made.file, 0o644)?;
    Catalog::open(&own)
        .map(Some)
        .map_err(|error| Error::Failed(error.to_string()))
}

/// The name of a catalog in the cache whose versions the profile doesn't have yet.
fn waiting(revision: &str) -> String {
    format!("catalog-{}.bin", revision.get(..12).unwrap_or(revision))
}

/// Makes the catalog of the versions that a profile has the one that Software shows, and removes the others from the cache.
/// To be called after an update was taken, and whenever the lock file changed in another way.
pub fn settle(lock: &[u8], places: &Places) -> Result<(), Error> {
    let lock = Lock::parse(lock)?;
    let Some(revision) = lock
        .packages()
        .and_then(|p| p.revision().map(str::to_owned))
    else {
        return Ok(());
    };
    let new = places.cache.join(waiting(&revision));
    let place = places.cache.join(crate::catalog::FILE);
    match std::fs::rename(&new, &place) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(Error::io(place)(error));
        }
        _ => {}
    }
    for entry in std::fs::read_dir(&places.cache)
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("catalog-")
            && name.ends_with(".bin")
            && let Err(error) = std::fs::remove_file(entry.path())
        {
            tracing::warn!("{}: {error}", entry.path().display());
        }
    }
    Ok(())
}
