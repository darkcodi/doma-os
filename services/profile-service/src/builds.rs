//! From the profile to the running system: what isn't active yet, building it, and switching to it.
//!
//! Nothing is built here. The activation helper works out for itself which system a snapshot and the hardware settings
//! lead to, and makes it ready (docs/ARCHITECTURE.md, "What happens when you change something"). This module freezes the
//! profile, asks for that, and remembers what is ready.

use crate::caller::Caller;
use crate::changes::timestamp;
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::others::{self, secrets};
use crate::own::running_hardware;
use crate::places::{Places, boot, git_key, write_whole};
use crate::service::{Loaded, News, Now, Service, this_computer};
use doma_activation_helper::flake::{Machine, Passwords};
use doma_activation_helper::helper::prepared_id_with;
use doma_activation_helper::initrd::{self, Part};
use doma_activation_helper::machine::{self as systems_here, Differs};
use doma_bus::ActivationProxy;
use doma_bus::types::{Generation, Pending, PendingState, Prepared};
use doma_profile::{
    Activation, Change, Computers, Difference, Format, Hardware, Kind, Schema, Setup, differences,
};
use doma_snapshot::{Computer, Options, Snapshot, Source, resolve_with};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Seek, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How many systems are remembered.
const REMEMBERED: usize = 200;

/// Builds since the service started.
#[derive(Default)]
pub struct Builds {
    latest: Mutex<Latest>,
    /// Held while the helper is told that nothing waits for a restart any more.
    staying: tokio::sync::Mutex<()>,
    next_start: Mutex<NextStart>,
}

/// What only shows at the next start of the computer. Working it out takes a moment, so it is kept.
#[derive(Default)]
struct NextStart {
    /// The initrd that the computer was started with, and the one of the running system.
    between: Option<(PathBuf, PathBuf)>,
    parts: BTreeSet<Part>,
}

#[derive(Default)]
struct Latest {
    going_on: Option<GoingOn>,
    /// Why the last build of the present profile went wrong.
    failed: Option<Failed>,
}

/// The build of the present profile.
#[derive(Debug, Clone)]
struct GoingOn {
    key: String,
    job: String,
    /// The job does nothing else. Others go on afterwards, such as **Use on This Machine**.
    alone: bool,
}

#[derive(Debug, Clone)]
struct Failed {
    key: String,
    error: String,
    log: Option<String>,
}

impl Builds {
    fn now(&self) -> MutexGuard<'_, Latest> {
        self.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next_start(&self) -> MutexGuard<'_, NextStart> {
        self.next_start
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn begins(&self, key: &str, job: &str, alone: bool) {
        let mut now = self.now();
        now.going_on = Some(GoingOn {
            key: key.to_owned(),
            job: job.to_owned(),
            alone,
        });
        now.failed = None;
    }

    /// The profile has changed because of the build itself.
    fn is_about(&self, key: &str, job: &str) {
        if let Some(going) = self
            .now()
            .going_on
            .as_mut()
            .filter(|going| going.job == job)
        {
            key.clone_into(&mut going.key);
        }
    }

    /// Notes what Your changes shows from now on.
    fn ended(&self, key: &str, job: &str, failure: Option<&Failure>) {
        let mut now = self.now();
        // A newer build has taken over. What became of this one matters to nobody.
        if !now.going_on.as_ref().is_some_and(|going| going.job == job) {
            return;
        }
        now.going_on = None;
        now.failed = failure
            .filter(|failure| !failure.is_cancelled())
            .map(|failure| {
                let (error, log) = split(&failure.text);
                Failed {
                    key: key.to_owned(),
                    error,
                    log,
                }
            });
    }
}

/// A system that was made ready, in `systems.json` under its key. The helper trusts none of this: it only saves asking
/// Nix for what is known.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Ready {
    /// The snapshot it was built from.
    pub snapshot: String,
    /// What the helper calls it.
    pub prepared: String,
    /// Its place in the Nix store.
    pub system: PathBuf,
    pub needs_restart: bool,
    /// Why, as in [`Prepared::reasons`].
    #[serde(default)]
    pub reasons: Vec<String>,
    /// The start of the computer in which it was made the next one to start.
    #[serde(default)]
    pub waits_since: Option<String>,
    /// RFC 3339.
    pub made: String,
}

impl Ready {
    fn of(prepared: &Prepared) -> Ready {
        Ready {
            snapshot: prepared.snapshot.clone(),
            prepared: prepared.id.clone(),
            system: prepared.system.clone().into(),
            needs_restart: prepared.needs_restart,
            reasons: prepared.reasons.clone(),
            waits_since: None,
            made: timestamp(),
        }
    }
}

type Systems = BTreeMap<String, Ready>;

fn systems_path(places: &Places) -> PathBuf {
    places.state.join("systems.json")
}

