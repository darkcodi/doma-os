//! What the bus calls. Each of these gathers what the module behind it needs to know about this computer, and runs it
//! apart from the bus, as a job if it can take long.

use super::file_versions as versions_of_files;
use super::open::reviewed;
use super::open::{Opener, is_other_code, names, repository_of};
use super::{Here, Work, git_host, nix, secrets};
use crate::apps::{self, Exactly};
use crate::builds;
use crate::caller::Caller;
use crate::held::Held;
use crate::jobs::{Handle, Order};
use crate::places::{self, set_local};
use crate::service::{Loaded, News, Now, Service};
use crate::sets::Set;
use crate::{Failure, Result};
use doma_bus::types::{
    Access, Asking, BuildsAt, FileVersion, GitState, Opened, Repository, SourcePreparation, Sources,
};
use doma_guard::files::Include;
use doma_history::{Cancel, KeyHolder, NoKey};
use doma_profile::{Change, Hardware, Profile, Setup, is_official_build};
use doma_snapshot::{
    Build, Computer, Frozen, Options, Snapshot, Source, locked_commit, locked_time, resolve_with,
};
use doma_updates::updates::{self, Internet, World};
use serde_json::{Value, json};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// What these calls remember in between.
#[derive(Default)]
pub struct Others {
    pub(super) opener: Opener,
}

impl Work for Handle {
    fn say(&self, text: &str, percent: Option<u8>) {
        Handle::say(self, text, percent);
    }
    fn is_cancelled(&self) -> bool {
        self.stop.is_set()
    }
}

/// This computer, whether it has a profile already or not.
struct Own {
    setup: Setup,
    computer: String,
    computers: Vec<String>,
    ssh_key: Option<PathBuf>,
    /// `None`: there is no profile yet.
    profile: Option<Profile>,
}

impl Own {
    fn of(service: &Service) -> Result<Own> {
        let key = places::git_key(&service.places);
        // Without one, Git still reaches everything that is open to strangers.
        let ssh_key = key.exists().then_some(key);
        match service.now() {
            Now::Nothing => Ok(Own {
                setup: nothing()?,
                computer: crate::service::this_computer(&service.places),
                computers: Vec::new(),
                ssh_key,
                profile: None,
            }),
            _ => Ok(Own::from(service, &*service.loaded()?)),
        }
    }

    fn from(service: &Service, loaded: &Loaded) -> Own {
        let key = places::git_key(&service.places);
        Own {
            setup: loaded.setup.clone(),
            computer: loaded.computer.clone(),
            computers: loaded.profile.computers(),
            ssh_key: key.exists().then_some(key),
            profile: Some(loaded.profile.clone()),
        }
    }

    fn here<'a>(&'a self, service: &'a Service) -> Here<'a> {
        Here {
            places: &service.places,
            setup: &self.setup,
            computer: &self.computer,
            computers: &self.computers,
            ssh_key: self.ssh_key.as_deref(),
            profile: self.profile.as_ref(),
        }
    }
}

/// The setup of a computer without a profile, to compare the first one with.
fn nothing() -> Result<Setup> {
    let nothing = json!({"schema": doma_profile::SCHEMA, "name": "", "build": ""});
    Ok(serde_json::from_value(nothing)?)
}

/// Runs something that needs to know this computer.
pub(super) async fn with_own<T: Send + 'static>(
    service: &Arc<Service>,
    work: impl FnOnce(&Arc<Service>, Here) -> Result<T> + Send + 'static,
) -> Result<T> {
    let work = move |service: &Arc<Service>| {
        let own = Own::of(service)?;
        work(service, own.here(service))
    };
    service.apart(work).await
}

/// Runs something that changes files of the repository besides the setup, and lets Your changes know.
async fn changing<T: Send + 'static>(
    service: &Arc<Service>,
    work: impl FnOnce(Here) -> Result<T> + Send + 'static,
) -> Result<T> {
    let work = move |service: &Arc<Service>| {
        let writer = service.write()?;
        let own = Own::of(service)?;
        if own.profile.is_none() {
            return Err(Failure::no_profile());
        }
        let done = work(own.here(service));
        drop(writer);
        service.tell(News::Status);
        done
    };
    service.apart(work).await
}

// The owner's repository, and another Doma build.

/// Reads the profile in the owner's repository, for a computer that has none yet.
pub async fn open(service: &Arc<Service>, source: &str, computer: &str) -> Result<Opened> {
    read(service, source, computer, None).await
}

