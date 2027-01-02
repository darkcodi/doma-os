//! From the profile to the running system: what isn't active yet, building it, and switching to it.
//!
//! Nothing is built here. The activation helper works out for itself which system a snapshot and the hardware settings
//! lead to, and makes it ready (docs/ARCHITECTURE.md, "What happens when you change something"). This module freezes the
//! profile, asks for that, and remembers what is ready.

use crate::apps::{self, Exactly};
use crate::caller::Caller;
use crate::changes::timestamp;
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::others::{self, secrets};
use crate::own::running_hardware;
use crate::places::{Places, boot, git_key};
use crate::service::{Loaded, News, Now, Service, this_computer};
use crate::sets::{self, Set};
use doma_activation_helper::flake::{Machine, Passwords};
use doma_activation_helper::generations;
use doma_activation_helper::helper::prepared_id_with;
use doma_activation_helper::initrd::{self, Part};
use doma_activation_helper::machine::{self as systems_here, Differs};
use doma_bus::ActivationProxy;
use doma_bus::types::{Generation, Pending, PendingState, Prepared};
use doma_history::Root;
use doma_profile::{
    Activation, Change, Computers, Difference, Format, Hardware, Kind, NeedsSystem, Schema, Setup,
    differences,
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

mod folder;
pub(crate) use folder::install_folder;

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
    keys: Keys,
    job: String,
    /// The job does nothing else. Others go on afterwards, such as **Use this Doma**.
    alone: bool,
}

#[derive(Debug, Clone)]
struct Failed {
    keys: Keys,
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

    fn begins(&self, keys: &Keys, job: &str, alone: bool) {
        let mut now = self.now();
        now.going_on = Some(GoingOn {
            keys: keys.clone(),
            job: job.to_owned(),
            alone,
        });
        now.failed = None;
    }

    /// The profile has changed because of the build itself.
    fn is_about(&self, keys: &Keys, job: &str) {
        if let Some(going) = self
            .now()
            .going_on
            .as_mut()
            .filter(|going| going.job == job)
        {
            keys.clone_into(&mut going.keys);
        }
    }

    /// Notes what Your changes shows from now on.
    fn ended(&self, keys: &Keys, job: &str, failure: Option<&Failure>) {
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
                    keys: keys.clone(),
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
    /// The owner chose this source in Doma Update but has yet to activate it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub source_change: bool,
    /// What the helper calls it. Empty if nobody has built it here.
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
    /// All apps of the profile when that happened, if a visit, a Return or **Restore** did it. The profile is there
    /// already, and its apps wait together with the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with_apps: Option<Vec<String>>,
    /// RFC 3339.
    pub made: String,
}

impl Ready {
    /// One that is on the disk already, although nothing is noted about it, such as that of the installation.
    pub fn from_before(system: PathBuf, snapshot: Option<String>) -> Ready {
        Ready {
            snapshot: snapshot.unwrap_or_default(),
            source_change: false,
            prepared: String::new(),
            system,
            needs_restart: true,
            reasons: Vec::new(),
            waits_since: None,
            with_apps: None,
            made: timestamp(),
        }
    }

    fn of(prepared: &Prepared) -> Ready {
        Ready {
            snapshot: prepared.snapshot.clone(),
            source_change: false,
            prepared: prepared.id.clone(),
            system: prepared.system.clone().into(),
            needs_restart: prepared.needs_restart,
            reasons: prepared.reasons.clone(),
            waits_since: None,
            with_apps: None,
            made: timestamp(),
        }
    }

    /// Whether it starts next.
    fn waits(&self) -> bool {
        self.waits_since
            .as_ref()
            .is_some_and(|since| *since == boot())
    }

    /// Whether it is still there. On a virtual screen, no system is ever on a disk.
    pub fn is_there(&self, places: &Places) -> bool {
        is_on_the_disk(places, &self.system)
    }
}

/// Whether a system is still on the disk. On a virtual screen, none ever is.
pub fn is_on_the_disk(places: &Places, system: &Path) -> bool {
    system.exists() || !places.recorded("setup.json").exists()
}

pub type Systems = BTreeMap<String, Ready>;

/// Before the number of a generation, for a system that nobody knows the profile of.
const BY_NUMBER: &str = "generation-";

/// Before the key of a profile, for a system that wasn't built for it here, and that came together with it after a visit or a Return.
/// After a Return, only the settings were compared, and not the files, such as passwords. So it is ready only while it waits.
const BY_SETTINGS: &str = "settings-";

fn systems_path(places: &Places) -> PathBuf {
    places.state.join("systems.json")
}

pub fn systems(places: &Places) -> Systems {
    let text = places.read_own(&systems_path(places)).unwrap_or_default();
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
    places.write_own(&systems_path(places), &serde_json::to_vec(&systems)?)
}

// What is wanted, and what is running.

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The hash of a file, if it is there.
fn hash_of(path: &Path) -> Option<String> {
    Some(hash(&std::fs::read(path).ok()?))
}

/// The same for a file of the profile in this folder, which may be a link to another file of it. Every program can make one that leads
/// elsewhere, and the hash of a short secret is as good as the secret.
fn hash_in(folder: &Path, name: &str) -> Option<String> {
    let (root, inside) = match doma_profile::host_of(folder) {
        Some((root, computer)) => (root, Path::new("hosts").join(computer)),
        None => (folder, PathBuf::new()),
    };
    let text = Root::open(root).and_then(|root| root.read_linked(inside.join(name)));
    Some(hash(&text.ok()??))
}

/// The computer that a system is for.
pub fn machine(places: &Places, loaded: &Loaded) -> Machine {
    let mut hardware = loaded
        .known()
        .and_then(|name| loaded.profile.hardware(name).ok())
        .or_else(|| running_hardware(places))
        .unwrap_or_default();
    let platform = match hardware.platform.is_empty() {
        true => format!("{}-linux", std::env::consts::ARCH),
        false => hardware.platform.clone(),
    };
    hardware.for_startup();
    Machine {
        computer: loaded.computer.clone(),
        hardware: Hardware {
            platform,
            ..hardware
        },
    }
}

/// Which system a profile leads to, as a hash of everything in it that a build depends on. Settings that the session reads
/// itself aren't in it, so a new wallpaper leads to the same key.
///
/// Nobody knows before a build whether a system has all apps in it, as those from before the sets of apps. So there are two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keys {
    /// With all apps, for a system that has them in it. It is the same as it was in Doma 0.2.1.
    pub inside: String,
    /// Without those that are in a set, for a system that leaves them there.
    pub apart: String,
}