pub fn systems(places: &Places) -> Systems {
    let text = std::fs::read(systems_path(places)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn remember(places: &Places, how: impl FnOnce(&mut Systems)) -> Result<()> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut systems = systems(places);
    how(&mut systems);
    while systems.len() > REMEMBERED {
        let oldest = systems.iter().min_by(|a, b| a.1.made.cmp(&b.1.made));
        let Some(oldest) = oldest.map(|(key, _)| key.clone()) else {
            break;
        };
        systems.remove(&oldest);
    }
    write_whole(&systems_path(places), &serde_json::to_vec(&systems)?)
}

// What is wanted, and what is running.

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The computer that a system is for.
pub fn machine(places: &Places, loaded: &Loaded) -> Machine {
    let hardware = loaded
        .known()
        .and_then(|name| loaded.profile.hardware(name).ok())
        .or_else(|| running_hardware(places))
        .unwrap_or_default();
    let platform = match hardware.platform.is_empty() {
        true => format!("{}-linux", std::env::consts::ARCH),
        false => hardware.platform.clone(),
    };
    Machine {
        computer: loaded.computer.clone(),
        hardware: Hardware {
            platform,
            displays: Vec::new(),
            projection: BTreeMap::new(),
            ..hardware
        },
    }
}

/// A hash of everything in a profile that a build depends on. `folder` holds the profile or another version of it. Settings that the session reads itself aren't in
/// it, so a new wallpaper leads to the same key.
pub fn key(places: &Places, folder: &Path, setup: &Setup, machine: &Machine) -> Result<String> {
    let all = serde_json::to_value(setup)?;
    let mut parts = BTreeMap::new();
    let mut files = BTreeMap::new();
    let read = Read {
        folder,
        profile: &places.profile,
        computer: &machine.computer,
    };
    for entry in &Schema::current().profile {
        if entry.activation < Activation::Rebuild {
            continue;
        }
        let value = entry
            .key
            .split('.')
            .try_fold(&all, |value, name| value.get(name));
        if let Some(value) = value {
            files_in(&entry.value, value, &read, &mut files);
            parts.insert(entry.key.clone(), value.clone());
        }
    }
    let machine: Value = serde_json::from_slice(&machine.to_json()?)?;
    let whole = json!({
        "setup": parts,
        "files": files,
        "lock": std::fs::read(folder.join("flake.lock")).ok().map(|lock| hash(&lock)),
        "local-build": others::local_build(places),
        "machine": machine,
    });
    Ok(hash(&serde_json::to_vec(&whole)?))
}

/// The files that a setting names, such as certificates and passwords, by the hash of their content.
fn files_in(kind: &Kind, value: &Value, read: &Read, found: &mut BTreeMap<String, String>) {
    match (kind, value) {
        (Kind::Text { format }, Value::String(name)) => {
            let bytes = match format {
                _ if format.names_file(name) => std::fs::read(read.folder.join(name)).ok(),
                // Passwords never travel in time, so they are those of today.
                Format::Secret => {
                    let own = format!("hosts/{}/secrets/{name}.age", read.computer);
                    let places = [own, format!("secrets/{name}.age")];
                    let mut there = places.iter().map(|path| read.profile.join(path));
                    there.find_map(|path| std::fs::read(path).ok())
                }
                _ => return,
            };
            if let Some(bytes) = bytes {
                found.insert(name.clone(), hash(&bytes));
            }
        }
        (Kind::List { of, .. }, Value::Array(items)) => {
            items
                .iter()
                .for_each(|item| files_in(of, item, read, found));
        }
        (Kind::Table { fields, .. }, Value::Object(table)) => {
            for field in fields {
                if let Some(value) = table.get(&field.key) {
                    files_in(&field.value, value, read, found);
                }
            }
        }
        _ => {}
    }
}

/// Where [`files_in`] looks.
struct Read<'a> {
    folder: &'a Path,
    profile: &'a Path,
    computer: &'a str,
}

/// What the running system was made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Running {
    pub setup: Setup,
    /// The hash of its `flake.lock`.
    pub lock: Option<String>,
    pub hardware: Option<Hardware>,
    /// Whether its Doma build came from a folder on this computer. No profile can say so.
    #[serde(default)]
    pub from_folder: bool,
}

impl Running {
    fn path(places: &Places) -> PathBuf {
        places.state.join("running.json")
    }