/// Like [`open`], with another Doma build. An empty source is the owner's own profile.
pub async fn open_on(
    service: &Arc<Service>,
    source: &str,
    computer: &str,
    build: &str,
) -> Result<Opened> {
    let build = build.trim();
    if build.is_empty() {
        return Err(Failure::refused(
            "Name a Doma build: a release such as 1.0, the address of a fork, or a folder on this computer.",
        ));
    }
    read(service, source, computer, Some(build.to_owned())).await
}

async fn read(
    service: &Arc<Service>,
    source: &str,
    computer: &str,
    build: Option<String>,
) -> Result<Opened> {
    let (source, computer) = (source.trim().to_owned(), computer.trim().to_owned());
    with_own(service, move |service, here| {
        let own = source.is_empty();
        if own && here.profile.is_none() {
            return Err(Failure::no_profile());
        }
        if !own && here.profile.is_some() {
            return Err(has_a_profile());
        }
        let source = match own {
            true => here.places.active().display().to_string(),
            false => source,
        };
        let computer = match computer.is_empty() {
            // Of the owner's own computers, it is about this one.
            true if own && !here.computers.is_empty() => Some(here.computer),
            true => None,
            false => Some(computer.as_str()),
        };
        let build = match &build {
            // As [`sources`] calls it, for whoever puts a desktop together with the build that runs here.
            Some(build) if build == LOCAL => Some(local_build(here.places).ok_or_else(|| {
                Failure::not_found(
                    "Doma lost track of its source folder. Choose it again in Doma Update.",
                )
            })?),
            Some(build) if build.starts_with("~/") => {
                Some(here.places.at_home(build).display().to_string())
            }
            build => build.clone(),
        };
        // Only a release that this computer doesn't use has to be asked for.
        let world = internet(here.places);
        let world = world.as_ref().map(|world| world as &dyn World);
        let opener = &service.others.opener;
        opener.open_with(here, &source, computer, build.as_deref(), world)
    })
    .await
}

/// Whom to ask about releases. Nobody without Nix, which downloads them.
pub(super) fn internet(places: &places::Places) -> Option<Internet> {
    let program = nix::nix(places).ok()?.places.nix.join("nix");
    Some(Internet::new("git".into(), program, places.state.clone()))
}

/// Longer than a working network needs. What is found out later still counts for the next one who asks.
const CHECK: Duration = Duration::from_secs(60);

/// Whether the build of an opened profile really is the official release that it is called. Nothing waits for this, and
/// it only ever asks about what the owner has opened.
pub async fn check_build(service: &Arc<Service>, snapshot: &str) -> Result<Opened> {
    let check = |ask: bool| {
        let id = snapshot.to_owned();
        with_own(service, move |service, here| {
            let world = internet(here.places).filter(|_| ask);
            let world = world.as_ref().map(|world| world as &dyn World);
            let opener = &service.others.opener;
            opener.check_build(here, &id, world, &updates::Quiet)
        })
    };
    match tokio::time::timeout(CHECK, check(true)).await {
        Ok(opened) => opened,
        Err(_) => check(false).await,
    }
}

/// What a repository offers as a Doma build. Nothing waits for this.
pub async fn builds_at(service: &Arc<Service>, repository: &str, branch: &str) -> Result<BuildsAt> {
    let (repository, branch) = (repository.to_owned(), branch.to_owned());
    let ask = service.apart(move |service| {
        // Nix downloads nothing for this, so it can be missing.
        let world = Internet::new("git".into(), "nix".into(), service.places.state.clone());
        let builds = updates::builds_at(&repository, &branch, &world, &updates::Quiet);
        Ok(builds?)
    });
    tokio::time::timeout(CHECK, ask).await.unwrap_or_else(|_| {
        Err(Failure::new(
            "not-reachable",
            "The repository doesn't answer. Check your network connection, or try again later.",
        ))
    })
}

/// Which build and which version of the profile are running.
pub async fn sources(service: &Arc<Service>, caller: &Caller) -> Result<Sources> {
    let mut sources = service.apart(running).await?;
    if sources.build == LOCAL && caller.is_trusted(&service.places).await {
        sources.build = service
            .apart(|service| Ok(folder_name(&service.places)))
            .await?;
    }
    Ok(sources)
}

