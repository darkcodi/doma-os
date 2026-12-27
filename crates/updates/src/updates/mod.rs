//! Updates (docs/DESIGN.md, "Updates"): checks for security fixes, and tests new versions before it offers them.
//!
//! All computers of a profile use the same versions, because there is one `flake.lock`. So an update is one new lock file,
//! an ordinary change of the profile that the owner commits, and that the other computers get like any other.
//!
//! 1. [`look`] asks whether there is a newer Doma build or package set, and what it would change here. It costs some
//!    megabytes to download and no memory to speak of: Nix, the expensive neighbor, isn't asked to work anything out.
//! 2. [`trial::try_out`] builds the whole system with the new versions and starts what is in it, apart from the running
//!    system. Only what has passed is offered. Doma itself is never compiled for that: if its finished programs aren't
//!    there, the owner hears it and decides.
//! 3. [`Found::proposal`] is the change. Until the owner takes it, nothing in the profile is different.
//!
//! Nothing here happens by itself. Whoever has a reason to look, such as a sign-in, asks [`is_due`] first.

mod builds;
mod compare;
mod fixes;
mod found;
mod lock;
mod parts;
mod run;
pub mod trial;
pub mod world;

pub use builds::builds_at;
pub use fixes::{Fix, Fixes};
pub use found::{Found, Proposal};
pub use lock::{Input, Lock};
pub use parts::Inside;
pub use world::{Internet, World};

use crate::Catalog;
use crate::catalog::make::{Listings, Maker};
use doma_bus::types::Update;
use doma_profile::{At, OFFICIAL_REPOSITORY, Origin, is_official_build};
use doma_snapshot::Source;
use jiff::Timestamp;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use world::{Latest, Release};

/// One look a day is enough, however often somebody signs in.
const EVERY: i64 = 20 * 60 * 60;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// There is no way to the network, or a server has a bad day. Later it can work.
    #[error("{0}")]
    Offline(String),
    /// Nobody has it.
    #[error("{0}")]
    Missing(String),
    /// It makes no sense, however often one tries.
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
    #[error("The profile has changed since Doma looked for updates. Check again.")]
    Changed,
    /// Trying out the new versions would compile Doma. That is for the owner to decide.
    #[error("There are newer changes, but their finished programs aren't there yet.")]
    Unfinished,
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
        // As long as it is still on the disk.
        if trial::link(&places.state).exists()
            && let Some(before) = Found::load(places)
        {
            found.remember(&before);
        }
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
    /// What the profile has to call it from now on, if that changes: another release.
    name: Option<String>,
    /// Its address in a lock file.
    original: Value,
    commit: String,
    /// The versions before and after, for the owner.
    from: String,
    to: String,
    /// What it changes.
    news: Option<String>,
}

/// What the build of a profile stands for, if that is a place that can be asked for newer versions.
fn origin(build: &str) -> Result<Origin, Error> {
    if is_official_build(build) {
        return Ok(Origin::Release(build.into()));
    }
    let nowhere = || {
        Error::Refused(format!(
            "Doma can't look for a newer version of \"{build}\", because that isn't a release or the address of a fork."
        ))
    };
    // This also reads the short forms, such as `github:mira/doma/next`, and refuses addresses that aren't safe.
    let source = match build.contains([':', '/']) {
        true => doma_snapshot::parse_source(build).map_err(|_| nowhere())?,
        false => return Err(nowhere()),
    };
    let address = match source {
        Source::Repository {
            url,
            revision: Some(revision),
            ..
        } => format!("{url}#{revision}"),
        Source::Repository { url, .. } | Source::Link { url } => url,
        _ => return Err(nowhere()),
    };
    match Origin::of(&address) {
        origin @ Origin::Repository { .. } => Ok(origin),
        _ => Err(nowhere()),
    }
}

/// The address of the repository, for Git.
fn repository(origin: &Origin) -> &str {
    match origin {
        Origin::Repository { address, .. } => address,
        _ => OFFICIAL_REPOSITORY,
    }
}

/// The address of a build in a lock file. It has to say the same as the one in the profile, or a snapshot wouldn't use it.
fn original(origin: &Origin) -> Value {
    let mut original = match origin.on_github() {
        // The short form is what Nix can download without Git.
        Some((owner, repo)) => json!({"owner": owner, "repo": repo, "type": "github"}),
        None => json!({"type": "git", "url": repository(origin)}),
    };
    if let Origin::Release(name)
    | Origin::Repository {
        at: At::Branch(name) | At::Release(name) | At::Commit(name),
        ..
    } = origin
    {
        original["ref"] = json!(name);
    }
    original
}