    /// What the system itself says. Without NixOS underneath, as on a virtual screen, what was activated last. If
    /// nothing ever was, the profile counts as active that is there now.
    pub fn read(places: &Places, loaded: &Loaded) -> Result<Running> {
        let recorded = |name: &str| std::fs::read(places.recorded(name)).ok();
        if let Some(setup) = recorded("setup.json")
            && let Ok(setup) = serde_json::from_slice(&setup)
        {
            let manifest: Value = recorded("snapshot.json")
                .and_then(|text| serde_json::from_slice(&text).ok())
                .unwrap_or_default();
            let of_snapshot = manifest["files"]["flake.lock"]["sha256"].as_str();
            // The first profile starts with the lock file that the system itself brings. It pins the same versions as the
            // one in the snapshot, in other words.
            let brought = recorded("flake.lock").map(|lock| hash(&lock));
            let wanted = std::fs::read(places.profile.join("flake.lock"));
            let same = brought.is_some() && brought == wanted.ok().map(|lock| hash(&lock));
            let lock = match of_snapshot {
                Some(lock) if !same => Some(lock.to_owned()),
                _ => brought,
            };
            let mut hardware = running_hardware(places);
            if let Some(hardware) = &mut hardware {
                hardware.displays.clear();
                hardware.projection.clear();
            }
            return Ok(Running {
                setup,
                lock,
                hardware,
                from_folder: manifest["build"]["from"] == "folder",
            });
        }
        if let Ok(text) = std::fs::read(Running::path(places))
            && let Ok(running) = serde_json::from_slice(&text)
        {
            return Ok(running);
        }
        let running = Running::of(places, &places.profile, loaded);
        // On a full disk, Your changes still has to say what it can.
        if let Err(failure) = running.write(places) {
            tracing::warn!("{failure}");
        }
        Ok(running)
    }

    /// Whether nothing has to be built to get from this system to another one.
    pub fn leads_to(&self, wanted: &Running) -> bool {
        let settings = differences(&self.setup, &wanted.setup);
        settings
            .iter()
            .all(|difference| difference.activation < Activation::Rebuild)
            && (wanted.lock.is_none() || self.lock == wanted.lock)
            && (self.hardware.is_none() || self.hardware == wanted.hardware)
            && self.from_folder == wanted.from_folder
    }

    /// The system that the profile in this folder leads to.
    pub fn of(places: &Places, folder: &Path, loaded: &Loaded) -> Running {
        let lock = std::fs::read(folder.join("flake.lock")).ok();
        Running {
            setup: loaded.setup.clone(),
            lock: lock.map(|lock| hash(&lock)),
            hardware: Some(machine(places, loaded).hardware),
            // A version from History has the build that it names.
            from_folder: folder == places.profile && others::local_build(places).is_some(),
        }
    }

    pub fn write(&self, places: &Places) -> Result<()> {
        write_whole(&Running::path(places), &serde_json::to_vec(self)?)
    }
}

/// Everything in which the profile and the running system differ and that needs a build, in plain words.
pub fn not_active(places: &Places, loaded: &Loaded) -> Result<Vec<Difference>> {
    let running = Running::read(places, loaded)?;
    let wanted = Running::of(places, &places.profile, loaded);
    Ok(between(&running, &wanted))
}

/// Everything that a switch from one system to another would change.
fn between(running: &Running, wanted: &Running) -> Vec<Difference> {
    let mut found = differences(&running.setup, &wanted.setup);
    found.retain(|difference| difference.activation >= Activation::Rebuild);
    let mut also = |key: &str, text: &str, activation| {
        found.push(Difference {
            key: key.into(),
            text: text.into(),
            activation,
            sensitive: false,
            computers: Vec::new(),
        });
    };
    if running.lock != wanted.lock && wanted.lock.is_some() {
        also("lock", "System update", Activation::Rebuild);
    }
    if running.hardware.is_some() && running.hardware != wanted.hardware {
        also("hardware", "Hardware settings", Activation::Reboot);
    }
    if running.from_folder != wanted.from_folder && !found.iter().any(|d| d.key == "build") {
        let text = match wanted.from_folder {
            true => "Doma from a folder on this computer".into(),
            false => format!("Doma {}", wanted.setup.build),
        };
        found.push(Difference {
            key: "build".into(),
            text,
            activation: Activation::Rebuild,
            sensitive: wanted.from_folder,
            computers: Vec::new(),
        });
    }
    found
}

/// The [`key`] of the system that the present profile leads to.
pub fn present_key(service: &Service, loaded: &Loaded) -> Result<String> {
    let places = &service.places;
    key(
        places,
        &places.profile,
        &loaded.setup,
        &machine(places, loaded),
    )
}

/// What isn't active yet, and how far it is.
pub fn pending(service: &Service, loaded: &Loaded) -> Result<Vec<Pending>> {
    let places = &service.places;
    let differences = not_active(places, loaded)?;
    if differences.is_empty() {
        return Ok(Vec::new());
    }
    let key = present_key(service, loaded)?;
    let ready = systems(places).remove(&key);
    let now = service.builds.now();
    let failed = now.failed.clone().filter(|failed| failed.key == key);
    let state = if now.going_on.as_ref().is_some_and(|going| going.key == key) {
        PendingState::Building
    } else if let Some(ready) = &ready {
        match ready
            .waits_since
            .as_ref()
            .is_some_and(|since| *since == boot())
        {
            true => PendingState::NeedsRestart,
            false => PendingState::Built,
        }
    } else if failed.is_some() {
        PendingState::Failed
    } else {
        PendingState::Waiting
    };
    let failed = failed.filter(|_| state == PendingState::Failed);
    let snapshot = ready.map(|ready| ready.snapshot);
    Ok(differences
        .into_iter()
        .map(|difference| Pending {
            difference,
            state,
            snapshot: snapshot.clone().filter(|_| state != PendingState::Building),
            error: failed.as_ref().map(|failed| failed.error.clone()),
            log: failed.as_ref().and_then(|failed| failed.log.clone()),
        })
        .collect())
}