/// Doma Update can offer this folder again. Other programs only get the label.
fn folder_name(places: &places::Places) -> String {
    local_build(places)
        .filter(|folder| Path::new(folder).is_absolute())
        .unwrap_or_else(|| LOCAL.into())
}

fn running(service: &Arc<Service>) -> Result<Sources> {
    let places = &service.places;
    let recorded = |name: &str| std::fs::read(places.recorded(name)).ok();
    let setup = recorded("setup.json").and_then(|text| serde_json::from_slice::<Setup>(&text).ok());
    let manifest = recorded("snapshot.json")
        .and_then(|text| serde_json::from_slice::<doma_snapshot::Manifest>(&text).ok());
    let named = setup
        .map(|setup| setup.build)
        .or_else(|| places.about().build);
    // Of a release, only the lock file says which code it is.
    let lock = recorded("flake.lock").unwrap_or_default();
    let locked = || locked_commit(&lock);
    let is_other = manifest
        .as_ref()
        .is_some_and(|manifest| is_other_code(places, manifest));
    let folder_commit = manifest
        .as_ref()
        .and_then(|m| m.folder_revision.as_ref())
        .map(|v| v.commit.clone());
    let (build, revision) = match manifest.map(|manifest| manifest.build) {
        Some(Build::Release { version }) => (Some(version), locked()),
        Some(Build::Repository { url, commit }) => {
            // The name may be that of the build the author used.
            let named = named.filter(|named| names(named, &url));
            (named.or(Some(url)), Some(commit))
        }
        Some(Build::Folder) => (Some(LOCAL.into()), folder_commit),
        None => (named, locked()),
    };
    let build = match build {
        Some(build) => build,
        None => service.setup()?.build,
    };
    let profile = match service.visiting()? {
        Some(version) => Some(version),
        None if places.profile.join(".git").exists() => {
            let versions = service.repository()?.versions(0)?;
            versions.into_iter().find(|version| version.current)
        }
        None => None,
    };
    Ok(Sources {
        official_build: is_official_build(&build) && !is_other,
        build,
        build_time: locked_time(&lock)
            .filter(|_| revision.is_some() && revision == locked())
            .and_then(|time| jiff::Timestamp::from_second(time).ok())
            .map(|time| time.to_string()),
        build_revision: revision,
        profile,
    })
}

/// Uses what [`open`] or [`open_on`] has read: on a computer without a profile, everything from the owner's repository, and else
/// another Doma build. The owner has seen the review.
///
/// `computers` comes from earlier versions, where a setup could be for some of several computers.
pub async fn use_here(
    service: &Arc<Service>,
    caller: &Caller,
    snapshot: &str,
    computers: Vec<String>,
) -> Result<String> {
    drop(computers);
    use_review(service, caller, snapshot, false).await
}

/// Use this source accepts the reviewed profile change. Switching the system waits for Activate.
pub async fn prepare_source(
    service: &Arc<Service>,
    caller: &Caller,
    snapshot: &str,
) -> Result<String> {
    use_review(service, caller, snapshot, true).await
}

/// Rejoin the build even after its window was closed. A folder-to-folder change may
/// have no profile differences, so the regular list of pending settings isn't enough.
pub async fn source_preparation(
    service: &Arc<Service>,
    caller: &Caller,
) -> Result<SourcePreparation> {
    let trusted = caller.is_trusted(&service.places).await;
    service
        .apart(move |service| {
            let Some(loaded) = service.loaded().ok() else {
                return Ok(SourcePreparation::default());
            };
            let job = service.jobs.running("prepare-source");
            let keys = builds::present_keys(service, &loaded)?;
            let systems = builds::systems(&service.places);
            let snapshot = keys
                .find(&systems)
                .map(|(_, ready)| ready)
                .filter(|ready| {
                    job.is_none() && ready.source_change && ready.is_there(&service.places)
                })
                .map(|ready| ready.snapshot.clone());
            let build =
                (job.is_some() || snapshot.is_some()).then(|| match local_build(&service.places) {
                    Some(folder) if trusted => folder,
                    Some(_) => LOCAL.to_owned(),
                    None => loaded.setup.build.clone(),
                });
            Ok(SourcePreparation {
                job,
                snapshot,
                build,
            })
        })
        .await
}

