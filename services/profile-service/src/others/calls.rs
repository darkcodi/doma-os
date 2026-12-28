//! What the bus calls. Each of these gathers what the module behind it needs to know about this computer, and runs it
//! apart from the bus, as a job if it can take long.

use super::drives::Look;
use super::file_versions as versions_of_files;
use super::open::reviewed;
use super::open::{Opener, is_other_code, is_the_owners_own, names};
use super::previews::{self, Previews};
use super::share::Reviewed;
use super::{Here, Work, git_host, nix, secrets};
use crate::apps::{self, Exactly};
use crate::builds;
use crate::caller::Caller;
use crate::jobs::{Handle, Order};
use crate::places::{self, set_local};
use crate::service::{Loaded, News, Now, Service};
use crate::sets::Set;
use crate::{Failure, Result};
use doma_bus::types::{
    Access, Asking, BuildsAt, Drive, FileVersion, GitState, Opened, Repository, ShareRequest,
    ShareReview, SharedFile, Sources,
};
use doma_history::{Cancel, KeyHolder, NoKey};
use doma_profile::{Change, Hardware, Profile, Setup, is_official_build};
use doma_snapshot::{
    Build, Computer, Frozen, Options, Snapshot, Source, locked_commit, locked_time, resolve_with,
};
use doma_updates::updates::{self, Internet, World};
use serde_json::{Value, json};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// More than anybody looks at side by side.
const MOST_REVIEWS: usize = 8;

/// What these calls remember in between.
#[derive(Default)]
pub struct Others {
    pub(super) opener: Opener,
    pub(super) previews: Previews,
    /// The newest last. Gone with the service: whoever shared nothing by then looks once more.
    reviews: Mutex<Vec<(String, Arc<Reviewed>)>>,
}

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

