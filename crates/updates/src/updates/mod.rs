//! Updates (docs/DESIGN.md, "Doma Update"): checks for security fixes, and tests new versions before it offers them.
//!
//! All computers of a profile use the same versions, because there is one `flake.lock`. So an update is one new lock file,
//! an ordinary change of the profile that the owner commits, and that the other computers get like any other.
//!
//! 1. [`look`] asks whether there is a newer Doma build or package set, and what people wrote about it. That is some hundred
//!    kilobytes at most, because the owner may be on the internet through a phone.
//! 2. [`prepare`] downloads what the new versions are made of, and says exactly what they change here.
//! 3. [`trial::try_out`] builds the whole system with the new versions and starts what is in it, apart from the running
//!    system. Only what has passed gets into the profile. Doma itself is never compiled for that: if its finished programs
//!    aren't there, the owner hears it and decides.
//! 4. [`Found::proposal`] is the change. Until then, nothing in the profile is different.
//!
//! Only the first of them ever happens without the owner, and nothing here happens by itself. Whoever has a reason to look,
//! such as a sign-in, asks [`is_due`] first.

mod builds;
mod compare;
mod fixes;
mod found;
mod in_short;
mod lock;
mod news;
mod parts;
mod run;
pub mod trial;
pub mod world;

pub use builds::builds_at;
pub use fixes::{Fix, Fixes};
pub use found::{Found, Proposal, write_changes};
pub use lock::{Input, Lock};
pub use parts::Inside;
pub use world::{Internet, World};

use crate::Catalog;
use crate::catalog::make::{Listings, Maker};
use doma_bus::types::{News as Notes, Update};
use doma_profile::{At, OFFICIAL_REPOSITORY, Origin, is_official_build};
use doma_snapshot::Source;
use found::{Download, Next};
use jiff::Timestamp;
use news::{News, Read};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use world::{Latest, Release};

/// One look a day is enough, however often somebody signs in.
const EVERY: i64 = 20 * 60 * 60;

/// In seconds. What people write about nixpkgs in one day is some 50 KB. If more time than this lies between two versions, a
/// check says only that there is something newer.
const FAR: i64 = 14 * 24 * 60 * 60;

/// In the source of a Doma build: what its finished programs are, and how large (`nix/programs.sh`).
const PROGRAMS: &str = "nix/programs.json";
const ARCHIVES: &str = "nix/archives.json";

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
    /// The disk is full.
    #[error("There isn't enough room on the disk for the new versions.")]
    Full,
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
    /// Does this as soon as nobody wants the work any more. At once, if that is so already.
    fn when_cancelled(&self, _what: Box<dyn FnOnce() + Send>) {}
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
    /// The Doma build that the profile names, or the absolute path chosen on this computer.
    pub build: &'a str,
    /// The profile's `flake.lock`, if it has one.
    pub lock: Option<&'a [u8]>,
    /// The apps of all computers, by their names in nixpkgs.
    pub apps: &'a [String],
    /// Those of this one.
    pub here: &'a [String],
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

/// Everything that a system and the set of its apps need: what [`Now::running`] is made from. `nix` is the program.
pub fn inside(nix: &Path, paths: &[PathBuf]) -> Result<Inside, Error> {
    let mut list = run::nix(nix, &["path-info", "--recursive"]);
    list.args(paths);
    let list = run::run(list, "see what the system is made of", &Quiet)?;
    Ok(Inside::of(String::from_utf8_lossy(&list).lines()))
}