async fn use_review(
    service: &Arc<Service>,
    caller: &Caller,
    snapshot: &str,
    prepare_only: bool,
) -> Result<String> {
    let id = snapshot.to_owned();
    let (joins, opened) = with_own(service, move |service, here| {
        let snapshot = reviewed(here.places, &id)?;
        let joins = here.profile.is_none();
        if joins && prepare_only {
            return Err(Failure::no_profile());
        }
        if joins != repository_of(&snapshot).is_some() {
            return Err(match joins {
                true => Failure::no_profile(),
                false => has_a_profile(),
            });
        }
        Ok((joins, service.others.opener.describe(here, &snapshot)?))
    })
    .await?;
    let (title, wants) = match joins {
        true => {
            let source = &opened.source;
            let wants = format!("get your setup back from {source}");
            ("Getting your setup back", wants)
        }
        false => {
            let wants = format!("change Doma on this computer to {}", opened.build);
            ("Changing the Doma build", wants)
        }
    };
    let differences = opened.differences;
    caller.confirm(&service.places, &wants, differences).await?;

    let order = if prepare_only {
        Order::new("prepare-source", "Preparing Doma")
    } else {
        Order::new("use", title)
    }
    .about(snapshot);
    let (service, snapshot) = (Arc::clone(service), snapshot.to_owned());
    Ok(Arc::clone(&service.jobs).start(order, |handle| async move {
        let work = handle.clone();
        let (mut result, from_folder) = service
            .apart(move |service| {
                let snapshot = reviewed(&service.places, &snapshot)?;
                work.check()?;
                let result = match service.now() {
                    Now::Nothing if prepare_only => return Err(Failure::no_profile()),
                    Now::Nothing => join(service, &snapshot, &work),
                    _ => take_over(service, &snapshot),
                };
                Ok((result?, snapshot.manifest()?.build == Build::Folder))
            })
            .await?;
        if prepare_only {
            let reviewed = result["snapshot"]
                .as_str()
                .ok_or_else(|| Failure::refused("Check the source again."))?;
            let (wanted, _) = builds::build_present(&service, &handle, Some(reviewed)).await?;
            return Ok(json!({"snapshot": wanted.snapshot.id}));
        }
        let switched = build_and_switch(&service, from_folder, &handle).await?;
        if let (Some(result), Value::Object(switched)) = (result.as_object_mut(), switched) {
            result.extend(switched);
        }
        Ok(result)
    }))
}

fn has_a_profile() -> Failure {
    Failure::refused(
        "This computer has a profile already. To get what is in your repository, enter its address in Control Panel, under \
         Git, and choose Get changes.",
    )
}

/// Builds the present profile and switches to it, as a part of another job.
async fn build_and_switch(
    service: &Arc<Service>,
    from_folder: bool,
    handle: &Handle,
) -> Result<Value> {
    let nothing = json!({"generation": null, "needs-restart": false});
    let apps = service.setup()?.software.apps;
    let pending = service.apart(|service| builds::not_active(&service.places, &*service.loaded()?));
    // Whoever chooses a folder wants what is in it now, also if the build that runs came from there.
    if pending.await?.is_empty() && !from_folder {
        // Only settings that the session reads itself, and apps.
        let set = its_apps(service, handle, &service.places.system, &apps).await?;
        let _turn = apps::turn(service).await;
        apps::take(service, set.as_ref()).await?;
        return Ok(nothing);
    }
    if service.helper(doma_bus::ACTIVATION).await?.is_none() {
        // Without NixOS underneath, as in a test, there is nothing to switch.
        return Ok(nothing);
    }
    let (wanted, prepared) = builds::build_present(service, handle, None).await?;
    switch_to(service, handle, from_folder, apps, wanted, prepared, None).await
}

pub(super) async fn switch_to(
    service: &Arc<Service>,
    handle: &Handle,
    from_folder: bool,
    apps: Vec<String>,
    wanted: builds::Wanted,
    prepared: doma_bus::types::Prepared,
    prepared_set: Option<Set>,
) -> Result<Value> {
    let system = Path::new(&prepared.system);
    let set = match prepared_set {
        Some(set) => Some(set),
        None => its_apps(service, handle, system, &apps).await?,
    };
    handle
        .keeps_going("Doma is switching to the new version, and that can't be stopped halfway.")?;
    handle.say("Switching to the new version", None);
    let running = builds::Running {
        setup: service.setup()?,
        lock: match wanted.snapshot.manifest()?.files.get("flake.lock") {
            Some(Frozen::File { sha256, .. }) => Some(sha256.clone()),
            _ => None,
        },
        hardware: Some(wanted.machine.hardware.clone()),
        from_folder,
        needs: None,
    };
    let next = builds::Next {
        prepared: &prepared,
        again: None,
        running,
        set: set.as_ref(),
        // What the owner has changed meanwhile isn't in there, and counts at once.
        with_apps: Some(apps),
    };
    let switched = builds::switch(service, next).await?;
    Ok(switched.result())
}