// Somebody else's desktop.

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
        let source = match own {
            true => here.places.profile.display().to_string(),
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
                    "Nothing says any more which folder your Doma was built from. Choose it again in System Properties.",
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
/// it only ever asks about a profile that the owner has opened.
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

pub async fn save_as(service: &Arc<Service>, snapshot: &str, folder: &str) -> Result<()> {
    let (snapshot, folder) = (snapshot.to_owned(), folder.to_owned());
    with_own(service, move |service, here| {
        let snapshot = reviewed(here.places, &snapshot)?;
        let build = service.others.opener.build_folder(&snapshot.reference());
        super::save_as::save_as(here, &snapshot, build.as_deref(), &folder).map(drop)
    })
    .await
}

/// Which build and which version of the profile are running.
pub async fn sources(service: &Arc<Service>) -> Result<Sources> {
    service.apart(running).await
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
    let (build, revision) = match manifest.map(|manifest| manifest.build) {
        Some(Build::Release { version }) => (Some(version), locked()),
        Some(Build::Repository { url, commit }) => {
            // The name may be that of the build the author used.
            let named = named.filter(|named| names(named, &url));
            (named.or(Some(url)), Some(commit))
        }
        Some(Build::Folder) => (Some(LOCAL.into()), None),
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

/// **Use on This Machine**, for the named computers. The owner has seen the review.
pub async fn use_here(
    service: &Arc<Service>,
    caller: &Caller,
    snapshot: &str,
    computers: Vec<String>,
) -> Result<String> {
    let id = snapshot.to_owned();
    let (title, differences) = with_own(service, move |service, here| {
        let snapshot = reviewed(here.places, &id)?;
        let opened = service.others.opener.describe(here, &snapshot)?;
        Ok((opened.name, opened.differences))
    })
    .await?;
    let wants = format!("use \"{title}\" on this computer, in place of your own setup");
    caller.confirm(&service.places, &wants, differences).await?;

    let order = Order::new("use", format!("Taking over {title}"))
        .about(format!("{snapshot} {}", computers.join(" ")));
    let (service, snapshot) = (Arc::clone(service), snapshot.to_owned());
    Ok(Arc::clone(&service.jobs).start(order, |handle| async move {
        let work = handle.clone();
        let (mut result, from_folder) = service
            .apart(move |service| {
                let snapshot = reviewed(&service.places, &snapshot)?;
                let result = match service.now() {
                    Now::Nothing if is_the_owners_own(&snapshot) => join(service, &snapshot, &work),
                    _ => take_over(service, &snapshot, &computers, &work),
                };
                Ok((result?, snapshot.manifest()?.build == Build::Folder))
            })
            .await?;
        // Null if it is for other computers. They get it from the repository.
        if !result["snapshot"].is_null() {
            let switched = build_and_switch(&service, from_folder, &handle).await?;
            if let (Some(result), Value::Object(switched)) = (result.as_object_mut(), switched) {
                result.extend(switched);
            }
        }
        Ok(result)
    }))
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
    let (wanted, prepared) = builds::build_present(service, handle).await?;
    let system = Path::new(&prepared.system);
    let set = its_apps(service, handle, system, &apps).await?;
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

/// The first profile of this computer is the one that the owner's other computers have already.
fn join(service: &Arc<Service>, snapshot: &Snapshot, work: &dyn Work) -> Result<Value> {
    let Some(address) = snapshot.setup.git.private.clone() else {
        return Err(Failure::no_profile());
    };
    work.say("Getting your profile", None);
    let places = &service.places;
    let key = places::git_key(places);
    let account = snapshot.setup.account.as_ref();
    let author = account.map(|a| a.full_name.clone().unwrap_or_else(|| a.name.clone()));
    let options = doma_history::Options {
        computer: Some(crate::service::this_computer(places)),
        author: author.unwrap_or_else(|| "Doma".into()),
        home: Some(places.home.clone()),
        key: key.exists().then_some(key),
        ..doma_history::Options::default()
    };
    let writer = service.write()?;
    // The lock of the writer is in the folder that is being made, so it isn't held here. Nobody else can use a profile
    // that isn't there yet.
    doma_history::Repository::join(&places.profile, &address, options, &Cancel::new())?;
    add_this_computer(places)?;
    service.forget_visit();
    writer.reload();
    let loaded = writer.loaded()?;
    let new_files = crate::included::place(&writer, &loaded)?;
    let own = Own::from(service, &loaded);
    // Another of the owner's computers has to let this one read the secrets.
    if let Err(failure) = secrets::ask_if_new(own.here(service)) {
        tracing::warn!("This computer can't ask for the secrets: {failure}");
    }
    service.tell(News::Status);
    Ok(json!({"new-files": new_files, "snapshot": snapshot.id}))
}

/// Puts what this computer has inside into the profile it has just joined. With that, it is one of the owner's computers:
/// the others can have something that this one doesn't, and it can have settings of its own.
fn add_this_computer(places: &places::Places) -> Result<()> {
    let Some(hardware) = crate::own::running_hardware(places) else {
        return Ok(());
    };
    let name = crate::service::this_computer(places);
    let file = format!("hosts/{name}/hardware.toml");
    let path = places.profile.join(&file);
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

fn take_over(
    service: &Arc<Service>,
    snapshot: &Snapshot,
    computers: &[String],
    work: &dyn Work,
) -> Result<Value> {
    let places = &service.places;
    let folder = match snapshot.manifest()?.build {
        Build::Folder => {
            let folder = service.others.opener.build_folder(&snapshot.reference());
            Some(folder.ok_or_else(|| super::copies::lost_build(snapshot))?)
        }
        _ => None,
    };
    if matches!(service.now(), Now::Nothing) {
        // What a new profile keeps is there from the start, and the author's setup comes on top.
        let computer = crate::service::this_computer(places);
        crate::own::create(service, &snapshot.setup.name, &computer)?;
    }
    let writer = service.write()?;
    let loaded = writer.loaded()?;
    // Without NixOS underneath, this is what notes down which setup is running, and it won't be in the profile any more.
    builds::not_active(places, &loaded)?;
    let own = Own::from(service, &loaded);
    let mut profile = loaded.profile.clone();
    let before = local_build(places);
    let used =
        super::use_here::use_here(own.here(service), &mut profile, snapshot, computers, work)?;
    set_local(places, "build", folder.as_deref())?;

    // What was reviewed is what gets used (docs/SECURITY.md, rule 6).
    let for_this_one = computers.is_empty() || computers.contains(&own.computer);
    let mut now = None;
    if for_this_one {
        let now_own = Own::from(service, &Loaded::of(places, profile.clone())?);
        let same = present(service, now_own.here(service)).and_then(|present| {
            super::use_here::same_desktop(snapshot, &present)?;
            Ok(present.id)
        });
        match same {
            Ok(id) => now = Some(id),
            Err(failure) => {
                used.take_back(&places.profile)?;
                set_local(places, "build", before.as_deref())?;
                super::use_here::is_done(places);
                writer.reload();
                return Err(failure);
            }
        }
    }
    if for_this_one {
        crate::included::are_here(places, used.new_files.iter().cloned())?;
    }
    super::use_here::is_done(places);
    writer.reload();
    drop(writer);
    super::updates::settle(places);
    let mut result = serde_json::to_value(&used)?;
    result["snapshot"] = now.into();
    Ok(result)
}

/// How [`sources`] calls a Doma build that was made from a folder on this computer.
const LOCAL: &str = "A folder on this computer";

/// A Doma build in a folder on this computer, which no profile can name.
pub fn local_build(places: &crate::places::Places) -> Option<String> {
    let text = std::fs::read_to_string(places.local()).unwrap_or_default();
    let local: toml::Table = toml::from_str(&text).ok()?;
    Some(local.get("build")?.as_str()?.to_owned())
}

/// Freezes the profile as it is on the disk, for this computer.
pub(super) fn present(service: &Service, here: Here) -> Result<Snapshot> {
    let source = Source::Folder {
        path: service.places.profile.clone(),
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

// Sharing.

pub async fn review_share(
    service: &Arc<Service>,
    request: ShareRequest,
    passphrase: Option<OwnedFd>,
) -> Result<ShareReview> {
    with_own(service, move |service, here| {
        if matches!(service.now(), Now::Nothing) {
            return Err(Failure::no_profile());
        }
        let passphrase = passphrase.map(secrets::read).transpose()?;
        let (shown, reviewed) = super::share::review(here, &request, passphrase)?;
        let mut reviews = hold(&service.others.reviews);
        reviews.retain(|(id, _)| *id != shown.id);
        if reviews.len() == MOST_REVIEWS {
            reviews.remove(0);
        }
        reviews.push((shown.id.clone(), Arc::new(reviewed)));
        Ok(shown)
    })
    .await
}

/// Sends exactly what the review with this ID listed.
pub async fn share(service: &Arc<Service>, caller: &Caller, review: &str) -> Result<String> {
    let reviewed = {
        let reviews = hold(&service.others.reviews);
        let found = reviews.iter().find(|(id, _)| id == review);
        found
            .map(|(_, reviewed)| Arc::clone(reviewed))
            .ok_or_else(|| {
                Failure::not_found(
                    "Doma doesn't know this review any more. Look at what goes along once more.",
                )
            })?
    };
    let files = reviewed.review().files.len() + reviewed.review().other_files.len();
    let wants = format!("share your setup and {files} files");
    caller.confirm(&service.places, &wants, Vec::new()).await?;

    let order = Order::new("share", "Sharing your setup").about(review);
    let (service, review) = (Arc::clone(service), review.to_owned());
    Ok(Arc::clone(&service.jobs).start(order, |handle| async move {
        if reviewed.form() == doma_snapshot::share::Form::Image {
            let result = super::image::make(&service, &reviewed, &handle).await?;
            hold(&service.others.reviews).retain(|(id, _)| *id != review);
            return Ok(result);
        }
        let work = handle.clone();
        let result = with_own(&service, move |service, here| {
            let result = reviewed.hand_over(here, &work)?;
            if reviewed.form() == doma_snapshot::share::Form::Git {
                git_host::note_shared(&service.places, now())?;
            }
            Ok(result)
        });
        let result = result.await?;
        // It may hold a passphrase, and nobody needs that any longer.
        hold(&service.others.reviews).retain(|(id, _)| *id != review);
        Ok(result)
    }))
}

pub async fn drives(service: &Arc<Service>) -> Result<Vec<Drive>> {
    service.apart(|_| Ok(Look::default().drives())).await
}

fn now() -> String {
    let now = jiff::ZonedDateTime::now();
    // Without the name of the time zone, which RFC 3339 doesn't have.
    now.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

// Secrets.

pub async fn access(service: &Arc<Service>) -> Result<Access> {
    let access = with_own(service, |service, here| {
        if matches!(service.now(), Now::Nothing) {
            return Ok(Access::NotSetUp);
        }
        secrets::access(here)
    });
    match access.await? {
        // A new computer shows its code as soon as somebody looks.
        Access::NotAllowed => {
            changing(service, |here| {
                secrets::ask_if_new(here)?;
                secrets::access(here)
            })
            .await
        }
        known => Ok(known),
    }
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
    let words = service.apart(move |_| secrets::read(words)).await?;
    changing(service, move |here| {
        secrets::set_recovery_key(here, &words).map(drop)
    })
    .await
}

pub async fn recover(service: &Arc<Service>, words: OwnedFd) -> Result<()> {
    let words = service.apart(move |_| secrets::read(words)).await?;
    let known = Arc::clone(service);
    changing(service, move |here| {
        // Asked for before anything is encrypted again. Every look into the repository puts back what the other computer
        // wrote for as long as the older file is still in the home folder, and this one can't read that.
        let arriving = match here.places.profile.join(".git").exists() {
            true => known.repository()?.arriving()?,
            false => Vec::new(),
        };
        secrets::recover(here, &words)?;
        crate::arrivals::open_waiting(here.places, &arriving)?;
        let differ = secrets::open_files(here)?;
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

pub async fn bring_back(service: &Arc<Service>, path: &str, version: &str) -> Result<String> {
    let (path, version) = (path.to_owned(), version.to_owned());
    with_own(service, move |service, here| {
        versions_of_files::bring_back(here, &*service.repository()?, &path, &version)
    })
    .await
}

pub async fn file_version(service: &Arc<Service>, path: &str, version: &str) -> Result<Vec<u8>> {
    let (path, version) = (path.to_owned(), version.to_owned());
    with_own(service, move |service, here| {
        versions_of_files::read(here, &*service.repository()?, &path, &version)
    })
    .await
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
) -> Result<Vec<(String, Failure)>> {
    let own = Own::from(writer.service, loaded);
    secrets::encrypt_files(own.here(writer.service), seen)
}

/// Runs an app in a temporary session.
pub async fn try_app(service: &Arc<Service>, app: &str) -> Result<String> {
    super::try_app::start(service, app).await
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

pub async fn try_desktop(service: &Arc<Service>, snapshot: &str) -> Result<String> {
    previews::start(service, snapshot).await
}

pub async fn preview_files(service: &Arc<Service>, job: &str) -> Result<Vec<SharedFile>> {
    previews::files(service, job).await
}

pub async fn take_files(
    service: &Arc<Service>,
    job: &str,
    paths: Vec<String>,
) -> Result<Vec<String>> {
    previews::take(service, job, paths).await
}

pub async fn preview_setup(service: &Arc<Service>, job: &str) -> Result<String> {
    previews::setup(service, job).await
}

pub async fn end_preview(service: &Arc<Service>, job: &str) -> Result<()> {
    previews::end(service, job).await
}