/// What tells which of two releases is newer. One for testers, such as `1.1-rc1`, comes before `1.1`.
fn order(release: &str) -> (Vec<u64>, bool, &str) {
    let (numbers, testers) = release.split_once('-').unwrap_or((release, ""));
    let mut numbers: Vec<u64> = numbers
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect();
    // 1.0 and 1.0.0 are the same one.
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    (numbers, testers.is_empty(), testers)
}

/// A tag that names a version.
#[derive(Clone, Copy)]
struct Tag<'a> {
    /// As it is written there: `v1.0`.
    name: &'a str,
    /// `1.0`
    release: &'a str,
    commit: &'a str,
}

/// The releases among the tags of a repository.
fn releases(branches: &[(String, String)]) -> impl Iterator<Item = Tag<'_>> {
    branches.iter().filter_map(|(name, commit)| {
        let name = name.strip_prefix("refs/tags/")?;
        // A signed tag is listed twice. The second line has the commit it stands for.
        let name = name.strip_suffix("^{}").unwrap_or(name);
        let release = name.strip_prefix('v').unwrap_or(name);
        // Somebody else chose the name, and no version is that long.
        (is_official_build(release) && name.len() <= 40).then_some(Tag {
            name,
            release,
            commit,
        })
    })
}

/// The commit of `HEAD` or of a branch or tag by its whole name.
fn commit_of<'a>(branches: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let found = branches.iter().rfind(|(other, _)| other == name);
    found.map(|(_, commit)| commit.as_str())
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// The build that the profile names, as it is now.
fn this_build(build: &str, world: &dyn World, watch: &dyn Watch) -> Result<Build, Error> {
    let origin = origin(build)?;
    let branches = world.branches(repository(&origin), watch)?;
    let find = |name: String| commit_of(&branches, &name);
    let commit = match &origin {
        Origin::Repository { at, .. } => match at {
            At::Default => find("HEAD".into()),
            At::Commit(commit) => Some(commit.as_str()),
            // In the order of a snapshot. A branch can be called like a version, too.
            At::Branch(name) | At::Release(name) => find(format!("refs/heads/{name}"))
                .or_else(|| find(format!("refs/tags/{name}^{{}}")))
                .or_else(|| find(format!("refs/tags/{name}"))),
        },
        _ => {
            let wanted = order(build);
            let tags = releases(&branches).filter(|tag| order(tag.release) == wanted);
            tags.last().map(|tag| tag.commit)
        }
    };
    let commit = commit.ok_or_else(|| {
        Error::Failed(format!(
            "There is no Doma build \"{build}\" at {}.",
            repository(&origin)
        ))
    })?;
    Ok(Build {
        name: None,
        commit: commit.into(),
        original: original(&origin),
        from: build.into(),
        to: build.into(),
        news: None,
    })
}