/// Where the running system is, and the one that the computer was started with.
pub fn on_the_disk(places: &Places) -> doma_activation_helper::places::Places {
    doma_activation_helper::places::Places {
        running: places.system.clone(),
        booted: places.system.with_file_name("booted-system"),
        ..doma_activation_helper::places::Places::default()
    }
}

/// Why a system that is ready can only start with a restart. `None` if it can take over right away.
pub fn why_restart(places: &Places, ready: &Ready) -> Option<Vec<String>> {
    // The computer may have been started again since it was made ready. On a virtual screen, no system is on the disk.
    let there = places.recorded("setup.json").exists() && ready.system.exists();
    let now = there
        .then(|| systems_here::compare(&on_the_disk(places), &ready.system).ok())
        .flatten();
    let unsure = ready.needs_restart && ready.reasons.is_empty();
    let reasons = now.map_or_else(
        || ready.reasons.clone(),
        |reasons| systems_here::names(&reasons),
    );
    (unsure || !reasons.is_empty()).then_some(reasons)
}

/// What the owner should know before activating what is built: that it needs a restart, and why.
pub fn restart(places: &Places, pending: &[Pending]) -> Option<String> {
    let built = |pending: &&Pending| pending.state == PendingState::Built;
    let snapshot = pending.iter().find(built)?.snapshot.as_ref()?;
    let ready = systems(places)
        .into_values()
        .find(|ready| ready.snapshot == *snapshot)?;
    let reasons = why_restart(places, &ready)?;
    Some(systems_here::needs_restart(&reasons, Differs::New))
}

/// Parts of the running system that only show at the next start, such as the unlock screen. The system counts as active.
///
/// Looking into them goes on beside this, and everybody hears when there is something to show.
pub fn at_the_next_start(service: &Arc<Service>) -> Vec<Pending> {
    let between = initrd::two(&on_the_disk(&service.places));
    let mut known = service.builds.next_start();
    if known.between != between {
        known.parts.clear();
        known.between.clone_from(&between);
        if let Some((booted, running)) = between {
            let service = Arc::clone(service);
            std::thread::spawn(move || {
                let parts = initrd::differing(&booted, &running).unwrap_or_else(|error| {
                    tracing::warn!("What shows at the next start isn't known: {error}");
                    BTreeSet::new()
                });
                let news = !parts.is_empty();
                let mut known = service.builds.next_start();
                // There may have been another switch in the meantime.
                if known.between != Some((booted, running)) {
                    return;
                }
                known.parts = parts;
                drop(known);
                if news {
                    service.tell(News::Status);
                }
            });
        }
    }
    let pending = |part: &Part| Pending {
        difference: Difference {
            key: format!("{}{}", Pending::NEXT_START, part.name()),
            text: part.text().into(),
            activation: Activation::Reboot,
            sensitive: false,
            computers: Vec::new(),
        },
        state: PendingState::NeedsRestart,
        snapshot: None,
        error: None,
        log: None,
    };
    known.parts.iter().map(pending).collect()
}

// Building.

/// The profile of this computer, frozen, and the key of the system it leads to.
pub struct Wanted {
    pub key: String,
    pub snapshot: Snapshot,
    pub machine: Machine,
}

/// Freezes a profile folder for this computer. Uses the network if the profile names a fork that isn't here yet.
pub fn freeze(service: &Service, folder: &Path, loaded: &Loaded) -> Result<Snapshot> {
    let places = &service.places;
    let source = Source::Folder {
        path: folder.to_owned(),
        entry: None,
    };
    let build = others::local_build(places);
    let ssh_key = Some(git_key(places)).filter(|key| key.exists());
    let options = Options {
        computer: match loaded.known() {
            Some(name) => Computer::Named(name),
            None if loaded.profile.computers().is_empty() => Computer::Named(&loaded.computer),
            None => Computer::Common,
        },
        build: build.as_deref(),
        ssh_key: ssh_key.as_deref(),
        ..Options::default()
    };
    Ok(resolve_with(&source, &places.snapshots(), &options)?)
}