impl Keys {
    /// The one under which a system is noted.
    fn of_system(&self, system: &Path) -> &str {
        match sets::maker(system) {
            Some(_) => &self.apart,
            None => &self.inside,
        }
    }

    /// The system that was made ready for one of them.
    pub fn find<'a>(&'a self, systems: &'a Systems) -> Option<(&'a str, &'a Ready)> {
        let find = |key: &'a String| systems.get(key).map(|ready| (&**key, ready));
        find(&self.apart).or_else(|| find(&self.inside))
    }

    /// The same, or the one that starts next and came together with this profile.
    fn find_next<'a>(&'a self, systems: &'a Systems) -> Option<&'a Ready> {
        let came_along = systems.iter().find(|(key, ready)| {
            let key = key.strip_prefix(BY_SETTINGS);
            ready.waits() && key == Some(self.of_system(&ready.system))
        });
        let ready = came_along.map(|(_, ready)| ready);
        ready.or_else(|| Some(self.find(systems)?.1))
    }

    /// Whether both lead to the same system, as far as that can be said before it is built: like the running one, it either has
    /// its apps in it or not.
    pub fn is_same(&self, other: &Keys, places: &Places) -> bool {
        match apps::needs(places) {
            Some(_) => self.apart == other.apart,
            None => self.inside == other.inside,
        }
    }
}

/// The [`Keys`] of a profile. `folder` holds it, or another version of it.
pub fn keys(places: &Places, folder: &Path, setup: &Setup, machine: &Machine) -> Result<Keys> {
    let file = |format: Format, name: &str| match format {
        _ if format.names_file(name) => hash_in(folder, name),
        Format::Secret => password(places, &machine.computer, name),
        _ => None,
    };
    let lock = hash_in(folder, "flake.lock");
    keys_with(places, setup, machine, lock, &file)
}

/// The hash of an encrypted password. Passwords never travel in time, so it is always that of today.
fn password(places: &Places, computer: &str, name: &str) -> Option<String> {
    let own = format!("hosts/{computer}/secrets/{name}.age");
    let paths = [own, format!("secrets/{name}.age")];
    paths
        .iter()
        .find_map(|path| hash_in(&places.active(), path))
}

/// `file` has the hash of a file that a setting names, such as a certificate or a password.
fn keys_with(
    places: &Places,
    setup: &Setup,
    machine: &Machine,
    lock: Option<String>,
    file: &dyn Fn(Format, &str) -> Option<String>,
) -> Result<Keys> {
    let all = serde_json::to_value(setup)?;
    let mut parts = BTreeMap::new();
    let mut files = BTreeMap::new();
    for entry in &Schema::current().profile {
        if entry.activation < Activation::Rebuild {
            continue;
        }
        let value = entry
            .key
            .split('.')
            .try_fold(&all, |value, name| value.get(name));
        if let Some(value) = value {
            files_in(&entry.value, value, file, &mut files);
            parts.insert(entry.key.clone(), value.clone());
        }
    }
    let machine: Value = serde_json::from_slice(&machine.to_json()?)?;
    let whole = json!({
        "setup": {},
        "files": files,
        "lock": lock,
        "local-build": others::local_build(places),
        "machine": machine,
    });
    let with = |apps: &[String], are_apart: bool| -> Result<String> {
        let mut parts = parts.clone();
        // The schema says that it needs no build, and that is right for most of them.
        parts.insert("software.apps".into(), json!(apps));
        let mut whole = whole.clone();
        whole["setup"] = json!(parts);
        if are_apart {
            // Otherwise a profile without apps would have the same key twice.
            whole["apps"] = json!("apart");
        }
        Ok(hash(&serde_json::to_vec(&whole)?))
    };
    Ok(Keys {
        inside: with(&setup.software.apps, false)?,
        apart: with(&setup.system_apps(NeedsSystem::own()), true)?,
    })
}

/// Whether a system that a version was noted with is still the one that it leads to: it says itself that it was made from these
/// settings, for this computer and with the files and passwords of today. In doubt it isn't, and nothing but a build helps.
pub fn is_made_for(places: &Places, system: &Path, keys: &Keys) -> bool {
    let is_it = |its: &Keys| its.of_system(system) == keys.of_system(system);
    made_from(places, system).is_some_and(|its| its.iter().any(is_it))
}