/// A newer version of the build that the profile names: the next release of the same repository, or what was added to its
/// branch.
fn newer_build(
    build: &str,
    locked: Option<&Lock>,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Option<Build>, Error> {
    let origin = origin(build)?;
    let (release, branch) = match &origin {
        Origin::Repository { at, .. } => match at {
            // The owner chose exactly this one.
            At::Commit(_) => return Ok(None),
            At::Release(tag) => (Some(tag.strip_prefix('v').unwrap_or(tag)), None),
            At::Branch(name) => (None, Some(name.as_str())),
            At::Default => (None, None),
        },
        _ => (Some(build), None),
    };
    let branches = world.branches(repository(&origin), watch)?;
    if let Some(present) = release {
        return Ok(newer_release(&origin, present, &branches));
    }
    let head = branch.map_or("HEAD".into(), |name| format!("refs/heads/{name}"));
    let Some(newest) = commit_of(&branches, &head) else {
        // A tag stays where it is.
        return Ok(None);
    };
    let present = locked.and_then(Lock::build);
    let present = present.as_ref().and_then(Input::revision);
    // Without a lock file, the newest one is what the profile uses anyway.
    let older = present.filter(|present| *present != newest);
    Ok(older.map(|present| Build {
        name: None,
        original: original(&origin),
        commit: newest.into(),
        from: short(present).into(),
        to: short(newest).into(),
        news: news(&origin, branch, present, newest, world),
    }))
}

fn newer_release(origin: &Origin, present: &str, branches: &[(String, String)]) -> Option<Build> {
    let is_finished = |release: &str| order(release).1;
    let newest = releases(branches)
        .filter(|tag| order(tag.release) > order(present))
        .filter(|tag| is_finished(tag.release) || !is_finished(present))
        // The last one of the same release, which is the commit behind a signed tag.
        .max_by_key(|tag| order(tag.release))?;
    let next = match origin {
        Origin::Repository { address, .. } => Origin::Repository {
            address: address.clone(),
            at: At::Release(newest.name.into()),
        },
        _ => Origin::Release(newest.release.into()),
    };
    Some(Build {
        name: Some(next.build()),
        original: original(&next),
        commit: newest.commit.into(),
        from: present.into(),
        to: newest.release.into(),
        news: None,
    })
}

/// What was added to a branch after the present commit, if its host tells: `“Refuse import cycles” and 3 more.`
fn news(
    origin: &Origin,
    branch: Option<&str>,
    present: &str,
    newest: &str,
    world: &dyn World,
) -> Option<String> {
    let commits = world
        .latest(
            repository(origin),
            Latest::Commits(branch.unwrap_or("HEAD")),
        )
        .inspect_err(|error| tracing::warn!(%error, "what has changed in Doma"))
        .ok()?;
    // Somebody may have added even more in the meantime.
    let mut commits = commits.iter().skip_while(|commit| commit.name != newest);
    let title = &commits
        .next()
        .filter(|commit| !commit.title.is_empty())?
        .title;
    Some(match commits.position(|commit| commit.name == present) {
        Some(0) => format!("“{title}”"),
        Some(more) => format!("“{title}” and {more} more."),
        // The host lists only the latest ones.
        None => format!("“{title}” and more."),
    })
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
    match release.packages() {
        Some(own) => is_listed(&packages, &own, world),
        None => Ok(false),
    }
}

/// Whether a package set is a version of the channel that the Doma build with the package set `own` follows. NixOS only
/// ever lists what it has built and tested itself.
fn is_listed(packages: &Input, own: &Input, world: &dyn World) -> Result<bool, Error> {
    let (Some(channel), Some(revision)) = (lock::channel(&own.original), packages.revision())
    else {
        return Ok(false);
    };
    let listed = world.earlier(&channel, revision)?;
    Ok(listed.is_some_and(|listed| listed.revision == revision) && packages.place() == own.place())
}

/// Whether a profile's lock file was written for the build that the profile names. If not, the build got another name
/// since, and [`lock_for`] makes the one that belongs to it.
pub fn is_for(build: &str, lock: &[u8]) -> bool {
    let lock = Lock::parse(lock).ok().and_then(|lock| lock.build());
    let (Some(asked), Ok(origin)) = (lock.map(|build| build.original), origin(build)) else {
        // Whoever builds it says what is wrong.
        return true;
    };
    // The one that a system brings is for the release it was made with, and doesn't say which one that is. For any other
    // build, it names no commit.
    if asked["type"] == "indirect" {
        return matches!(origin, Origin::Release(_));
    }
    let wanted = original(&origin);
    let text = |of: &Value, key: &str| of[key].as_str().unwrap_or_default().to_owned();
    let same_place = ["type", "owner", "repo", "url"]
        .iter()
        .all(|key| text(&asked, key).eq_ignore_ascii_case(&text(&wanted, key)));
    let name = text(&asked, "ref");
    let name = name.strip_prefix("refs/heads/").unwrap_or(&name);
    same_place
        && match &origin {
            Origin::Release(release) => {
                let name = name.strip_prefix("refs/tags/").unwrap_or(name);
                let name = name.strip_prefix('v').unwrap_or(name);
                name.is_empty() || (is_official_build(name) && order(name) == order(release))
            }
            _ => name == text(&wanted, "ref"),
        }
}

/// The lock file for a profile that names another build than before: the commit of the build, and the versions it was made
/// with. `present` is the lock file that the profile has. This asks the network.
pub fn lock_for(
    build: &str,
    present: &[u8],
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Vec<u8>, Error> {
    let mut lock = build_lock(&this_build(build, world, watch)?, world, watch)?;
    let present = Lock::parse(present).ok().and_then(|lock| lock.packages());
    // Nobody gets older apps with another Doma. But a stranger's package set doesn't stay behind either.
    if let (Some(present), Some(own)) = (present, lock.packages())
        && present.time() > own.time()
        && is_listed(&present, &own, world)?
    {
        lock.pin(&own, &present.locked);
    }
    Ok(lock.to_bytes())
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
            text: build.news.clone(),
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