/// Freezes the profile as it is now. Starts over if it changes meanwhile.
fn wanted(service: &Service) -> Result<Wanted> {
    let places = &service.places;
    for _ in 0..5 {
        let Now::Good(loaded) = service.now() else {
            // Says what is wrong with it.
            service.write()?.loaded()?;
            continue;
        };
        let machine = machine(places, &loaded);
        let before = key(places, &places.profile, &loaded.setup, &machine)?;
        let snapshot = freeze(service, &places.profile, &loaded)?;
        let after = key(places, &places.profile, &loaded.setup, &machine)?;
        let same = matches!(service.now(), Now::Good(now) if now.setup == loaded.setup);
        if same && before == after {
            return Ok(Wanted {
                key: after,
                snapshot,
                machine,
            });
        }
    }
    Err(Failure::new(
        "keeps-changing",
        "Your profile keeps changing, so Doma can't build it. Try again when nothing writes to it.",
    ))
}

/// Builds what isn't active yet. Asking again while the same is being built joins that build. If the profile has changed
/// since, the running build is stopped, because nobody wants its result any more. Returns the job.
pub async fn build(service: &Arc<Service>) -> Result<String> {
    let (loaded, key) = service
        .apart(|service| {
            let loaded = service.loaded()?;
            if let Now::Broken { problems, .. } = service.now() {
                return Err(problems.into());
            }
            let key = present_key(service, &loaded)?;
            Ok((loaded, key))
        })
        .await?;
    let old = service.builds.now().going_on.clone();
    if let Some(going) = old.filter(|going| going.alone) {
        if going.key == key {
            return Ok(going.job);
        }
        // It may have ended a moment ago, which is just as good.
        let _ = service.jobs.cancel(&going.job);
    }
    let ready = systems(&service.places).remove(&key);
    if let Some(ready) = ready.filter(|ready| ready.system.exists()) {
        // Such as after an update, which was built before it got into the profile.
        let result = json!({"snapshot": ready.snapshot});
        return Ok(service.jobs.done("build", "Ready to activate", result));
    }
    let text = match not_active(&service.places, &loaded)?.as_slice() {
        [] => "Building your system".to_owned(),
        [one] => format!("Building: {}", one.text),
        [one, more @ ..] => format!("Building: {} and {} more", one.text, more.len()),
    };
    let (builder, its_key) = (Arc::clone(service), key.clone());
    let id = service
        .jobs
        .start(Order::new("build", text), |job| async move {
            let done = build_as(&builder, &job, its_key, true).await;
            done.map(|(wanted, _)| json!({"snapshot": wanted.snapshot.id}))
        });
    service.builds.begins(&key, &id, true);
    service.tell(News::Status);
    Ok(id)
}

/// Makes the system of the present profile ready, as a part of another job. Your changes shows it like any other build, and
/// if it fails, the reason stays there with **Retry** and **Undo**. Builds exactly what the profile and its lock file say,
/// because the owner may have reviewed that.
pub async fn build_present(service: &Arc<Service>, job: &Handle) -> Result<(Wanted, Prepared)> {
    let key = service
        .apart(|service| present_key(service, &*service.loaded()?))
        .await?;
    service.builds.begins(&key, &job.id, false);
    service.tell(News::Status);
    build_as(service, job, key, false).await
}

/// Freezes the profile and makes its system ready, and notes how that ended. With `pin`, a lock file that is for another
/// Doma build is replaced first.
async fn build_as(
    service: &Arc<Service>,
    job: &Handle,
    mut key: String,
    pin: bool,
) -> Result<(Wanted, Prepared)> {
    let work = async {
        if pin && others::updates::pin_build(service, job).await? {
            key = service
                .apart(|service| present_key(service, &*service.loaded()?))
                .await?;
            service.builds.is_about(&key, &job.id);
            service.tell(News::Status);
        }
        let wanted = job
            .unless_cancelled(service.apart(|service| wanted(service)))
            .await?;
        let prepared = build_now(service, job, &wanted).await?;
        Ok((wanted, prepared))
    };
    let done: Result<(Wanted, Prepared)> = work.await;
    service.builds.ended(&key, &job.id, done.as_ref().err());
    service.tell(News::Status);
    done.map_err(|failure| Failure {
        text: split(&failure.text).0,
        ..failure
    })
}

/// The sentence for the owner, and what Nix said.
fn split(text: &str) -> (String, Option<String>) {
    match text.split_once("\n\n") {
        Some((sentence, log)) => (sentence.to_owned(), Some(log.to_owned())),
        None => (text.to_owned(), None),
    }
}

/// Makes the system of a frozen profile ready.
pub async fn build_now(service: &Arc<Service>, job: &Handle, wanted: &Wanted) -> Result<Prepared> {
    let prepared = job
        .unless_cancelled(prepare(service, job, &wanted.snapshot, &wanted.machine))
        .await?;
    let ready = Ready::of(&prepared);
    let key = wanted.key.clone();
    service
        .apart(move |service| {
            remember(&service.places, |systems| {
                systems.insert(key, ready);
            })
        })
        .await?;
    Ok(prepared)
}