/// The [`Keys`] of a system, by what it says about itself. There are two, because the first profile begins with the lock file that
/// the system of the installation brings, and that isn't the one in its snapshot.
fn made_from(places: &Places, system: &Path) -> Option<[Keys; 2]> {
    let doma = system.join("doma");
    let says = |name: &str| std::fs::read(doma.join(name)).ok();
    let setup: Setup = serde_json::from_slice(&says("setup.json")?).ok()?;
    let machine = Machine::from_json(&says("hardware.json")?).ok()?;
    let snapshot: Value = serde_json::from_slice(&says("snapshot.json")?).ok()?;
    // Up to version 0.2.3, a system doesn't say which passwords it has.
    let passwords = says("passwords.json");
    let passwords = passwords
        .map(|text| serde_json::from_slice::<BTreeMap<String, String>>(&text))
        .transpose()
        .ok()?;
    // Nobody knows what was in the folder then.
    if snapshot["build"]["from"] == "folder" || others::local_build(places).is_some() {
        return None;
    }
    // Also one that no setting names.
    let is_of_today = |(name, its): (&String, &String)| {
        password(places, &machine.computer, name).as_ref() == Some(its)
    };
    if !passwords.iter().flatten().all(is_of_today) {
        return None;
    }
    let frozen = |name: &str| Some(snapshot["files"][name]["sha256"].as_str()?.to_owned());
    let file = |format: Format, name: &str| match (format, &passwords) {
        _ if format.names_file(name) => frozen(name),
        (Format::Secret, Some(passwords)) => passwords.get(name).cloned(),
        (Format::Secret, None) => Some("unknown".into()),
        _ => None,
    };
    let with = |lock| keys_with(places, &setup, &machine, lock, &file).ok();
    Some([
        with(frozen("flake.lock"))?,
        with(hash_of(&doma.join("flake.lock")))?,
    ])
}

/// The files that a setting names, such as certificates and passwords, by the hash of their content.
fn files_in(
    kind: &Kind,
    value: &Value,
    file: &dyn Fn(Format, &str) -> Option<String>,
    found: &mut BTreeMap<String, String>,
) {
    match (kind, value) {
        (Kind::Text { format }, Value::String(name)) => {
            if let Some(hash) = file(*format, name) {
                found.insert(name.clone(), hash);
            }
        }
        (Kind::List { of, .. }, Value::Array(items)) => {
            items
                .iter()
                .for_each(|item| files_in(of, item, file, found));
        }
        (Kind::Table { fields, .. }, Value::Object(table)) => {
            for field in fields {
                if let Some(value) = table.get(&field.key) {
                    files_in(&field.value, value, file, found);
                }
            }
        }
        _ => {}
    }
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
    /// Which apps are a part of it. `None`: all of them, or nobody has asked. The system itself says that.
    #[serde(skip)]
    pub needs: Option<NeedsSystem>,
}

impl Running {
    fn path(places: &Places) -> PathBuf {
        places.state.join("running.json")
    }

    /// What the system itself says, with the apps that are there. Without NixOS underneath, as on a virtual screen, what was
    /// activated last. If nothing ever was, the profile counts as active that is there now.
    pub fn read(places: &Places, loaded: &Loaded) -> Result<Running> {
        let mut running = Running::read_system(places, loaded)?;
        let apps = &mut running.setup.software.apps;
        *apps = apps::running(places, apps);
        running.needs = apps::needs(places);
        Ok(running)
    }

    /// The same for another system on the disk, without a look at the profile. `None` if it doesn't say what it was made from.
    pub fn of_system(places: &Places, system: &Path) -> Option<Running> {
        let its = Places {
            system: system.to_owned(),
            ..places.clone()
        };
        let mut running = Running::recorded(&its)?;
        let apps = &mut running.setup.software.apps;
        *apps = apps::running(&its, apps);
        running.needs = apps::needs(&its);
        Some(running)
    }

    /// What the system says, with the apps that it was built with.
    fn recorded(places: &Places) -> Option<Running> {
        let recorded = |name: &str| std::fs::read(places.recorded(name)).ok();
        let setup = serde_json::from_slice(&recorded("setup.json")?).ok()?;
        let manifest: Value = recorded("snapshot.json")
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let of_snapshot = manifest["files"]["flake.lock"]["sha256"].as_str();
        // The first profile starts with the lock file that the system itself brings. It pins the same versions as the one in
        // the snapshot, in other words.
        let brought = recorded("flake.lock").map(|lock| hash(&lock));
        let same = brought.is_some() && brought == hash_in(&places.active(), "flake.lock");
        let lock = match of_snapshot {
            Some(lock) if !same => Some(lock.to_owned()),
            _ => brought,
        };
        let mut hardware = running_hardware(places);
        if let Some(hardware) = &mut hardware {
            hardware.for_startup();
        }
        Some(Running {
            setup,
            lock,
            hardware,
            from_folder: manifest["build"]["from"] == "folder",
            needs: None,
        })
    }

    fn read_system(places: &Places, loaded: &Loaded) -> Result<Running> {
        if let Some(running) = Running::recorded(places) {
            return Ok(running);
        }
        if let Ok(text) = places.read_own(&Running::path(places))
            && let Ok(running) = serde_json::from_slice(&text)
        {
            return Ok(running);
        }
        let running = Running::of(places, &places.active(), loaded);
        // On a full disk, Your changes still has to say what it can.
        if let Err(failure) = running.write(places) {
            tracing::warn!("{failure}");
        }
        Ok(running)
    }