/// Looks for a newer Doma build and package set, and notes what was found in [`Places::state`]. Blocks while it asks the
/// network, and downloads nothing but the answers. The profile stays as it is.
pub fn look(
    now: &Now,
    at: Timestamp,
    places: &Places,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Found, Error> {
    let mut found = Found::new(at.to_string(), now.build, now.lock);
    let before = Found::load(places);
    let locked = now.lock.map(Lock::parse).transpose()?;
    let folder = Path::new(now.build).is_absolute();
    let newer = if folder {
        // The folder matches again. Drop a stale rebuild even when the package channel is offline.
        // A previous offer of packages, on the other hand, is still good until the channel answers.
        if before
            .as_ref()
            .is_none_or(|old| old.folder_snapshot.is_some() || !old.is_about(now.build, now.lock))
        {
            found.save(places)?;
        }
        // No package set to follow yet. Never ask the web for the build that a folder replaces.
        if locked.is_none() {
            found.save(places)?;
            return Ok(found);
        }
        Ok(None)
    } else {
        watch.say("Looking for a newer Doma", Some(10));
        newer_build(now.build, locked.as_ref(), world, watch)
    };
    let present = match locked {
        Some(locked) => locked,
        // Until its first update, a profile uses the versions that its build was released with.
        None => sketch(&this_build(now.build, world, watch)?, world, watch)?,
    };
    // Without a way to that repository, there still can be fixes for everything else.
    let newer = newer.unwrap_or_else(|error| {
        tracing::warn!(%error, "looking for a newer Doma");
        None
    });
    stop(watch)?;
    // Without anything newer, what is new in the present Doma stays there to be read.
    found.news = match &newer {
        _ if folder => None,
        Some(build) => notes(build, world, watch),
        None => before.as_ref().and_then(|before| before.news_of(now.lock)),
    };
    stop(watch)?;
    let next = match &newer {
        Some(build) => sketch(build, world, watch).unwrap_or_else(|error| {
            tracing::warn!(%error, "what the newer Doma was made with");
            present.clone()
        }),
        None => present.clone(),
    };
    stop(watch)?;

    watch.say("Looking for new versions", Some(50));
    let mut known = before.as_ref().and_then(|before| before.read.clone());
    let packages = newest_packages(&present, &next, &mut known, world, watch)?;
    stop(watch)?;
    let revision = |lock: &Lock| lock.packages()?.revision().map(str::to_owned);
    let same_packages = packages.is_none() && revision(&next) == revision(&present);

    if newer.is_none() && same_packages {
        // What was tried earlier is running by now, or was given up. Nix can clear it away.
        trial::forget(&places.state);
    } else {
        let mut list: Vec<Update> = newer.iter().map(Build::line).collect();
        if !same_packages && let Some(from) = present.packages() {
            let to = packages.as_ref().map(|release| release.revision.clone());
            let to = to.or_else(|| revision(&next)).unwrap_or_default();
            // Doma can bring a package set that isn't in the channel yet.
            let read = known.take().filter(|read| read.to == to);
            let read = read.or_else(|| read_news(&from, &to, None, world, watch).ok());
            stop(watch)?;
            list.extend(rough_differences(now, &from, read.as_ref(), places));
            compare::arrange(&mut list);
            known = read;
        }
        found.download = newer
            .as_ref()
            .and_then(|build| download_size(build, places, same_packages, world, watch));
        stop(watch)?;
        let doma = newer.as_ref().map(|build| found::Commit {
            original: build.original.clone(),
            commit: build.commit.clone(),
        });
        let name = newer.and_then(|build| build.name);
        found.offer(name, Next { doma, packages }, list);
        if let Some(before) = &before {
            found.remember(before, trial::link(&places.state).exists());
        }
    }
    found.read = known;
    found.save(places)?;
    Ok(found)
}

/// Downloads what the new versions are made of, writes the lock file for them, and says exactly what they change. That are
/// some seventy megabytes, so it waits until the owner wants the new versions. Blocks, and the profile stays as it is.
pub fn prepare(
    now: &Now,
    found: &mut Found,
    places: &Places,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<(), Error> {
    found.can_be_taken(now.build, now.lock)?;
    let Some(next) = found.next.clone().filter(|_| found.lock.is_none()) else {
        return Ok(());
    };
    let present = match now.lock {
        Some(lock) => Lock::parse(lock)?,
        None => build_lock(&this_build(now.build, world, watch)?, world, watch)?,
    };
    let mut lock = match &next.doma {
        Some(found::Commit { original, commit }) => {
            let build = Build::at(original.clone(), commit.clone(), now.build);
            build_lock(&build, world, watch)?
        }
        None => present.clone(),
    };
    if let Some(release) = &next.packages {
        pin_packages(&mut lock, release, world, watch)?;
    }
    stop(watch)?;
    if lock == present {
        found.is_nothing();
        found.save(places)?;
        return found.can_be_taken(now.build, now.lock);
    }
    let doma = found.list.iter().find(|update| update.name == "doma");
    let mut list: Vec<Update> = doma.cloned().into_iter().collect();
    list.extend(differences(
        now, &present, &lock, &next, found, places, world, watch,
    )?);
    compare::arrange(&mut list);
    stop(watch)?;
    found.is_exactly(lock.to_bytes(), list);
    found.save(places)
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
    /// The tag of a release.
    tag: Option<String>,
    /// What was added to a branch. For a release, [`notes`] reads its page.
    news: Option<Notes>,
}

impl Build {
    /// One that goes by its present name.
    fn at(original: Value, commit: String, name: &str) -> Build {
        Build {
            name: None,
            original,
            commit,
            from: name.into(),
            to: name.into(),
            tag: None,
            news: None,
        }
    }

    fn line(&self) -> Update {
        Update {
            name: "doma".into(),
            title: "Doma".into(),
            from: self.from.clone(),
            to: self.to.clone(),
            text: self.news.as_ref().and_then(in_short::sentence),
            ..Update::default()
        }
    }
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
    Ok(Build::at(original(&origin), commit.into(), build))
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
        tag: None,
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
        tag: Some(newest.name.into()),
        news: None,
    })
}