fn no_helper() -> Failure {
    Failure::unavailable(
        "Doma's activation helper isn't on this computer, so nothing can be built or activated here.",
    )
}

/// Notes that the system of a snapshot is ready, if it is the one that the present profile leads to.
pub fn is_ready(service: &Service, snapshot: &str, prepared: &Prepared) -> Result<()> {
    let wanted = wanted(service)?;
    if wanted.snapshot.id == snapshot {
        remember(&service.places, |systems| {
            systems.insert(wanted.key, Ready::of(prepared));
        })?;
    }
    Ok(())
}

/// Has the activation helper make a system ready. Dropping this stops it, because the helper stops when the connection
/// of whoever asked is gone.
pub async fn prepare(
    service: &Arc<Service>,
    job: &Handle,
    snapshot: &Snapshot,
    machine: &Machine,
) -> Result<Prepared> {
    if service.helper(doma_bus::ACTIVATION).await?.is_none() {
        return Err(no_helper());
    }
    let own = zbus::Connection::system().await?;
    let helper = ActivationProxy::new(&own).await?;
    let (folder, hardware, passwords, sent) = {
        let (place, text) = (snapshot.folder.clone(), machine.to_json()?);
        service
            .apart(move |service| {
                let folder = File::open(&place).map_err(Failure::io(&place))?;
                let hardware = to_hand_over("hardware.json", &text)?;
                let passwords = stored_passwords(&service.places)?;
                let sent = match &passwords {
                    Some(passwords) => Some(to_hand_over("secrets.json", &passwords.to_json()?)?),
                    None => None,
                };
                Ok((folder, hardware, passwords, sent))
            })
            .await?
    };
    let id = prepared_id_with(&snapshot.id, machine, passwords.as_ref())?;
    let mut progress = helper.receive_preparing().await?;
    let work = async {
        let (folder, hardware) = (folder.as_fd(), hardware.as_fd());
        match &sent {
            Some(sent) => {
                let done = helper
                    .prepare_with_passwords(folder.into(), hardware.into(), sent.as_fd().into())
                    .await;
                match done {
                    // The stand-in on a virtual screen, where nothing needs a password.
                    Err(zbus::Error::MethodError(name, ..))
                        if name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod" =>
                    {
                        tracing::warn!("This helper doesn't take stored passwords.");
                        helper.prepare(folder.into(), hardware.into()).await
                    }
                    done => done,
                }
            }
            None => helper.prepare(folder.into(), hardware.into()).await,
        }
    };
    tokio::pin!(work);
    let answer = loop {
        tokio::select! {
            biased;
            Some(signal) = progress.next() => {
                if let Ok(now) = signal.args()
                    && *now.prepared() == id
                {
                    job.say(now.text().to_owned(), u8::try_from(*now.percent()).ok());
                }
            }
            done = &mut work => break done?,
        }
    };
    let prepared: Prepared = serde_json::from_str(&answer)?;
    if prepared.snapshot != snapshot.id {
        return Err(Failure::failed(
            "The activation helper has built something else than what you see here. Nothing has changed.",
        ));
    }
    Ok(prepared)
}

/// A file without a name, for the helper to read.
fn to_hand_over(name: &str, bytes: &[u8]) -> Result<File> {
    let mut file = tempfile::tempfile().map_err(Failure::io(name))?;
    file.write_all(bytes)
        .and_then(|()| file.rewind())
        .map_err(Failure::io(name))?;
    Ok(file)
}

/// The passwords that the system needs, such as those for Wi-Fi, encrypted as they are in the repository. Like all
/// secrets, they are those of today, whichever version is built.
fn stored_passwords(places: &Places) -> Result<Option<Passwords>> {
    let own = places.profile.join("hosts").join(this_computer(places));
    if !places.profile.join("secrets").is_dir() && !own.join("secrets").is_dir() {
        return Ok(None);
    }
    let folder = tempfile::tempdir().map_err(Failure::io("secrets"))?;
    // Root reads the key there while the system starts, before anything is mounted in the home folder.
    let key = places.key();
    let at_boot = Path::new("/persistent").join(key.strip_prefix("/").unwrap_or(&key));
    let list = secrets::open_at(places)?
        .for_agenix(folder.path(), &at_boot)
        .map_err(secrets::failure)?;
    if !list.locked.is_empty() {
        tracing::warn!(
            "The system does without these passwords, because this computer can't open them yet: {}",
            list.locked.join(", ")
        );
    }
    let passwords = Passwords::read(folder.path())?;
    Ok(Some(passwords).filter(|passwords| !passwords.is_empty()))
}

// Activating.

/// What came of a switch.
#[derive(Debug, Clone, PartialEq)]
pub struct Switched {
    pub generation: Option<u64>,
    pub needs_restart: bool,
}

impl Switched {
    /// Only settings changed that the session reads itself.
    pub fn nothing() -> Switched {
        Switched {
            generation: None,
            needs_restart: false,
        }
    }