/// The apps of a setup that is in the profile by now. So it isn't true any more that nothing has changed.
async fn its_apps(
    service: &Arc<Service>,
    handle: &Handle,
    system: &Path,
    apps: &[String],
) -> Result<Option<Set>> {
    let done = apps::for_system(service, handle, system, apps, Exactly::AllButTheBroken).await;
    done.map_err(|failure| {
        let why = match &*failure.code {
            "not-reachable" => "The download broke off.",
            "disk-full" => "The disk is full.",
            // Nix says what is wrong with an app, and nothing about the rest.
            _ => return failure,
        };
        let text =
            format!("{why} The setup is in your profile already, but its apps are still missing.");
        Failure::new(failure.code, text)
    })
}

/// The first profile of this computer is the owner's own, from their repository. This computer takes the place of the one in it:
/// it has its name from now on, and its hardware and its key for the secrets are the ones that count.
fn join(service: &Arc<Service>, snapshot: &Snapshot, work: &dyn Work) -> Result<Value> {
    let Some(address) = repository_of(snapshot) else {
        return Err(Failure::no_profile());
    };
    work.say("Getting your profile", None);
    let places = &service.places;
    let key = places::git_key(places);
    let account = snapshot.setup.account.as_ref();
    let author = account.map(|a| a.full_name.clone().unwrap_or_else(|| a.name.clone()));
    let name = snapshot
        .computer
        .clone()
        .unwrap_or_else(|| crate::service::this_computer(places));
    let options = doma_history::Options {
        computer: Some(name.clone()),
        author: author.unwrap_or_else(|| "Doma".into()),
        home: Some(places.home.clone()),
        key: key.exists().then_some(key),
        ..doma_history::Options::default()
    };
    let writer = service.write()?;
    // The lock of the writer is in the folder that is being made, so it isn't held here. Nobody else can use a profile
    // that isn't there yet.
    let repository = doma_history::Repository::join_reviewed(
        &places.profile,
        &address,
        options,
        &Cancel::new(),
        snapshot.revision.as_deref(),
    )?;
    let open = repository.is_open_to_strangers(&address);
    drop(repository);
    if !places.profile.join("doma.toml").exists() {
        let active = doma_profile::host_folder(&places.profile, &name)?;
        doma_profile::installation(&active)?;
        let id = doma_profile::new_installation().map_err(Failure::io(&active))?;
        crate::places::write_whole(&active.join("installation"), format!("{id}\n").as_bytes())?;
        set_local(places, "computer", Some(&name))?;
        set_local(places, "installation", Some(&id))?;
    }
    // Everything is there by now, so the rest goes on without it.
    let pushes = remember_address(&places.active(), &address, open).unwrap_or_else(|failure| {
        tracing::warn!("This computer can't remember where to push: {failure}");
        false
    });
    set_local(places, "computer", Some(&name))?;
    take_the_place(places, &name)?;
    service.forget_visit();
    writer.reload();
    let loaded = writer.loaded()?;
    // The owner has looked at this repository and brings it here. So what it has now may also go into protected places.
    let mut held = Held::now(service);
    held.take_all(&writer, &loaded);
    let new_files = crate::included::place(&writer, &loaded, &mut held)?;
    service.tell(News::Status);
    Ok(json!({"new-files": new_files, "snapshot": snapshot.id, "pushes": pushes}))
}

/// The repository that everything came from is the one to push to, unless the profile names one. If strangers can read it, such
/// as the public one that version 0.2 had, nothing gets pushed there: from now on, the profile has everything in it. Returns
/// whether there is a place to push to.
fn remember_address(profile: &Path, address: &str, open: bool) -> Result<bool> {
    let mut profile = Profile::load(profile, None)?;
    if profile.setup(None)?.git.private.is_some() {
        return Ok(true);
    }
    if open {
        return Ok(false);
    }
    profile.apply(&Change::Set {
        key: "git.private".into(),
        value: address.into(),
        computers: doma_profile::Computers::All,
    })?;
    profile.save()?;
    Ok(true)
}