    /// Everything about settings that isn't the same in another system. Apps count only if they are a part of it.
    fn differences(&self, wanted: &Running) -> Vec<Difference> {
        let mut found = differences(&self.setup, &wanted.setup);
        found.retain_mut(|difference| {
            if let Some(app) = difference.key.strip_prefix("software.apps.") {
                difference.activation = Activation::Rebuild;
                return self.needs.as_ref().is_none_or(|needs| needs.has(app));
            }
            difference.activation >= Activation::Rebuild
        });
        found
    }

    /// Whether nothing has to be built to get from this system to another one.
    pub fn leads_to(&self, wanted: &Running) -> bool {
        self.differences(wanted).is_empty()
            && (wanted.lock.is_none() || self.lock == wanted.lock)
            && (self.hardware.is_none() || self.hardware == wanted.hardware)
            && self.from_folder == wanted.from_folder
    }

    /// The system that the profile in this folder leads to.
    pub fn of(places: &Places, folder: &Path, loaded: &Loaded) -> Running {
        let lock = hash_in(folder, "flake.lock");
        Running {
            setup: loaded.setup.clone(),
            lock,
            hardware: Some(machine(places, loaded).hardware),
            // A version from History has the build that it names.
            from_folder: folder == places.active() && others::local_build(places).is_some(),
            needs: None,
        }
    }

    pub fn write(&self, places: &Places) -> Result<()> {
        places.write_own(&Running::path(places), &serde_json::to_vec(self)?)
    }
}

/// Everything in which the profile and the running system differ and that needs a build, in plain words. The apps that need
/// none are in [`apps::not_active`].
pub fn not_active(places: &Places, loaded: &Loaded) -> Result<Vec<Difference>> {
    let running = Running::read(places, loaded)?;
    let wanted = Running::of(places, &places.active(), loaded);
    Ok(between(&running, &wanted))
}