    /// The result of the job.
    pub fn result(&self) -> Value {
        json!({"generation": self.generation, "needs-restart": self.needs_restart})
    }
}

/// Switches to a system that is ready, at once or with the next restart. `setup` is what it was made from.
pub async fn switch(
    service: &Arc<Service>,
    prepared: &Prepared,
    key: &str,
    running: Running,
) -> Result<Switched> {
    let bus = service
        .helper(doma_bus::ACTIVATION)
        .await?
        .ok_or_else(no_helper)?;
    let helper = ActivationProxy::new(&bus).await?;
    let when = if prepared.needs_restart {
        "next-boot"
    } else {
        "now"
    };
    helper.switch(&prepared.id, when).await?;
    let generations: Vec<Generation> = serde_json::from_str(&helper.generations().await?)?;
    let generation = generations
        .iter()
        .find(|generation| match prepared.needs_restart {
            // The newest that was made from this snapshot.
            true => generation.snapshot.as_deref() == Some(&prepared.snapshot),
            false => generation.current,
        });
    let switched = Switched {
        generation: generation.map(|generation| generation.number),
        needs_restart: prepared.needs_restart,
    };
    let (key, waits) = (key.to_owned(), prepared.needs_restart);
    service
        .apart(move |service| {
            remember(&service.places, |systems| {
                for (its, ready) in systems.iter_mut() {
                    // Only one of them starts next.
                    ready.waits_since = (waits && *its == key).then(boot);
                }
            })?;
            if !waits {
                running.write(&service.places)?;
            }
            Ok(())
        })
        .await?;
    if !prepared.needs_restart {
        service.switched.notify_one();
    }
    service.names_matter.notify_one();
    service.tell(News::Status);
    Ok(switched)
}

/// The running system is the right one, and stays it at the next start: a version that has waited for a restart doesn't
/// any more.
pub async fn stay_with(service: &Arc<Service>, running: u64) -> Result<()> {
    // Whoever comes second finds that nothing waits any more.
    let _staying = service.builds.staying.lock().await;
    if !one_waits(&service.places) {
        return Ok(());
    }
    let bus = service
        .helper(doma_bus::ACTIVATION)
        .await?
        .ok_or_else(no_helper)?;
    let helper = ActivationProxy::new(&bus).await?;
    helper.go_to(running, "now").await?;
    service
        .apart(|service| {
            remember(&service.places, |systems| {
                for ready in systems.values_mut() {
                    ready.waits_since = None;
                }
            })
        })
        .await
}

/// Whether another system starts next than the one that runs.
fn one_waits(places: &Places) -> bool {
    let now = boot();
    systems(places)
        .values()
        .any(|ready| ready.waits_since.as_ref() == Some(&now))
}

/// The system that runs now.
pub async fn running_generation(service: &Arc<Service>) -> Result<Option<Generation>> {
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Ok(None);
    };
    let list = ActivationProxy::new(&bus).await?.generations().await?;
    let list: Vec<Generation> = serde_json::from_str(&list)?;
    Ok(list.into_iter().find(|generation| generation.current))
}

/// Sees to it that a version doesn't start next that the owner has taken back while it waited for a restart, with Undo,
/// by hand or in any other way. Never ends.
pub async fn follow(service: Arc<Service>) {
    let mut last = None;
    loop {
        match take_back_what_waits(&service, last.take()).await {
            Ok(key) => last = key,
            Err(failure) => tracing::warn!("The next start may not be the right one: {failure}"),
        }
        service.system_matters.notified().await;
    }
}

/// `last` is where the profile led at the last look. Returns where it leads now, if a version waits.
///
/// Only a change of the profile takes a version back. The owner can also activate one that isn't in the profile.
async fn take_back_what_waits(
    service: &Arc<Service>,
    last: Option<String>,
) -> Result<Option<String>> {
    let (key, taken_back) = service
        .apart(move |service| {
            let Now::Good(loaded) = service.now() else {
                return Ok((last, false));
            };
            if !one_waits(&service.places) {
                return Ok((None, false));
            }
            let key = present_key(service, &loaded)?;
            let changed = last.is_some_and(|last| last != key);
            let taken_back = changed
                && service.visiting()?.is_none()
                && not_active(&service.places, &loaded)?.is_empty();
            Ok((Some(key), taken_back))
        })
        .await?;
    if taken_back && let Some(running) = running_generation(service).await? {
        stay_with(service, running.number).await?;
        service.tell(News::Status);
    }
    Ok(key)
}

/// Activates what was built from this snapshot. Returns the job.
pub async fn activate(service: &Arc<Service>, caller: &Caller, snapshot: &str) -> Result<String> {
    let step = Step::to(service, snapshot).await?;
    let changes = step.changes.clone();
    caller
        .confirm(&service.places, "activate a new version", changes)
        .await?;
    Ok(step.take(service))
}