/// Puts what this computer has inside into the setup, in place of what the one before had.
fn take_the_place(places: &places::Places, name: &str) -> Result<()> {
    let Some(hardware) = crate::own::running_hardware(places) else {
        return Ok(());
    };
    let file = if doma_profile::host_of(&places.active()).is_some() {
        "hardware.toml".into()
    } else {
        format!("hosts/{name}/hardware.toml")
    };
    let path = places.active().join(&file);
    let known = std::fs::read_to_string(&path).ok();
    let known = known.and_then(|text| toml::from_str::<Hardware>(&text).ok());
    let hardware = Hardware {
        // How its displays stand is a wish of the owner, and no system records it.
        displays: match &known {
            Some(known) => known.displays.clone(),
            None => hardware.displays,
        },
        ..hardware
    };
    if known.as_ref() == Some(&hardware) {
        return Ok(());
    }
    crate::own::write_hardware(&path, &hardware)
}

/// Changes the Doma build in the profile of this computer.
fn take_over(service: &Arc<Service>, snapshot: &Snapshot) -> Result<Value> {
    let places = &service.places;
    let folder = match snapshot.manifest()?.build {
        Build::Folder => {
            let folder = snapshot.build_folder.clone();
            Some(folder.ok_or_else(|| {
                Failure::not_found(
                    "Doma lost track of its source folder. Choose it again in Doma Update.",
                )
            })?)
        }
        _ => None,
    };
    let writer = service.write()?;
    let loaded = writer.loaded()?;
    // Without NixOS underneath, this is what notes down which setup is running, and it won't be in the profile any more.
    builds::not_active(places, &loaded)?;
    let mut profile = loaded.profile.clone();
    let before = local_build(places);
    let used = super::use_here::use_here(places, &mut profile, snapshot)?;
    set_local(places, "build", folder.as_deref())?;

    // What was reviewed is what gets used (docs/SECURITY.md, rule 6).
    let own = Own::from(service, &Loaded::of(places, profile)?);
    let same = present(service, own.here(service)).and_then(|present| {
        super::use_here::same_desktop(snapshot, &present)?;
        Ok(present.id)
    });
    let now = match same {
        Ok(now) => now,
        Err(failure) => {
            used.take_back(&places.active(), &Held::now(service).closed)?;
            set_local(places, "build", before.as_deref())?;
            super::use_here::is_done(places);
            writer.reload();
            return Err(failure);
        }
    };
    super::use_here::is_done(places);
    writer.reload();
    drop(writer);
    super::updates::settle(places);
    Ok(json!({"new-files": [], "snapshot": now}))
}

/// How [`sources`] calls a Doma build that was made from a folder on this computer.
const LOCAL: &str = "A folder on this computer";

/// A Doma build in a folder on this computer, which no profile can name.
pub fn local_build(places: &crate::places::Places) -> Option<String> {
    let text = places.local_text();
    let local: toml::Table = toml::from_str(&text).ok()?;
    Some(local.get("build")?.as_str()?.to_owned())
}

/// Freezes the profile as it is on the disk, for this computer.
pub(super) fn present(service: &Service, here: Here) -> Result<Snapshot> {
    let source = Source::Folder {
        path: service.places.active(),
        entry: None,
    };
    let build = local_build(&service.places);
    let options = Options {
        computer: match here.computers.iter().any(|name| name == here.computer) {
            true => Computer::Named(here.computer),
            false => Computer::Common,
        },
        build: build.as_deref(),
        ssh_key: here.ssh_key,
        ..Options::default()
    };
    Ok(resolve_with(
        &source,
        &service.places.snapshots(),
        &options,
    )?)
}

// Secrets.

pub async fn access(service: &Arc<Service>) -> Result<Access> {
    with_own(service, |service, here| match service.now() {
        Now::Nothing => Ok(Access::NotSetUp),
        _ => secrets::access(here),
    })
    .await
}

pub async fn secrets_state(service: &Arc<Service>) -> Result<doma_bus::types::Secrets> {
    with_own(service, |service, here| match service.now() {
        Now::Nothing => Ok(doma_bus::types::Secrets::default()),
        _ => secrets::state(here),
    })
    .await
}

pub async fn secrets_replaced(service: &Arc<Service>, computer: &str) -> Result<()> {
    let computer = computer.to_owned();
    changing(service, move |here| {
        secrets::replaced(here.places, &computer)
    })
    .await
}