/// Everything that a switch from one system to another would change.
fn between(running: &Running, wanted: &Running) -> Vec<Difference> {
    let mut found = running.differences(wanted);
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

/// Whether the running system was built with other files than those behind these keys. A profile only has the names of its Wi-Fi
/// passwords and certificates, so [`not_active`] can't tell that one of them has changed. One that nothing is noted about, as from
/// the installer, passes for right.
pub fn has_other_files(places: &Places, keys: &Keys) -> bool {
    let Ok(running) = places.system.canonicalize() else {
        return false;
    };
    let systems = systems(places);
    let its = systems
        .iter()
        .filter(|(key, ready)| ready.system == running && !key.starts_with(BY_NUMBER));
    let its: Vec<&str> = its
        .map(|(key, _)| key.strip_prefix(BY_SETTINGS).unwrap_or(key))
        .collect();
    !its.is_empty() && its.iter().all(|key| *key != keys.of_system(&running))
}

/// The [`Keys`] of the system that the present profile leads to.
pub fn present_keys(service: &Service, loaded: &Loaded) -> Result<Keys> {
    let places = &service.places;
    keys(
        places,
        &places.active(),
        &loaded.setup,
        &machine(places, loaded),
    )
}

/// What isn't active yet, and how far it is: first what needs another system, then the apps that don't.
pub fn pending(service: &Service, loaded: &Loaded) -> Result<Vec<Pending>> {
    let mut pending = of_the_system(service, loaded)?;
    let apps = apps::pending(service, loaded, &pending);
    pending.extend(apps);
    pending.extend(crate::flathub::pending(service, loaded));
    pending.extend(crate::file_apps::pending(service, loaded));
    Ok(pending)
}

fn of_the_system(service: &Service, loaded: &Loaded) -> Result<Vec<Pending>> {
    let places = &service.places;
    let differences = not_active(places, loaded)?;
    if differences.is_empty() {
        return Ok(Vec::new());
    }
    let keys = present_keys(service, loaded)?;
    let ready = keys.find_next(&systems(places)).cloned();
    let now = service.builds.now();
    let is_it = |its: &Keys| its.is_same(&keys, places);
    let failed = now.failed.clone().filter(|failed| is_it(&failed.keys));
    let state = if now
        .going_on
        .as_ref()
        .is_some_and(|going| is_it(&going.keys))
    {
        PendingState::Building
    } else if let Some(ready) = &ready {
        match ready.waits() {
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
        profiles: places.profiles.clone(),
        firmware: places.firmware.clone(),
        ..doma_activation_helper::places::Places::default()
    }
}

/// The generation that starts by default, and its system. `None` if nobody can say that, as on a virtual screen.
pub fn by_default(places: &Places) -> Option<(u64, PathBuf)> {
    let here = on_the_disk(places);
    let number = generations::default(&here)?;
    Some((number, here.profile().canonicalize().ok()?))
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
    pub keys: Keys,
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
pub(crate) fn wanted(service: &Service) -> Result<Wanted> {
    let places = &service.places;
    for _ in 0..5 {
        let Now::Good(loaded) = service.now() else {
            // Says what is wrong with it.
            service.write()?.loaded()?;
            continue;
        };
        let machine = machine(places, &loaded);
        let before = keys(places, &places.active(), &loaded.setup, &machine)?;
        let snapshot = freeze(service, &places.active(), &loaded)?;
        let after = keys(places, &places.active(), &loaded.setup, &machine)?;
        let same = matches!(service.now(), Now::Good(now) if now.setup == loaded.setup);
        if same && before == after {
            return Ok(Wanted {
                keys: after,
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
///
/// Apps that need no build are on their way already. If some of them failed or were stopped, this tries them once more. If
/// nothing else is missing, the job only waits for them.
pub async fn build(service: &Arc<Service>) -> Result<String> {
    let (loaded, keys, differences) = service
        .apart(|service| {
            let loaded = service.loaded()?;
            if let Now::Broken { problems, .. } = service.now() {
                return Err(problems.into());
            }
            let keys = present_keys(service, &loaded)?;
            let differences = not_active(&service.places, &loaded)?;
            Ok((loaded, keys, differences))
        })
        .await?;
    let from_flathub = crate::flathub::try_again(service).await?;
    let from_files = crate::file_apps::try_again(service).await?;
    let old = service.builds.now().going_on.clone();
    let mut old = old.filter(|going| going.alone);
    if let Some(going) = old.take_if(|going| !going.keys.is_same(&keys, &service.places)) {
        // It may have ended a moment ago, which is just as good.
        let _ = service.jobs.cancel(&going.job);
    }
    if differences.is_empty() {
        if let Some(job) = apps::wait_for_all(service, &loaded).await? {
            return Ok(job);
        }
        // Nothing else is missing, so there is nothing to build.
        if let Some(job) = from_flathub.or(from_files) {
            return Ok(job);
        }
    } else {
        apps::ask(service);
    }
    if let Some(going) = old {
        return Ok(going.job);
    }
    let systems = systems(&service.places);
    let ready = keys.find_next(&systems);
    if let Some(ready) = ready.filter(|ready| ready.system.exists()) {
        // Such as after an update, which was built before it got into the profile.
        let result = json!({"snapshot": ready.snapshot});
        return Ok(service.jobs.done("build", "Ready to activate", result));
    }
    let text = match differences.as_slice() {
        [] => "Building your system".to_owned(),
        [one] => format!("Building: {}", one.text),
        [one, more @ ..] => format!("Building: {} and {} more", one.text, more.len()),
    };
    let (builder, its_keys) = (Arc::clone(service), keys.clone());
    let id = service
        .jobs
        .start(Order::new("build", text), |job| async move {
            let done = build_as(&builder, &job, its_keys, BuildFor::Profile).await;
            done.map(|(wanted, _)| json!({"snapshot": wanted.snapshot.id}))
        });
    service.builds.begins(&keys, &id, true);
    service.tell(News::Status);
    Ok(id)
}

/// Makes the system of the present profile ready, as a part of another job. Your changes shows it like any other build, and
/// if it fails, the reason stays there with **Retry** and **Undo**. Builds exactly what the profile and its lock file say,
/// because the owner may have reviewed that.
pub async fn build_present(
    service: &Arc<Service>,
    job: &Handle,
    reviewed: Option<&str>,
) -> Result<(Wanted, Prepared)> {
    let keys = service
        .apart(|service| present_keys(service, &*service.loaded()?))
        .await?;
    service.builds.begins(&keys, &job.id, false);
    service.tell(News::Status);
    build_as(service, job, keys, BuildFor::Chosen(reviewed)).await
}

enum BuildFor<'a> {
    /// Replace a lock file for a different build first.
    Profile,
    /// A source selected in the review. Some(id) waits for a separate Activate.
    Chosen(Option<&'a str>),
}

/// Freezes the profile and makes its system ready, and notes how that ended.
async fn build_as(
    service: &Arc<Service>,
    job: &Handle,
    mut keys: Keys,
    purpose: BuildFor<'_>,
) -> Result<(Wanted, Prepared)> {
    let work = async {
        if matches!(purpose, BuildFor::Profile) && others::updates::pin_build(service, job).await? {
            keys = service
                .apart(|service| present_keys(service, &*service.loaded()?))
                .await?;
            service.builds.is_about(&keys, &job.id);
            service.tell(News::Status);
        }
        let wanted = job
            .unless_cancelled(service.apart(|service| wanted(service)))
            .await?;
        if let BuildFor::Chosen(Some(id)) = purpose
            && wanted.snapshot.id != id
        {
            return Err(Failure::new(
                "changed",
                "The source or profile changed since the review. Check the source again.",
            ));
        }
        let prepared = build_now(service, job, &wanted).await?;
        if let BuildFor::Chosen(Some(_)) = purpose {
            let snapshot = wanted.snapshot.id.clone();
            let key = wanted
                .keys
                .of_system(Path::new(&prepared.system))
                .to_owned();
            service
                .apart(move |service| {
                    remember(&service.places, |systems| {
                        for (known, ready) in systems {
                            ready.source_change = *known == key && ready.snapshot == snapshot;
                        }
                    })
                })
                .await?;
        }
        Ok((wanted, prepared))
    };
    let done: Result<(Wanted, Prepared)> = work.await;
    service.builds.ended(&keys, &job.id, done.as_ref().err());
    service.tell(News::Status);
    // The next system may want its apps as well.
    service.apps.matter.notify_one();
    done.map_err(|failure| Failure {
        text: split(&failure.text).0,
        ..failure
    })
}

/// The sentence for the owner, and what Nix said.
pub(crate) fn split(text: &str) -> (String, Option<String>) {
    match text.split_once("\n\n") {
        Some((sentence, log)) => (sentence.to_owned(), Some(log.to_owned())),
        None => (text.to_owned(), None),
    }
}

/// Makes the system of a frozen profile ready.
pub async fn build_now(service: &Arc<Service>, job: &Handle, wanted: &Wanted) -> Result<Prepared> {
    // Selecting a folder in Doma Update and rebuilding that profile
    // need the same guarded programs and initial apps as Update. A disabled
    // server may still reuse an identical, locally installed set of inputs.
    let snapshot = &wanted.snapshot;
    if folder::uses_server(
        snapshot.build_folder.is_some(),
        &snapshot.folder,
        snapshot.setup.build_server.as_ref(),
    )
    .await?
    {
        return Ok(install_folder(service, job, wanted).await?.0);
    }
    build_without_server(service, job, wanted).await
}

async fn build_without_server(
    service: &Arc<Service>,
    job: &Handle,
    wanted: &Wanted,
) -> Result<Prepared> {
    let prepared = job
        .unless_cancelled(prepare(service, job, &wanted.snapshot, &wanted.machine))
        .await?;
    remember_ready(service, wanted, prepared).await
}

async fn remember_ready(
    service: &Arc<Service>,
    wanted: &Wanted,
    prepared: Prepared,
) -> Result<Prepared> {
    let (ready, keys) = (Ready::of(&prepared), wanted.keys.clone());
    service
        .apart(move |service| note(&service.places, &keys, ready))
        .await?;
    Ok(prepared)
}

/// Notes a system that is ready.
fn note(places: &Places, keys: &Keys, ready: Ready) -> Result<()> {
    remember(places, |systems| {
        systems.insert(keys.of_system(&ready.system).to_owned(), ready);
    })
}

/// Doma 0.2.1 only knew systems with all apps in them, and has noted the first one that leaves them out like that. From now on, the
/// running system is found whatever apps the profile has.
fn adopt(service: &Service) -> Result<()> {
    let places = &service.places;
    let system = places.system.canonicalize();
    let systems = systems(places);
    let mut its = systems
        .iter()
        .filter(|(_, ready)| system.as_ref().is_ok_and(|system| ready.system == *system));
    let (Some((key, ready)), None) = (its.next(), its.next()) else {
        return Ok(());
    };
    if sets::maker(&ready.system).is_none() {
        return Ok(());
    }
    let frozen = Snapshot::open(&places.snapshots(), &ready.snapshot)?;
    let machine = machine(places, &*service.loaded()?);
    let keys = keys(places, &frozen.folder, &frozen.setup, &machine)?;
    match keys.inside == *key {
        true => note(places, &keys, ready.clone()),
        false => Ok(()),
    }
}

/// Makes a system ready that was built earlier, with the snapshot that it was built from. A new one would lead to another
/// system, although nothing in it differs.
pub async fn once_more(
    service: &Arc<Service>,
    job: &Handle,
    ready: &Ready,
    machine: &Machine,
) -> Result<Prepared> {
    let id = ready.snapshot.clone();
    let snapshot = service
        .apart(move |service| Ok(Snapshot::open(&service.places.snapshots(), &id)?))
        .await?;
    job.unless_cancelled(prepare(service, job, &snapshot, machine))
        .await
}

fn no_helper() -> Failure {
    Failure::unavailable(
        "Doma's activation helper isn't on this computer, so nothing can be built or activated here.",
    )
}

/// Notes that the system of a snapshot is ready, if it is the one that the present profile leads to. The profile can have other
/// apps by now.
pub fn is_ready(service: &Service, snapshot: &str, prepared: &Prepared) -> Result<()> {
    let places = &service.places;
    let loaded = service.loaded()?;
    let present = present_keys(service, &loaded)?;
    let frozen = Snapshot::open(&places.snapshots(), snapshot)?;
    let machine = machine(places, &loaded);
    let its = keys(places, &frozen.folder, &frozen.setup, &machine)?;
    let system = Path::new(&prepared.system);
    if its.of_system(system) == present.of_system(system) {
        note(places, &present, Ready::of(prepared))?;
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
    prepare_using(service, job, snapshot, machine, None).await
}

async fn prepare_using(
    service: &Arc<Service>,
    job: &Handle,
    snapshot: &Snapshot,
    machine: &Machine,
    builder: Option<doma_build_server::folder::Builder>,
) -> Result<Prepared> {
    if service.helper(doma_bus::ACTIVATION).await?.is_none() {
        return Err(no_helper());
    }
    let own = zbus::Connection::system().await?;
    let helper = ActivationProxy::new(&own).await?;
    let server = builder.is_some();
    let (folder, hardware, passwords, sent) = {
        let (place, text) = (snapshot.folder.clone(), machine.to_json()?);
        service
            .apart(move |service| {
                let folder = File::open(&place).map_err(Failure::io(&place))?;
                let hardware = to_hand_over("hardware.json", &text)?;
                let passwords = stored_passwords(&service.places)?;
                let sent = match &passwords {
                    Some(passwords) => Some(to_hand_over("secrets.json", &passwords.to_json()?)?),
                    None if server => Some(to_hand_over(
                        "secrets.json",
                        &Passwords::default().to_json()?,
                    )?),
                    None => None,
                };
                Ok((folder, hardware, passwords, sent))
            })
            .await?
    };
    let mut id = prepared_id_with(&snapshot.id, machine, passwords.as_ref())?;
    if server {
        id = doma_activation_helper::helper::folder_id(&id);
    }
    let mut progress = helper.receive_preparing().await?;
    let work = async {
        let (folder, hardware) = (folder.as_fd(), hardware.as_fd());
        if let Some(builder) = builder {
            let sent = sent
                .as_ref()
                .ok_or_else(|| Failure::failed("The password file is missing."))?;
            return folder::prepare(&helper, folder, hardware, sent.as_fd(), snapshot, builder)
                .await;
        }
        Ok::<_, Failure>(match &sent {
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
        }?)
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
    if prepared.snapshot != snapshot.id || (server && prepared.id != id) {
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
    let own = places.active().join("hosts").join(this_computer(places));
    if !places.active().join("secrets").is_dir() && !own.join("secrets").is_dir() {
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

/// What a switch leads to.
pub struct Next<'a> {
    pub prepared: &'a Prepared,
    /// The generation that has this system already. Then nobody has prepared it.
    pub again: Option<Generation>,
    /// What runs then.
    pub running: Running,
    /// The set of apps that goes with it. `None`: the one that is there.
    pub set: Option<&'a Set>,
    /// All apps of the profile, if they came together with this system, as on a visit. With a restart, they wait as well.
    pub with_apps: Option<Vec<String>>,
}

/// Switches to a system that is ready, at once or with the next restart. Its apps follow at once, or before anybody signs in
/// after the restart.
pub async fn switch(service: &Arc<Service>, next: Next<'_>) -> Result<Switched> {
    let Next {
        prepared,
        again,
        running,
        set,
        with_apps,
    } = next;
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
    // An app that is on its way has to wait, or it would be made for the system from before.
    let turn = apps::turn(service).await;
    match &again {
        Some(again) => helper.switch_again(again.number, when).await?,
        None => helper.switch(&prepared.id, when).await?,
    }
    if !prepared.needs_restart
        && let Err(failure) = apps::take(service, set).await
    {
        // The system is there. Its apps are as well, and only the link is missing.
        tracing::warn!("The apps don't belong to the new system yet: {failure}");
    }
    drop(turn);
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
    let waits = prepared.needs_restart;
    let system = PathBuf::from(&prepared.system);
    service
        .apart(move |service| {
            if let Some(again) = &again
                && let Err(failure) = note_before(service, again, true)
            {
                tracing::warn!("The system from before isn't noted: {failure}");
            }
            remember(&service.places, |systems| {
                starts_next(systems, waits.then_some(&*system), with_apps.as_ref());
            })?;
            if !waits {
                running.write(&service.places)?;
            }
            Ok(())
        })
        .await?;
    if !prepared.needs_restart {
        service.switched.notify_one();
        service.printers.changed.notify_one();
    }
    service.names_matter.notify_one();
    service.tell(News::Status);
    service.apps.matter.notify_one();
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
        .apart(|service| remember(&service.places, |systems| starts_next(systems, None, None)))
        .await?;
    service.apps.matter.notify_one();
    Ok(())
}

/// Notes that a system starts next which ran here before, because of a Return. `leads_there` says whether the present profile
/// leads to it. If not, something wasn't active when the visit began.
pub fn waits_again(service: &Service, before: &Generation, leads_there: bool) -> Result<()> {
    let places = &service.places;
    let system = Path::new(&before.system);
    let is_known =
        |(key, ready): (&String, &Ready)| ready.system == system && !key.starts_with(BY_NUMBER);
    // It can be from the installer, which notes nothing here.
    if !systems(places).iter().any(is_known) {
        note_before(service, before, leads_there)?;
    }
    let apps = &service.loaded()?.setup.software.apps;
    remember(places, |systems| {
        starts_next(systems, Some(system), Some(apps));
    })
}

/// Notes a system that ran here before, and that came together with the present profile.
fn note_before(service: &Service, before: &Generation, leads_there: bool) -> Result<()> {
    let system = Path::new(&before.system);
    let keys = present_keys(service, &*service.loaded()?)?;
    let key = keys.of_system(system);
    remember(&service.places, |systems| {
        if systems.get(key).is_some_and(|ready| ready.system == system) {
            return;
        }
        let key = match leads_there {
            true => format!("{BY_SETTINGS}{key}"),
            false => format!("{BY_NUMBER}{}", before.number),
        };
        let ready = Ready::from_before(system.to_owned(), before.snapshot.clone());
        systems.insert(key, ready);
    })
}

/// Only one system starts next. `None` is the running one. It can be there under several keys.
fn starts_next(systems: &mut Systems, next: Option<&Path>, with_apps: Option<&Vec<String>>) {
    for ready in systems.values_mut() {
        ready.source_change = false;
        let is_it = next == Some(&*ready.system);
        ready.waits_since = is_it.then(boot);
        ready.with_apps = with_apps.filter(|_| is_it).cloned();
    }
}

/// All apps of the profile when a visit, a Return or **Restore** has brought a system that waits for a restart.
/// `None` if there is none.
pub fn apps_that_wait(places: &Places) -> Option<Vec<String>> {
    let mut systems = systems(places).into_values().filter(Ready::waits);
    systems.find_map(|ready| ready.with_apps)
}

/// The systems that may run next: the one that is ready for the present profile, and the one that waits for a restart.
pub fn still_to_come(service: &Service, loaded: &Loaded) -> Result<Vec<PathBuf>> {
    let keys = present_keys(service, loaded)?;
    let systems = systems(&service.places);
    let ready = keys.find(&systems).map(|(_, ready)| ready);
    let waiting = systems.values().filter(|ready| ready.waits());
    let next = ready.into_iter().chain(waiting);
    Ok(next.map(|ready| ready.system.clone()).collect())
}

/// Whether another system starts next than the one that runs.
pub fn one_waits(places: &Places) -> bool {
    systems(places).values().any(Ready::waits)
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
    if let Err(failure) = service.apart(|service| adopt(service)).await {
        tracing::info!("Nobody knows from what the running system was built: {failure}");
    }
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
async fn take_back_what_waits(service: &Arc<Service>, last: Option<Keys>) -> Result<Option<Keys>> {
    let (keys, taken_back) = service
        .apart(move |service| {
            let Now::Good(loaded) = service.now() else {
                return Ok((last, false));
            };
            if !one_waits(&service.places) {
                return Ok((None, false));
            }
            let keys = present_keys(service, &loaded)?;
            let changed = last.is_some_and(|last| !last.is_same(&keys, &service.places));
            let taken_back = changed
                && service.visiting()?.is_none()
                && not_active(&service.places, &loaded)?.is_empty();
            Ok((Some(keys), taken_back))
        })
        .await?;
    if taken_back && let Some(running) = running_generation(service).await? {
        stay_with(service, running.number).await?;
        service.tell(News::Status);
    }
    Ok(keys)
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
                let systems = systems(places);
                if !systems.values().any(|ready| ready.snapshot == id) {
                    return Err(Failure::refused(
                        "This version isn't built yet. Build it first, and then activate it.",
                    ));
                }
                let loaded = service.loaded()?;
                let machine = machine(places, &loaded);
                let frozen = Snapshot::open(&places.snapshots(), &id)?;
                let present = present_keys(service, &loaded)?;
                let present = present.find(&systems).map(|(_, ready)| ready);
                let is_wanted = present.is_some_and(|ready| ready.snapshot == id);
                // The settings of the session may have moved on since the build. If anything else has, this is an older
                // state of the profile, and Your changes shows the difference.
                let running = Running {
                    setup: match is_wanted {
                        true => loaded.setup.clone(),
                        false => frozen.setup.clone(),
                    },
                    lock: std::fs::read(frozen.folder.join("flake.lock"))
                        .ok()
                        .map(|lock| hash(&lock)),
                    hardware: Some(machine.hardware.clone()),
                    from_folder: frozen.manifest()?.build == doma_snapshot::Build::Folder,
                    needs: None,
                };
                let changes = between(&Running::read(places, &loaded)?, &running);
                Ok(Step {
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
            // The apps are those of today, also if the system is from last week.
            let apps = service.loaded()?.setup.software.apps.clone();
            let system = Path::new(&prepared.system);
            let set = apps::for_system(&service, &job, system, &apps, Exactly::WhatIsThere);
            let set = set.await?;
            job.keeps_going(
                "Doma is switching to the new version, and that can't be stopped halfway.",
            )?;
            job.say("Switching to the new version", None);
            let next = Next {
                prepared: &prepared,
                again: None,
                running,
                set: set.as_ref(),
                with_apps: None,
            };
            let switched = switch(&service, next).await?;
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
    let mut waiting = not_active(places, loaded)?;
    waiting.extend(apps::not_active(places, loaded));
    waiting.extend(crate::flathub::not_active(service, loaded));
    waiting.extend(crate::file_apps::not_active(service, loaded));
    if !waiting.iter().any(|difference| difference.key == key) {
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
    if let Some(id) = key.strip_prefix("software.flathub.") {
        return Ok(Back::Changes(vec![crate::flathub::back(service, id)]));
    }
    if let Some(app) = key.strip_prefix("software.files.") {
        return Ok(Back::Changes(vec![crate::file_apps::back(service, app)?]));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// What is ready by an older Doma stays ready, and an app that needs no build changes nothing about it.
    #[test]
    fn a_system_has_two_keys_and_one_is_that_of_older_versions() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let places = Places {
            home: at("home"),
            profile: at("profile"),
            state: at("state"),
            system: at("system"),
            about: at("system.json"),
            greeter: at("greeter"),
            firefox: None,
            programs: at("bin"),
            apps: at("apps"),
            profiles: at("profiles"),
            firmware: at("efivars"),
        };
        std::fs::create_dir(at("profile")).unwrap();
        std::fs::write(at("profile/flake.lock"), "{}").unwrap();
        let machine = Machine {
            computer: "desktop".into(),
            hardware: Hardware::default(),
        };
        let keys = |apps: &[&str]| {
            let setup =
                json!({"schema": 1, "name": "A", "build": "1.0", "software": {"apps": apps}});
            let setup: Setup = serde_json::from_value(setup).unwrap();
            keys(&places, &places.active(), &setup, &machine).unwrap()
        };
        let one = keys(&["steam", "krita"]);
        // As Doma 0.2.1 put it together, with the apps where the names of the settings have them.
        let setup: Setup =
            serde_json::from_value(json!({"schema": 1, "name": "A", "build": "1.0"})).unwrap();
        let all = serde_json::to_value(setup).unwrap();
        let mut parts = BTreeMap::new();
        for entry in &Schema::current().profile {
            let mut names = entry.key.split('.');
            let value = names.try_fold(&all, |value, name| value.get(name));
            if let Some(value) = value.filter(|_| entry.activation >= Activation::Rebuild) {
                parts.insert(entry.key.clone(), value.clone());
            }
        }
        parts.insert("software.apps".into(), json!(["steam", "krita"]));
        let machine: Value = serde_json::from_slice(&machine.to_json().unwrap()).unwrap();
        let older = format!(
            r#"{{"setup":{},"files":{{}},"lock":"{}","local-build":null,"machine":{machine}}}"#,
            json!(parts),
            hash(b"{}"),
        );
        assert_eq!(one.inside, hash(older.as_bytes()));

        let other = keys(&["steam", "blender", "krita"]);
        assert_ne!(one.inside, other.inside);
        assert_eq!(one.apart, other.apart);
        assert_ne!(one.apart, keys(&["krita"]).apart);
        // Without any, a system that has its apps in it isn't one that leaves them out.
        let none = keys(&[]);
        assert_ne!(none.inside, none.apart);
    }
}