/// The same as a part of something that the owner has agreed to already.
pub async fn activate_as_agreed(service: &Arc<Service>, snapshot: &str) -> Result<String> {
    Ok(Step::to(service, snapshot).await?.take(service))
}

/// From the running system to one that is built.
struct Step {
    key: String,
    frozen: Snapshot,
    machine: Machine,
    running: Running,
    /// What will really happen, and not what the profile says by now.
    changes: Vec<Difference>,
}

impl Step {
    async fn to(service: &Arc<Service>, snapshot: &str) -> Result<Step> {
        let id = snapshot.to_owned();
        service
            .apart(move |service| {
                if service.visiting()?.is_some() {
                    return Err(Failure::on_a_visit());
                }
                let places = &service.places;
                let ready = systems(places)
                    .into_iter()
                    .find(|(_, ready)| ready.snapshot == id);
                let (key, _) = ready.ok_or_else(|| {
                    Failure::refused(
                        "This version isn't built yet. Build it first, and then activate it.",
                    )
                })?;
                let loaded = service.loaded()?;
                let machine = machine(places, &loaded);
                let wanted = self::key(places, &places.profile, &loaded.setup, &machine)?;
                let frozen = Snapshot::open(&places.snapshots(), &id)?;
                // The settings of the session may have moved on since the build. If anything else has, this is an older
                // state of the profile, and Your changes shows the difference.
                let running = Running {
                    setup: match wanted == key {
                        true => loaded.setup.clone(),
                        false => frozen.setup.clone(),
                    },
                    lock: std::fs::read(frozen.folder.join("flake.lock"))
                        .ok()
                        .map(|lock| hash(&lock)),
                    hardware: Some(machine.hardware.clone()),
                    from_folder: frozen.manifest()?.build == doma_snapshot::Build::Folder,
                };
                let changes = between(&Running::read(places, &loaded)?, &running);
                Ok(Step {
                    key,
                    frozen,
                    machine,
                    running,
                    changes,
                })
            })
            .await
    }

    /// Returns the job.
    fn take(self, service: &Arc<Service>) -> String {
        let Step {
            key,
            frozen,
            machine,
            running,
            ..
        } = self;
        let order = Order::new("activate", "Activating").about(&frozen.id);
        let service = Arc::clone(service);
        Arc::clone(&service.jobs).start(order, |job| async move {
            // It is there already, unless somebody has cleaned up. The helper also looks again what a switch would do.
            let prepared = prepare(&service, &job, &frozen, &machine);
            let prepared = job.unless_cancelled(prepared).await?;
            job.keeps_going(
                "Doma is switching to the new version, and that can't be stopped halfway.",
            )?;
            job.say("Switching to the new version", None);
            let switched = switch(&service, &prepared, &key, running).await?;
            Ok(switched.result())
        })
    }
}

// Going back to what runs.

/// How to undo a change that is committed already.
pub enum Back {
    Changes(Vec<Change>),
    /// The `flake.lock` of the running system.
    Lock(Vec<u8>),
}

/// The opposite of a change that isn't active yet, by its key in [`Pending`].
pub fn back(service: &Service, loaded: &Loaded, key: &str) -> Result<Back> {
    let places = &service.places;
    let gone = || {
        Failure::not_found(format!(
            "The change \"{key}\" isn't there any more. Look at your changes again."
        ))
    };
    if !not_active(places, loaded)?
        .iter()
        .any(|difference| difference.key == key)
    {
        return Err(gone());
    }
    if key == "lock" {
        let lock = std::fs::read(places.recorded("flake.lock")).map_err(|_| {
            Failure::refused(
                "The running system doesn't say which versions it was built with. Go to an earlier version in \
                 History instead.",
            )
        })?;
        return Ok(Back::Lock(lock));
    }
    let running = serde_json::to_value(Running::read(places, loaded)?.setup)?;
    let entry = Schema::current().profile.iter().find(|entry| {
        key.strip_prefix(entry.key.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    });
    let Some(entry) = entry else {
        return Err(Failure::refused(
            "This can't be undone here. Go to an earlier version in History instead.",
        ));
    };
    let computers = Computers::All;
    if let Some(app) = key.strip_prefix("software.apps.") {
        let app = app.to_owned();
        let had = running["software"]["apps"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|a| *a == *app);
        return Ok(Back::Changes(vec![match had {
            true => Change::AddApp { app, computers },
            false => Change::RemoveApp { app, computers },
        }]));
    }
    let value = entry
        .key
        .split('.')
        .try_fold(&running, |value, name| value.get(name));
    let key = entry.key.clone();
    Ok(Back::Changes(vec![
        match value.filter(|value| !value.is_null()) {
            Some(value) => Change::Set {
                key,
                value: value.clone(),
                computers,
            },
            None => Change::Unset { key, computers },
        },
    ]))
}