/// What was added to a branch after the present commit, if its host tells.
fn news(
    origin: &Origin,
    branch: Option<&str>,
    present: &str,
    newest: &str,
    world: &dyn World,
) -> Option<Notes> {
    let commits = world
        .latest(
            repository(origin),
            Latest::Commits(branch.unwrap_or("HEAD")),
        )
        .inspect_err(|error| tracing::warn!(%error, "what has changed in Doma"))
        .ok()?;
    // Somebody may have added even more in the meantime.
    let added: Vec<_> = commits
        .iter()
        .skip_while(|commit| commit.name != newest)
        .collect();
    let titles = |added: &[&world::Entry]| {
        let titles = added.iter().map(|commit| in_short::line(&commit.title));
        titles.take(in_short::MOST).collect::<Vec<String>>()
    };
    // The host lists only the latest ones.
    let until = added.iter().position(|commit| commit.name == present);
    let lines = titles(&added[..until.unwrap_or(added.len())]);
    lines.first().filter(|line| !line.is_empty())?;
    Some(Notes {
        version: None,
        more: until.map(|until| (until - lines.len()) as u64),
        page: in_short::page(origin, &format!("compare/{present}...{newest}")),
        lines,
    })
}

/// What is new in a build: what was added to its branch, or the lines **In short** on the page of its release.
fn notes(build: &Build, world: &dyn World, watch: &dyn Watch) -> Option<Notes> {
    let Some(tag) = &build.tag else {
        return build.news.clone();
    };
    let page = file_of(
        build,
        &format!("docs/releases/v{}.md", build.to),
        world,
        watch,
    );
    let page = page
        .inspect_err(|error| tracing::info!(%error, "what is new in the newer Doma"))
        .unwrap_or_default();
    let place = Origin::of(&place_of(build)?);
    Some(Notes {
        version: Some(build.to.clone()),
        lines: in_short::lines(&String::from_utf8_lossy(&page)),
        more: Some(0),
        page: in_short::page(&place, &format!("releases/tag/{tag}")),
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

/// What stands for a build in a repository.
fn place_of(build: &Build) -> Option<String> {
    let text = |key: &str| build.original[key].as_str();
    match text("type")? {
        "github" => Some(format!(
            "https://github.com/{}/{}",
            text("owner")?,
            text("repo")?
        )),
        _ => text("url").map(str::to_owned),
    }
}

/// One file of a build, without downloading the build.
fn file_of(
    build: &Build,
    path: &str,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Vec<u8>, Error> {
    let place = place_of(build).unwrap_or_default();
    let file = world.file(&place, &build.commit, path, watch)?;
    file.ok_or_else(|| Error::Refused(format!("This Doma build can't be used: it has no {path}.")))
}

/// The versions that a build was made with, only to compare them. Nix wouldn't take this one: nobody has downloaded the
/// build yet, so its hash isn't known.
fn sketch(build: &Build, world: &dyn World, watch: &dyn Watch) -> Result<Lock, Error> {
    let own = file_of(build, found::LOCK, world, watch)?;
    let locked = json!({"rev": build.commit});
    Lock::of_build(&own, build.original.clone(), locked)
}

/// The finished programs of a build that aren't on this computer yet, and how much each of them is to download, in bytes.
/// `None` if its source doesn't say.
fn download_size(
    build: &Build,
    places: &Places,
    all: bool,
    world: &dyn World,
    watch: &dyn Watch,
) -> Option<Download> {
    let platform = format!("{}-linux", std::env::consts::ARCH);
    let place = place_of(build)?;
    // Old official tags have no archives. For other sources a missing file still means
    // a legacy build, but an unanswered request leaves the size unknown.
    let legacy =
        place == OFFICIAL_REPOSITORY && build.tag.is_some() && order(&build.to) <= order("0.2.6");
    let mut archives = 0;
    if !legacy && let Some(text) = world.file(&place, &build.commit, ARCHIVES, watch).ok()? {
        let next: Value = serde_json::from_slice(&text).ok()?;
        archives = archive_bytes(&next, build, &platform, places)?;
        if next["format"] == 2 {
            // A complete Cargo list replaces the old cache, even if a copy of its list remains.
            return Download::of(BTreeMap::new(), archives, all);
        }
    }

    let text = file_of(build, PROGRAMS, world, watch);
    let text = text
        .inspect_err(|error| tracing::info!(%error, "how large the newer Doma is"))
        .ok()?;
    let listed: Value = serde_json::from_slice(&text).ok()?;
    let base = listed.get(&platform)?.as_object()?;
    if base.is_empty() {
        return None;
    }
    let missing = base.iter();
    let missing = missing.filter(|(path, _)| !Path::new(path).exists());
    let sizes = missing.map(|(path, program)| Some((path.clone(), program["fileSize"].as_u64()?)));
    let sizes: BTreeMap<String, u64> = sizes.collect::<Option<_>>()?;
    Download::of(sizes, archives, all)
}

/// Only an estimate. The Nix plan from the pinned source checks the complete
/// manifest and all downloads at install time. Release attachments never tell
/// this computer what to install.
fn archive_bytes(next: &Value, build: &Build, platform: &str, places: &Places) -> Option<u64> {
    if next["system"] != platform || (build.tag.is_some() && next["version"] != build.to) {
        return None;
    }
    let programs = next["programs"].as_object()?;
    let complete = match next["format"].as_u64()? {
        1 if world::is_commit(next["base"].as_str()?)
            && next["baseNarHash"].as_str()?.strip_prefix("sha256-")?.len() == 44 =>
        {
            false
        }
        2 => {
            // Only the chosen source knows the full inventory. A future version
            // can add and retire programs without changing this computer first.
            let version = next["version"].as_str()?;
            if next.as_object()?.len() != 5
                || platform != "x86_64-linux"
                || !world::is_commit(next["source"].as_str()?)
                || version.split('.').count() != 3
                || !version.split('.').all(decimal)
                || !programs.contains_key("doma")
                || !programs.contains_key("doma-boot-menu.efi")
                || programs.contains_key("doma-try") != version.ends_with(".0")
            {
                return None;
            }
            true
        }
        _ => return None,
    };
    let here = std::fs::read(places.shipped.join("archives.json")).ok();
    let here: Option<Value> = here.and_then(|text| serde_json::from_slice(&text).ok());
    let here = here.filter(|here| {
        here["format"] == next["format"]
            && here["system"] == next["system"]
            && (complete
                || (here["base"] == next["base"] && here["baseNarHash"] == next["baseNarHash"]))
    });
    let hash = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let size = |n: u64| (1..=536_870_912).contains(&n);
    let mut total = 0u64;
    for (name, entry) in programs {
        let compressed = entry["fileSize"].as_u64()?;
        let sha = entry["sha256"].as_str()?;
        let bucket = entry["bucket"].as_str()?;
        let valid_name = if complete {
            matches!(name.as_str(), "doma" | "doma-boot-menu.efi")
                || name.strip_prefix("doma-").is_some_and(|suffix| {
                    !suffix.is_empty()
                        && suffix
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
        } else {
            matches!(name.as_str(), "doma-calculator" | "doma-mail")
        };
        if !valid_name
            || entry.as_object()?.len() != 6
            || !(bucket == "programs"
                || bucket
                    .strip_prefix("programs-")
                    .is_some_and(|n| decimal(n) && n != "0" && n != "1"))
            || !size(compressed)
            || !size(entry["unpackedSize"].as_u64()?)
            || !hash(sha)
            || !hash(entry["binarySha256"].as_str()?)
            || entry["archive"] != format!("{name}-{sha}.tar.zst")
        {
            return None;
        }
        // Try Doma is only in the installer, never a download for this system.
        if name != "doma-try"
            && !here
                .as_ref()
                .is_some_and(|here| here["programs"][name] == *entry)
        {
            total = total.checked_add(compressed)?;
        }
    }
    Some(total)
}

fn decimal(text: &str) -> bool {
    !text.is_empty()
        && (text == "0" || !text.starts_with('0'))
        && text.bytes().all(|b| b.is_ascii_digit())
}

/// Downloads a build and takes over the versions that it was made with.
fn build_lock(build: &Build, world: &dyn World, watch: &dyn Watch) -> Result<Lock, Error> {
    let pinned = world.pin(&build.original, None, &build.commit, watch)?;
    let path = pinned.folder.join(found::LOCK);
    let own = std::fs::read(&path).map_err(|_| {
        Error::Refused("This Doma build can't be used: it has no flake.lock.".into())
    })?;
    Lock::of_build(&own, build.original.clone(), pinned.locked)
}

/// The newest version in the channel of the package set, if it is newer than the one that comes with `next`. What was read
/// about it is `known` afterwards.
fn newest_packages(
    present: &Lock,
    next: &Lock,
    known: &mut Option<Read>,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Option<Release>, Error> {
    let (Some(from), Some(own)) = (present.packages(), next.packages()) else {
        return Ok(None);
    };
    let Some(channel) = lock::channel(&own.original) else {
        tracing::info!(
            "the package set of this Doma build follows no channel, so it changes only with the build"
        );
        return Ok(None);
    };
    let release = world.newest(&channel)?;
    if own.is_at(&release.revision) {
        return Ok(None);
    }
    watch.say("Reading what is new", Some(75));
    // Another channel has a history of its own.
    let same = lock::channel(&from.original).as_ref() == Some(&channel);
    let read = match same {
        true => read_news(&from, &release.revision, known.take(), world, watch),
        false => only_the_time(&from, &release.revision, world, watch),
    };
    let read = match read {
        Ok(read) => read,
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        Err(error) => {
            // They are newer all the same, as a channel only goes forward. It just isn't known what they are.
            tracing::warn!(%error, "what has changed in nixpkgs");
            return Ok(Some(release));
        }
    };
    // A new Doma can be ahead of the channel. Nobody gets older versions as an update. An archive says nothing about its
    // time, but it only ever comes from the channel itself.
    let is_archive = own.locked["type"] == "tarball";
    let newer = is_archive || read.time.is_some_and(|time| time > own.time());
    *known = Some(read);
    Ok(newer.then_some(release))
}

/// Reads what people wrote about the changes since a version of the package set. What is `known` from the last look isn't
/// asked for again.
fn read_news(
    from: &Input,
    to: &str,
    known: Option<Read>,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Read, Error> {
    let first = from.revision().unwrap_or_default();
    let known = known.filter(|known| known.from == first && known.whole && known.time.is_some());
    let mut read = match known {
        Some(known) if known.to == to => return Ok(known),
        Some(known) => known,
        None => Read {
            from: first.into(),
            to: first.into(),
            time: Some(from.time()),
            whole: true,
            news: News::default(),
        },
    };
    // First only when it was made. How much there is to read depends on that.
    let alone = only_the_time(from, to, world, watch)?;
    let since = read.time.unwrap_or(0);
    let far = alone
        .time
        .is_none_or(|time| time <= since || time - since > FAR);
    if far || !world::is_commit(&read.to) {
        return Ok(alone);
    }
    stop(watch)?;
    let commits = world.commits(Some(&read.to), to, watch)?;
    read.time = alone.time;
    read.news.add(&commits);
    read.to = to.into();
    Ok(read)
}

/// For versions that lie too far apart to read everything in between.
fn only_the_time(
    from: &Input,
    to: &str,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Read, Error> {
    let commits = world.commits(None, to, watch)?;
    Ok(Read {
        from: from.revision().unwrap_or_default().into(),
        to: to.into(),
        time: commits.first().map(|commit| commit.time),
        whole: false,
        news: News::default(),
    })
}

/// Pins the package set of a lock to a version of its channel.
fn pin_packages(
    lock: &mut Lock,
    release: &Release,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<(), Error> {
    let Some(packages) = lock.packages() else {
        return Ok(());
    };
    if packages.is_at(&release.revision) {
        return Ok(());
    }
    let pinned = world.pin(&packages.original, Some(release), &release.revision, watch)?;
    let time = pinned.locked["lastModified"].as_i64().unwrap_or(0);
    // The look knew that already, unless nobody could tell it.
    if pinned.locked["type"] == "tarball" || time > packages.time() {
        lock.pin(&packages, &pinned.locked);
    }
    Ok(())
}

/// What the new versions change, in lines for the owner, by what people wrote about them.
fn rough_differences(now: &Now, from: &Input, read: Option<&Read>, places: &Places) -> Vec<Update> {
    let Some(read) = read.filter(|read| read.whole) else {
        let day = |time: Option<i64>| {
            let time = Timestamp::from_second(time.filter(|time| *time > 1_000_000_000)?);
            Some(time.ok()?.strftime("%-d %B").to_string())
        };
        let time = read.and_then(|read| read.time);
        return vec![Update {
            name: PACKAGES.into(),
            title: "Apps and the system".into(),
            from: day(Some(from.time())).unwrap_or_else(|| "Older".into()),
            to: day(time).unwrap_or_else(|| "Newer".into()),
            text: Some("Update finds out which ones they are.".into()),
            ..Update::default()
        }];
    };
    let old = known_catalog(from, places);
    let sides = compare::Sides {
        old: old.as_ref(),
        new: None,
        news: &read.news,
        apps: now.apps,
        running: now.running,
    };
    mark(sides.list(), now)
}

/// What a package set as a whole is called in the list.
const PACKAGES: &str = "nixpkgs";

/// Says which apps aren't on this computer.
fn mark(mut list: Vec<Update>, now: &Now) -> Vec<Update> {
    for update in &mut list {
        update.elsewhere = now.apps.contains(&update.name) && !now.here.contains(&update.name);
        if update.elsewhere && update.text.is_none() {
            update.text = Some(
                "Isn't on this computer. The ones that have it build it when they get the changes."
                    .into(),
            );
        }
    }
    list
}

/// What the new versions change, in lines for the owner, by the list of everything that is in them.
#[allow(clippy::too_many_arguments)]
fn differences(
    now: &Now,
    present: &Lock,
    next: &Lock,
    wanted: &Next,
    found: &Found,
    places: &Places,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Vec<Update>, Error> {
    let (Some(from), Some(to)) = (present.packages(), next.packages()) else {
        return Ok(Vec::new());
    };
    if from.locked == to.locked {
        return Ok(Vec::new());
    }
    let Some(new) = catalog(&to, wanted.packages.as_ref(), places, world, watch)? else {
        return Ok(Vec::new());
    };
    stop(watch)?;
    // What is installed can also be seen in the running system.
    let old = known_catalog(&from, places);
    let known = found
        .read
        .clone()
        .filter(|read| read.whole && read.to == new.revision());
    let read = match known {
        Some(read) => Ok(read.news),
        None => {
            let earlier = old.as_ref().map(Catalog::revision).or(from.revision());
            let commits = world.commits(earlier, new.revision(), watch);
            commits.map(|commits| News::read(&commits))
        }
    };
    let news = match read {
        Ok(news) => news,
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        // The new versions close the holes all the same. It just isn't known which.
        Err(error) => {
            tracing::warn!(%error, "which updates are security fixes");
            News::default()
        }
    };
    let sides = compare::Sides {
        old: old.as_ref(),
        new: Some(&new),
        news: &news,
        apps: now.apps,
        running: now.running,
    };
    Ok(mark(sides.list(), now))
}

/// Bytes in words: `45 MB`, `1.3 GB`.
pub fn size(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        large if large >= 999.5 => format!("{:.1} GB", large / 1e3),
        mega => format!("{:.0} MB", mega.max(1.0)),
    }
}

/// The catalog of a version of the package set, if it is on this computer.
fn known_catalog(packages: &Input, places: &Places) -> Option<Catalog> {
    let known = [
        places.cache.join(waiting(packages.revision()?)),
        places.cache.join(crate::catalog::FILE),
        places.shipped.join(crate::catalog::FILE),
    ];
    let mut known = known.iter().filter_map(|path| Catalog::open(path).ok());
    known.find(|catalog| packages.is_at(catalog.revision()))
}

/// The catalog of one version of the package set: one that is here already, or a new one in the cache.
fn catalog(
    packages: &Input,
    release: Option<&Release>,
    places: &Places,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<Option<Catalog>, Error> {
    if let Some(known) = known_catalog(packages, places) {
        return Ok(Some(known));
    }
    let Some(revision) = packages.revision() else {
        return Ok(None);
    };
    let own = places.cache.join(waiting(revision));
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
    watch.say("Downloading what is new", None);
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