pub async fn asking(service: &Arc<Service>) -> Result<Vec<Asking>> {
    with_own(service, |service, here| match service.now() {
        Now::Nothing => Ok(Vec::new()),
        _ => secrets::asking(here),
    })
    .await
}

pub async fn allow(service: &Arc<Service>, computer: &str, code: &str) -> Result<()> {
    let (computer, code) = (computer.to_owned(), code.to_owned());
    changing(service, move |here| {
        secrets::allow(here, &computer, &code).map(drop)
    })
    .await
}

pub async fn decline(service: &Arc<Service>, computer: &str, code: &str) -> Result<()> {
    let (computer, code) = (computer.to_owned(), code.to_owned());
    changing(service, move |here| {
        secrets::decline(here, &computer, &code).map(drop)
    })
    .await
}

pub async fn set_recovery_key(service: &Arc<Service>, words: OwnedFd) -> Result<()> {
    let words = service.apart(move |_| secrets::read_words(words)).await?;
    changing(service, move |here| {
        secrets::set_recovery_key(here, &words).map(drop)
    })
    .await
}

pub async fn recover(service: &Arc<Service>, words: OwnedFd) -> Result<()> {
    let words = service.apart(move |_| secrets::read_words(words)).await?;
    let known = Arc::clone(service);
    changing(service, move |here| {
        // Asked for before anything is encrypted again. Every look into the repository puts back what the other computer
        // wrote for as long as the older file is still in the home folder, and this one can't read that.
        let arriving = match here.places.profile.join(".git").exists() {
            true => known.repository()?.arriving()?,
            false => Vec::new(),
        };
        // The words are of the owner, and still only what they have agreed to gets into a protected place: a program can put a file into the
        // repository that these words open.
        let mut held = Held::now(&known);
        let agreed = secrets::Agreed::with(here, &held, &words)?;
        secrets::recover(here, &words)?;
        let is_chosen = |path: &str| {
            let is_it = |file: &doma_history::FileChange| {
                file.path == path && file.encrypted && file.place == doma_history::Place::Put
            };
            arriving.iter().any(is_it)
        };
        let there = agreed.put(here.places, &is_chosen)?;
        crate::arrivals::open_waiting(here.places, &arriving, &held, &there)?;
        let arrived = there.into_iter().map(|path| Include::Arrived { path });
        held.say(&known, arrived.collect());
        let differ = secrets::open_files(here, &held)?;
        // By now, nothing encrypts them anew any more.
        held.say(&known, agreed.later(here)?);
        if !differ.is_empty() {
            tracing::info!(
                "Other files stay in place of encrypted ones: {}",
                differ.join(", ")
            );
        }
        Ok(())
    })
    .await
}

pub async fn set_secret(service: &Arc<Service>, name: &str, value: OwnedFd) -> Result<()> {
    let name = name.to_owned();
    // Whoever sends it may take their time. Nobody else has to wait for that.
    let value = service.apart(move |_| secrets::read(value)).await?;
    changing(service, move |here| {
        secrets::set_secret(here, &name, &value).map(drop)
    })
    .await
}

// The Git host.

pub async fn check_repository(service: &Arc<Service>, address: &str) -> Result<Repository> {
    let address = address.to_owned();
    with_own(service, move |_, here| git_host::check(here, &address)).await
}

pub async fn git_key(service: &Arc<Service>) -> Result<String> {
    with_own(service, |_, here| Ok(git_host::key(here)?.public)).await
}

pub async fn git_state(service: &Arc<Service>) -> Result<GitState> {
    service
        .apart(|service| Ok(git_host::state(&service.places)))
        .await
}

pub async fn choose_git_key(service: &Arc<Service>, path: &str) -> Result<()> {
    let path = path.to_owned();
    service
        .apart(move |service| git_host::choose_key(&service.places, &path))
        .await
}

// Earlier versions of a file.

pub async fn file_versions(service: &Arc<Service>, path: &str) -> Result<Vec<FileVersion>> {
    let path = path.to_owned();
    service
        .apart(move |service| versions_of_files::list(&*service.repository()?, &path))
        .await
}

pub async fn bring_back(
    service: &Arc<Service>,
    caller: &Caller,
    path: &str,
    version: &str,
) -> Result<String> {
    let is_owner = caller.is_trusted(&service.places).await;
    let (path, version) = (path.to_owned(), version.to_owned());
    with_own(service, move |service, here| {
        let held = Held::now(service);
        only_the_owner(here, &held, &path, is_owner)?;
        versions_of_files::bring_back(here, &*service.repository()?, &path, &version, &held)
    })
    .await
}

pub async fn file_version(
    service: &Arc<Service>,
    caller: &Caller,
    path: &str,
    version: &str,
) -> Result<Vec<u8>> {
    let is_owner = caller.is_trusted(&service.places).await;
    let (path, version) = (path.to_owned(), version.to_owned());
    with_own(service, move |service, here| {
        only_the_owner(here, &Held::now(service), &path, is_owner)?;
        versions_of_files::read(here, &*service.repository()?, &path, &version)
    })
    .await
}

/// Earlier versions of a protected file are only for a window of Doma.
fn only_the_owner(here: Here, held: &Held, path: &str, is_owner: bool) -> Result<()> {
    let path = doma_profile::check_folder(path)?;
    match held.at(here.places, &path) {
        Some(_) if !is_owner => Err(Failure::denied(format!(
            "{path} is protected. Its earlier versions are in Explorer."
        ))),
        _ => Ok(()),
    }
}

// What a change of the profile means for everything else that is stored.

/// Called with the writer in hand, after the profile was saved: secrets follow the names of computers and networks.
pub fn profile_changed(
    writer: &crate::service::Writer<'_>,
    before: &Loaded,
    after: &Loaded,
    changes: &[Change],
) {
    let own = Own::from(writer.service, after);
    let here = own.here(writer.service);
    // The change itself is done. What is left over here does no harm, and the next change takes it along.
    if let Err(failure) = secrets::follow(here, &before.setup, changes) {
        tracing::warn!("The secrets didn't follow a change of the profile: {failure}");
    }
}

/// Whoever can look into secrets, for comparing the encrypted files of two computers in **Get changes**.
pub fn key_holder(service: &Service) -> Box<dyn KeyHolder + Send + Sync> {
    match Own::of(service) {
        Ok(own) => secrets::key_holder(own.here(service)),
        Err(_) => Box::new(NoKey),
    }
}

/// Encrypts included files whose content differs from the copy in the repository, before a commit or a comparison.
/// Returns those that can't be, and why.
pub fn encrypt_files(
    writer: &crate::service::Writer<'_>,
    loaded: &Loaded,
    seen: &mut crate::included::Seen,
    held: &Held,
    left_out: &mut crate::included::LeftOut,
) -> Result<Vec<(String, Failure)>> {
    let own = Own::from(writer.service, loaded);
    secrets::encrypt_files(own.here(writer.service), seen, held, left_out)
}

/// What the last look for updates found.
pub async fn updates(service: &Arc<Service>) -> Result<doma_bus::types::Updates> {
    super::updates::known(service).await
}

pub async fn look_for_updates(service: &Arc<Service>) -> Result<String> {
    super::updates::look(service).await
}

pub async fn update(service: &Arc<Service>) -> Result<String> {
    super::updates::take(service).await
}

pub async fn install_updates(
    service: &Arc<Service>,
    caller: &Caller,
    known: Vec<String>,
) -> Result<String> {
    super::updates::install(service, caller, known).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_properties_can_offer_the_local_folder_again() {
        let state = tempfile::tempdir().unwrap();
        let mut places = places::Places::here().unwrap();
        places.state = state.path().to_owned();
        assert_eq!(folder_name(&places), LOCAL);
        set_local(&places, "build", Some("/home/amber/Projects/doma")).unwrap();
        assert_eq!(folder_name(&places), "/home/amber/Projects/doma");
    }

    #[test]
    fn nothing_is_pushed_to_where_strangers_can_read_it() {
        let folder = tempfile::tempdir().unwrap();
        let old = "schema = 1\nname = \"A\"\nbuild = \"1.0\"\n\n[git]\npublic = \"https://example.org/a\"\n";
        std::fs::write(folder.path().join("doma.toml"), old).unwrap();
        let private = || {
            let profile = Profile::load(folder.path(), None).unwrap();
            profile.setup(None).unwrap().git.private
        };
        let remember =
            |address: &str, open| remember_address(folder.path(), address, open).unwrap();
        assert!(!remember("https://example.org/a", true));
        assert_eq!(private(), None);
        assert!(remember("https://example.org/b", false));
        assert_eq!(private().as_deref(), Some("https://example.org/b"));
        // What the profile says counts, wherever it was read from.
        assert!(remember("https://example.org/a", true));
        assert_eq!(private().as_deref(), Some("https://example.org/b"));
    }
}
