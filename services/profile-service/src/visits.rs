//! History: the timeline, and going to another version and back (docs/ARCHITECTURE.md, "Going back and forth").
//!
//! A visit moves the profile, the system and the apps together. The system and the apps are made ready first, while nothing has
//! changed yet. If switching to them fails, the profile goes back as well.

use crate::apps::{self, Exactly};
use crate::builds::{
    self, Keys, Next, Running, Switched, Systems, Wanted, build_now, machine, present_keys,
    running_generation, switch,
};
use crate::caller::Caller;
use crate::changes::gather;
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::notes::Notes;
use crate::places::Places;
use crate::service::{Loaded, News, Now, Service, Writer};
use crate::sets::{self, Set};
use doma_activation_helper::machine::{
    Differs, compare as compare_systems, needs_restart as needs_restart_because,
};
use doma_bus::ActivationProxy;
use doma_bus::types::{Generation, Prepared, Reach, Version, Visit};
use doma_profile::Profile;
use doma_snapshot::Snapshot;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};

/// For how many versions of the timeline somebody looks whether their system and their apps are still on the disk. Working that out
/// means putting the version together with what is here today, which takes a moment for each.
pub const LOOKED_AT: usize = 60;
/// For so many of them, the timeline waits. The rest follows.
const AT_ONCE: usize = 8;

pub(crate) const HALFWAY: &str =
    "Doma is going to the other version, and that can't be stopped halfway.";

/// What a version leads to here. What isn't a part of a version, such as the keyboard, is that of today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leads {
    pub keys: Keys,
    /// All apps of this computer.
    pub apps: Vec<String>,
}

/// What versions lead to, by the version and by the present system's key. `None` for one that can't be used here.
#[derive(Default)]
pub struct Known(Mutex<HashMap<(String, String), Option<Leads>>>);

// The timeline.

pub fn versions(service: &Arc<Service>, limit: u32) -> Result<Vec<Version>> {
    let mut versions = service.repository()?.versions(limit)?;
    let Now::Good(loaded) = service.now() else {
        return Ok(versions);
    };
    let present = Present::of(service, &loaded)?;
    if present.systems.is_empty() && apps::needs(&service.places).is_none() {
        // No other version was ever built here.
        return Ok(versions);
    }
    let to_build = versions
        .iter_mut()
        .filter(|version| version.reach == Reach::Build);
    let mut left = Vec::new();
    for (number, version) in to_build.take(LOOKED_AT).enumerate() {
        let leads = match service.known_systems.get(&version.id, &present.keys) {
            Some(leads) => leads,
            None if number < AT_ONCE => find_out(service, &version.id, &present.keys),
            None => {
                left.push(version.id.clone());
                continue;
            }
        };
        if let Some(leads) = leads {
            version.reach = present.reach(&service.places, &version.id, &leads);
        }
    }
    if !left.is_empty() {
        let service = Arc::clone(service);
        std::thread::spawn(move || {
            let mut found = left
                .iter()
                .filter_map(|id| Some((id, find_out(&service, id, &present.keys)?)));
            // Whoever shows the timeline then asks for it again. Looks through all of them in any case.
            let news = found.by_ref().fold(false, |news, (id, leads)| {
                news | (present.reach(&service.places, id, &leads) != Reach::Build)
            });
            if news {
                service.tell(News::Status);
            }
        });
    }
    Ok(versions)
}

impl Known {
    fn get(&self, version: &str, present: &Keys) -> Option<Option<Leads>> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known
            .get(&(version.to_owned(), present.apart.clone()))
            .cloned()
    }
}

/// The same as [`find_out`], if nobody has done it yet.
pub fn leads_of(service: &Service, version: &str, present: &Keys) -> Option<Leads> {
    let known = service.known_systems.get(version, present);
    known.unwrap_or_else(|| find_out(service, version, present))
}

/// What a version leads to here. `None` if it can't be used here. Going there says why.
fn find_out(service: &Service, version: &str, present: &Keys) -> Option<Leads> {
    let leads = lay_out(service, version).ok().map(|laid| laid.leads());
    let mut known = service
        .known_systems
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    known.insert((version.to_owned(), present.apart.clone()), leads.clone());
    leads
}

/// Everything that is on the disk by now, and what the present profile leads to.
struct Present {
    keys: Keys,
    /// The running system is the one that the present profile leads to.
    is_active: bool,
    systems: Systems,
    notes: Notes,
}

impl Present {
    fn of(service: &Service, loaded: &Loaded) -> Result<Present> {
        Ok(Present {
            keys: present_keys(service, loaded)?,
            is_active: builds::not_active(&service.places, loaded)?.is_empty(),
            systems: builds::systems(&service.places),
            notes: Notes::read(&service.places),
        })
    }

    /// The system that is ready for a version, if it isn't the running one.
    fn ready(&self, places: &Places, version: &str, leads: &Leads) -> Option<builds::Ready> {
        let built = leads.keys.find(&self.systems).map(|(_, ready)| ready);
        // Most of them are the same, and then there is nothing to read.
        let is_right = |system: &&PathBuf| {
            built.is_none_or(|built| built.system != **system)
                && builds::is_made_for(places, system, &leads.keys)
        };
        match self
            .notes
            .of(version)
            .map(|note| &note.system)
            .filter(is_right)
        {
            Some(system) => Some(builds::Ready::from_before(system.clone(), None)),
            None => built.cloned(),
        }
    }

    /// How far away a version is, if both its system and its apps are there.
    fn reach(&self, places: &Places, version: &str, leads: &Leads) -> Reach {
        // The running one may have been built elsewhere, as by the installer.
        let (system, reach) = if self.is_active && self.keys.is_same(&leads.keys, places) {
            (places.system.clone(), Reach::RightAway)
        } else if let Some(ready) = self.ready(places, version, leads) {
            let reach = reach(places, &ready);
            (ready.system, reach)
        } else {
            return Reach::Build;
        };
        let system = &system;
        // One without a maker has its apps in it.
        let has_apps = sets::maker(system).is_none_or(|maker| {
            sets::known(places, &maker, &leads.apps).is_some()
                || sets::present(places).is_some_and(|set| {
                    let needs = sets::needs(system);
                    let mut apps = leads.apps.iter().filter(|app| !needs.has(app));
                    let count = apps.clone().count();
                    set.is_of(places, &maker)
                        && set.apps.len() == count
                        && apps.all(|app| set.apps.contains(app))
                })
        });
        match has_apps {
            true => reach,
            false => Reach::Build,
        }
    }
}

/// How far away a system is that was built once.
fn reach(places: &Places, ready: &builds::Ready) -> Reach {
    // On a virtual screen, no system is ever on a disk.
    if !places.recorded("setup.json").exists() {
        return match ready.needs_restart {
            true => Reach::Restart,
            false => Reach::RightAway,
        };
    }
    if !ready.system.exists() {
        return Reach::Build;
    }
    match needs_restart(places, &ready.system) {
        true => Reach::Restart,
        false => Reach::RightAway,
    }
}

/// Whether the kernel, drivers or another core part differ from the running ones.
fn needs_restart(places: &Places, system: &Path) -> bool {
    let here = builds::on_the_disk(places);
    // If nobody can tell, a restart is the way that always works.
    compare_systems(&here, system).map_or(true, |reasons| !reasons.is_empty())
}

/// Whether a system has the part of Doma Keys that programs ask, for example with `ssh`.
fn has_doma_keys(system: &Path) -> bool {
    system
        .join("etc/systemd/system/doma-keys-ssh.socket")
        .symlink_metadata()
        .is_ok()
}

/// What going to a version would change here.
pub fn compare(service: &Service, version: &str) -> Result<Visit> {
    let writer = service.write()?;
    if let Now::Good(loaded) = service.now() {
        gather(&writer, &loaded)?;
    }
    let mut visit = service.repository()?.compare(version)?;
    if visit.version.reach == Reach::Build
        && let Now::Good(loaded) = service.now()
        && let Ok(laid) = lay_out(service, version)
    {
        let present = Present::of(service, &loaded)?;
        let leads = laid.leads();
        let (places, id) = (&service.places, visit.version.id.clone());
        visit.version.reach = present.reach(places, &id, &leads);
        // Nobody knows it of one that isn't on the disk any more, unless the setup says so.
        let ready = present.ready(places, &id, &leads);
        let is_off = !laid.loaded.setup.security.doma_keys;
        visit.leaves_doma_keys = has_doma_keys(&places.system)
            && (is_off
                || ready
                    .is_some_and(|ready| ready.system.exists() && !has_doma_keys(&ready.system)));
        if visit.version.reach == Reach::Restart
            && let Some(ready) = present.ready(places, &id, &leads)
        {
            let reasons = builds::why_restart(places, &ready).unwrap_or_default();
            visit.restart = Some(needs_restart_because(&reasons, Differs::Different));
        }
    }
    Ok(visit)
}

/// The TOML of a version compared with the one before it.
pub fn diff_of(service: &Service, version: &str) -> Result<String> {
    let folder = &service.places.profile;
    let unknown = || Failure::not_found(format!("There is no version {}.", version.escape_debug()));
    let fine = (4..=64).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_hexdigit());
    if !fine || !folder.join(".git").exists() {
        return Err(unknown());
    }
    let commit = resolve(service, version)?.ok_or_else(unknown)?;
    let options = [
        "-p",
        "-r",
        "--no-commit-id",
        "--no-ext-diff",
        "--no-textconv",
        "--full-index",
    ];
    let mut call = git(service);
    call.arg("diff-tree").args(options);
    match resolve(service, &format!("{commit}^1"))? {
        Some(before) => call.args(["--end-of-options", &before, &commit]),
        // The first version of all.
        None => call.args(["--root", "--end-of-options", &commit]),
    };
    let active = doma_profile::local_profile(folder, &service.places.local())?;
    if active != *folder {
        call.arg("--")
            .arg(service.repository()?.setup_prefix(&commit)?);
    }
    let output = call.output().map_err(Failure::io("git"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(Failure::failed(format!(
            "Doma couldn't compare this version. Git says: {}",
            said.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn resolve(service: &Service, name: &str) -> Result<Option<String>> {
    let output = git(service)
        .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
        .arg(format!("{name}^{{commit}}"))
        .output()
        .map_err(Failure::io("git"))?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok((output.status.success() && !id.is_empty()).then_some(id))
}

/// Git without anybody's settings or programs, as in `doma_history`.
fn git(service: &Service) -> Command {
    let mut git = Command::new("git");
    git.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", "/nonexistent")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .arg("--git-dir")
        .arg(service.places.profile.join(".git"));
    git
}

// Going there.

/// A version put together with what stays as it is today, in a folder of its own.
struct LaidOut {
    _folder: tempfile::TempDir,
    loaded: Loaded,
    keys: Keys,
}

impl LaidOut {
    fn leads(&self) -> Leads {
        Leads {
            keys: self.keys.clone(),
            apps: self.loaded.setup.software.apps.clone(),
        }
    }
}

fn lay_out(service: &Service, version: &str) -> Result<LaidOut> {
    let places = &service.places;
    let place = places.state.join("visits");
    places.own()?.make("visits")?;
    let folder = tempfile::tempdir_in(&place).map_err(Failure::io(&place))?;
    let path = if let Some((_, name)) = doma_profile::host_of(&places.active()) {
        let path = doma_profile::host_folder(folder.path(), name)?;
        std::fs::create_dir_all(&path).map_err(Failure::io(&path))?;
        path
    } else {
        folder.path().to_owned()
    };
    service.repository()?.lay_out(version, &path)?;
    let profile = Profile::load(&path, None)?;
    let loaded = Loaded::of(places, profile)?;
    let keys = builds::keys(places, &path, &loaded.setup, &machine(places, &loaded))?;
    Ok(LaidOut {
        _folder: folder,
        loaded,
        keys,
    })
}

/// `visit.json`: the system that ran when the visit began, and the set of apps that counted. **Return** leads there, whatever
/// wasn't active then.
///
/// The visited version can have an older Doma, and that one reads this file. An older one refuses a setup with a setting that
/// it doesn't know. So `running` has as much as every version understands, and that is enough to find the way back.
/// `running-here` has everything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Origin {
    pub generation: Option<u64>,
    pub system: Option<PathBuf>,
    pub running: Running,
    /// The set behind the link.
    #[serde(default)]
    pub set: Option<PathBuf>,
    /// The system that the visit leads to. It may still wait for a restart.
    #[serde(default)]
    pub to: Option<PathBuf>,
    /// The version that has this system. Doma 0.2.1 goes on to another one and changes nothing in here.
    #[serde(default)]
    pub visited: Option<String>,
    /// What a newer Doma has written.
    #[serde(flatten)]
    pub more: Map<String, Value>,
}

impl Origin {
    fn path(places: &Places) -> PathBuf {
        places.state.join("visit.json")
    }

    pub fn read(places: &Places) -> Option<Origin> {
        let text = places.read_own(&Origin::path(places)).ok()?;
        Origin::of(&text)
            .inspect_err(|error| tracing::warn!("Nobody knows where this visit began: {error}"))
            .ok()
    }

    fn of(text: &[u8]) -> serde_json::Result<Origin> {
        let mut file: Value = serde_json::from_slice(text)?;
        let here = file
            .as_object_mut()
            .and_then(|file| file.remove("running-here"));
        let mut origin: Origin = serde_json::from_value(file)?;
        // A newer Doma can have written it, too.
        if let Some(Ok(here)) = here.map(serde_json::from_value) {
            origin.running = here;
        }
        Ok(origin)
    }

    fn text(&self) -> serde_json::Result<Vec<u8>> {
        let mut file = serde_json::to_value(self)?;
        let here = file["running"].clone();
        let setup = &self.running.setup;
        file["running"]["setup"] =
            json!({"schema": setup.schema, "name": setup.name, "build": setup.build});
        file["running"]["hardware"] = Value::Null;
        file["running-here"] = here;
        serde_json::to_vec(&file)
    }

    /// The same for the version that the profile is at. If somebody has only written down where another one leads, nobody knows
    /// where this one does.
    pub fn of_visit(places: &Places, version: &str) -> Option<Origin> {
        let mut origin = Origin::read(places)?;
        if origin.visited.as_deref() != Some(version) {
            origin.to = None;
        }
        Some(origin)
    }

    pub fn write(&self, places: &Places) -> Result<()> {
        places.write_own(&Origin::path(places), &self.text()?)
    }

    pub fn forget(places: &Places) {
        let _ = std::fs::remove_file(Origin::path(places));
    }
}

/// Goes to a version, after the owner's click. Returns the job.
pub async fn visit(service: &Arc<Service>, caller: &Caller, version: &str) -> Result<String> {
    let id = version.to_owned();
    let visit = service.apart(move |service| compare(service, &id)).await?;
    let wants = format!(
        "go to the version \"{}\"",
        first_line(&visit.version.message)
    );
    caller
        .confirm(&service.places, &wants, visit.differences)
        .await?;
    has_room(service).await?;
    let id = visit.version.id.clone();
    let agreed = service.apart(move |service| crate::firefox::goes_to(service, &id));
    if let Err(failure) = agreed.await {
        tracing::info!("What this version opens in Firefox needs a question: {failure}");
    }
    let text = format!("Going to \"{}\"", first_line(&visit.version.message));
    let (traveller, id) = (Arc::clone(service), visit.version.id);
    Ok(service
        .jobs
        .start(Order::new("visit", text), |job| async move {
            let switched = go(&traveller, &job, &id, Fits::WithItsSettings).await;
            // The disk may have changed even if the end was a failure.
            traveller.tell(News::Status);
            switched.map(|switched| switched.result())
        }))
}

/// Ends with an error while Doma goes where the owner has sent it. What it does by itself after a choice before the start makes
/// room, because a window that was opened after that knows nothing about it.
pub async fn has_room(service: &Service) -> Result<()> {
    match service.jobs.has_room("visit").await {
        true => Ok(()),
        false => Err(Failure::new(
            "busy",
            "Doma is still going to another version. Wait until it is there.",
        )),
    }
}

pub fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or_default()
}

/// When the running system is the right one for a version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fits {
    /// It has the same settings, as the timeline says.
    WithItsSettings,
    /// It was also built with the Wi-Fi passwords and other files of today.
    WithItsFiles,
}

/// Goes there as a part of a job. The system and the apps are made ready first.
pub(crate) async fn go(
    service: &Arc<Service>,
    job: &Handle,
    version: &str,
    fits: Fits,
) -> Result<Switched> {
    // The profile can change while its system is built. Then the version has to be put together again.
    for _ in 0..3 {
        let id = version.to_owned();
        let laid = service.apart(move |service| {
            // The files in the home folder count as they are now, as with every look at the repository.
            let writer = service.write()?;
            if let Now::Good(loaded) = service.now() {
                gather(&writer, &loaded)?;
            }
            lay_out(service, &id)
        });
        let laid = Arc::new(job.unless_cancelled(laid).await?);
        let same = {
            let laid = Arc::clone(&laid);
            let same = service.apart(move |service| {
                let is_older = fits == Fits::WithItsFiles
                    && builds::has_other_files(&service.places, &laid.keys);
                Ok(!is_older && is_running(service, laid.loaded.profile.root(), &laid.loaded)?)
            });
            same.await?
        };
        let ready = match same {
            true => None,
            false => Some(match from_before(service, version, &laid).await? {
                Some((prepared, generation)) => (prepared, Some(generation)),
                None => (make_ready(service, job, &laid).await?, None),
            }),
        };
        let system = match &ready {
            Some((prepared, _)) => PathBuf::from(&prepared.system),
            None => service.places.system.clone(),
        };
        let apps = &laid.loaded.setup.software.apps;
        let set = apps::for_system(service, job, &system, apps, Exactly::These).await?;
        let origin = running_generation(service).await?;
        let running = origin.as_ref().map(|generation| generation.number);
        job.keeps_going(HALFWAY)?;
        let (id, there) = (version.to_owned(), Arc::clone(&laid));
        let before = service
            .apart(move |service| put_there(service, &id, &there, origin, &system))
            .await?;
        let Some(before) = before else {
            job.can_be_cancelled();
            continue;
        };
        let Some((prepared, again)) = ready else {
            if let Some(running) = running {
                builds::stay_with(service, running).await?;
            }
            let _turn = apps::turn(service).await;
            return match apps::take(service, set.as_ref()).await {
                Ok(()) => Ok(Switched::nothing()),
                Err(failure) => Err(go_there_again(service, before, failure).await),
            };
        };
        let running = {
            let laid = Arc::clone(&laid);
            let running = service.apart(move |service| {
                Ok(Running::of(
                    &service.places,
                    laid.loaded.profile.root(),
                    &laid.loaded,
                ))
            });
            running.await?
        };
        job.say("Switching to this version", None);
        let next = Next {
            prepared: &prepared,
            again,
            running,
            set: set.as_ref(),
            with_apps: Some(laid.loaded.setup.software.apps.clone()),
        };
        return match switch(service, next).await {
            Ok(switched) => Ok(switched),
            Err(failure) => Err(go_there_again(service, before, failure).await),
        };
    }
    Err(Failure::new(
        "keeps-changing",
        "Your profile keeps changing, so Doma can't go to another version. Try again when nothing writes to it.",
    ))
}

/// Looks for the system that the menu before the start would start for this version, so that both ways lead to the same one. `None` if
/// it is gone, doesn't have what is of today, or if the helper is that of an older Doma.
async fn from_before(
    service: &Arc<Service>,
    version: &str,
    laid: &Arc<LaidOut>,
) -> Result<Option<(Prepared, Generation)>> {
    let (id, laid) = (version.to_owned(), Arc::clone(laid));
    let find = service.apart(move |service| {
        let places = &service.places;
        let notes = Notes::read(places);
        let system = notes.of(&id).map(|note| note.system.clone());
        let system = system.filter(|system| builds::is_made_for(places, system, &laid.keys));
        Ok(system.map(|system| (needs_restart(places, &system), system)))
    });
    let (Some((needs_restart, system)), Some(bus)) =
        (find.await?, service.helper(doma_bus::ACTIVATION).await?)
    else {
        return Ok(None);
    };
    let helper = ActivationProxy::new(&bus).await?;
    let list: Vec<Generation> = serde_json::from_str(&helper.generations().await?)?;
    let is_it = |one: &Generation| Path::new(&one.system) == system;
    let Some(generation) = list.into_iter().find(is_it) else {
        return Ok(None);
    };
    // Nothing starts "never". Whoever knows the method refuses that, and does nothing.
    let asked = helper.switch_again(generation.number, "never").await;
    if !matches!(asked, Err(zbus::Error::MethodError(name, ..)) if name == "os.doma.Error.Refused")
    {
        return Ok(None);
    }
    let prepared = Prepared {
        id: String::new(),
        snapshot: generation.snapshot.clone().unwrap_or_default(),
        system: generation.system.clone(),
        needs_restart,
        restarts: Vec::new(),
        reasons: Vec::new(),
    };
    Ok(Some((prepared, generation)))
}

/// Makes the system of a version ready: the one that was built for it earlier, or else a new one.
async fn make_ready(service: &Arc<Service>, job: &Handle, laid: &Arc<LaidOut>) -> Result<Prepared> {
    let machine = machine(&service.places, &laid.loaded);
    let known = {
        let laid = Arc::clone(laid);
        let find = service.apart(move |service| {
            let places = &service.places;
            let systems = builds::systems(places);
            let known = laid.keys.find(&systems).map(|(_, ready)| ready.clone());
            // Without its snapshot, nobody could ask for it.
            let is_known = |ready: &builds::Ready| {
                ready.is_there(places)
                    && Snapshot::open(&places.snapshots(), &ready.snapshot).is_ok()
            };
            Ok(known.filter(is_known))
        });
        find.await?
    };
    if let Some(known) = known {
        return builds::once_more(service, job, &known, &machine).await;
    }
    let laid = Arc::clone(laid);
    let freeze = service.apart(move |service| {
        Ok(Wanted {
            keys: laid.keys.clone(),
            snapshot: builds::freeze(service, laid.loaded.profile.root(), &laid.loaded)?,
            machine,
        })
    });
    let frozen = freeze.await?;
    build_now(service, job, &frozen).await
}

/// After something went wrong: the profile goes back to where it was. Returns what went wrong.
async fn go_there_again(service: &Arc<Service>, before: Before, failure: Failure) -> Failure {
    let back = service.apart(move |service| take_back(service, before));
    if let Err(error) = back.await {
        tracing::error!("The profile can't go back: {error}");
    }
    failure
}

/// Whether the running system is the one that a profile leads to.
fn is_running(service: &Service, folder: &Path, loaded: &Loaded) -> Result<bool> {
    let places = &service.places;
    let running = {
        let present = service.loaded()?;
        Running::read(places, &present)?
    };
    let wanted = Running::of(places, folder, loaded);
    Ok(running.leads_to(&wanted))
}

/// Where the folder was before a step.
struct Before {
    visiting: Option<String>,
    /// Where that visit led to.
    to: Option<PathBuf>,
}

/// Puts a version into the profile folder. `system` is the one that is ready. `None` if the version would lead to another one
/// by now, or to other apps.
fn put_there(
    service: &Service,
    version: &str,
    laid: &LaidOut,
    generation: Option<Generation>,
    system: &Path,
) -> Result<Option<Before>> {
    let writer = service.write()?;
    let places = &service.places;
    if let Now::Good(loaded) = service.now() {
        gather(&writer, &loaded)?;
    }
    if lay_out(service, version)?.leads() != laid.leads() {
        return Ok(None);
    }
    let visiting = service.visiting()?.map(|version| version.id);
    let known = visiting
        .as_ref()
        .and_then(|visiting| Origin::of_visit(places, visiting));
    let before = known.clone();
    let was_going_to = known.as_ref().and_then(|origin| origin.to.clone());
    let to = Some(system.canonicalize().unwrap_or_else(|_| system.to_owned()));
    let visited = Some(version.to_owned());
    let origin = match known {
        Some(origin) => Some(Origin {
            to,
            visited,
            ..origin
        }),
        None if visiting.is_none() => Some(Origin {
            running: Running::read(places, &*service.loaded()?)?,
            system: generation
                .as_ref()
                .map(|generation| generation.system.clone().into()),
            generation: generation.map(|generation| generation.number),
            set: sets::present(places).map(|set| set.path),
            to,
            visited,
            more: Map::new(),
        }),
        // Somebody has lost it. Return goes back with the profile alone.
        None => None,
    };
    if let Some(origin) = origin {
        origin.write(places)?;
    }
    let arrived = service.repository()?.visit(version);
    moved(&writer);
    if let Err(failure) = arrived {
        // The start of the computer looks at where a visit leads, and this one has never begun.
        if let Some(before) = before {
            if let Err(failure) = before.write(places) {
                tracing::warn!("The next start may end this visit: {failure}");
            }
        } else if visiting.is_none() {
            Origin::forget(places);
        }
        return Err(failure.into());
    }
    if service.visiting()?.is_none() {
        // It led to where the visit began.
        Origin::forget(places);
    }
    Ok(Some(Before {
        visiting,
        to: was_going_to,
    }))
}

/// The files in the profile folder are others now.
fn moved(writer: &Writer) {
    writer.service.forget_visit();
    writer.reload();
    crate::firefox::look(writer);
    writer.service.tell(News::Status);
}

/// After a switch that failed: the profile goes back to where it was.
fn take_back(service: &Service, before: Before) -> Result<()> {
    let writer = service.write()?;
    let repository = service.repository()?;
    let back = match &before.visiting {
        Some(version) => repository.visit(version),
        None => repository.end_visit(),
    };
    moved(&writer);
    back?;
    let places = &service.places;
    if before.visiting.is_none() {
        Origin::forget(places);
    } else if let Some(origin) = Origin::read(places) {
        let (to, visited) = (before.to, before.visiting);
        Origin {
            to,
            visited,
            ..origin
        }
        .write(places)?;
    }
    Ok(())
}

/// Ends the visit: the profile goes back to where it began, uncommitted changes included, and so does the system.
/// Returns the job.
pub async fn end_visit(service: &Arc<Service>, caller: &Caller) -> Result<String> {
    let visiting = service.apart(|service| service.visiting()).await?;
    if visiting.is_none() {
        return Err(doma_history::Error::NotVisiting.into());
    }
    let wants = "return from an earlier version";
    caller.confirm(&service.places, wants, Vec::new()).await?;
    has_room(service).await?;
    let traveller = Arc::clone(service);
    let order = Order::new("visit", "Returning").keeps_going(HALFWAY);
    Ok(service.jobs.start(order, |job| async move {
        let switched = go_back(&traveller, &job).await;
        traveller.tell(News::Status);
        switched.map(|switched| switched.result())
    }))
}

async fn go_back(service: &Arc<Service>, job: &Handle) -> Result<Switched> {
    let (origin, present) = service
        .apart(|service| {
            let origin = Origin::read(&service.places);
            // An older Doma may return from a version whose profile it can't read.
            let present = service
                .loaded()
                .and_then(|loaded| Running::read(&service.places, &loaded));
            Ok((origin, present.ok()))
        })
        .await?;
    service
        .apart(|service| {
            let writer = service.write()?;
            if let Now::Good(loaded) = service.now() {
                gather(&writer, &loaded)?;
            }
            let arrived = service.repository()?.end_visit();
            moved(&writer);
            arrived?;
            Ok(())
        })
        .await?;
    let Some(origin) = origin else {
        return Ok(Switched::nothing());
    };
    let same = present.is_some_and(|present| present.leads_to(&origin.running));
    // Nothing in here keeps it from being cleared away, but whoever clears away looks into `visit.json`.
    let set = {
        let set = origin.set.clone();
        let find = service.apart(move |_| Ok(set.as_deref().and_then(Set::at)));
        find.await?
    };
    let turn = apps::turn(service).await;
    let switched = match (same, origin.generation) {
        // Without a helper, there is only one system.
        (_, None) => Switched::nothing(),
        (true, Some(running)) => {
            // The visited version may have needed a restart that never came. It mustn't start the next time.
            builds::stay_with(service, running).await?;
            Switched::nothing()
        }
        (false, Some(generation)) => {
            job.say("Switching back", None);
            back_to(service, generation, &origin).await?
        }
    };
    // With a restart, the apps wait as well. If the set is gone, whoever settles the apps makes it again.
    if !switched.needs_restart
        && let Err(failure) = apps::take(service, set.as_ref()).await
    {
        tracing::warn!("The apps are still those of the other version: {failure}");
    }
    drop(turn);
    service
        .apart(|service| {
            Origin::forget(&service.places);
            Ok(())
        })
        .await?;
    Ok(switched)
}

/// Switches to the generation that ran when the visit began.
async fn back_to(service: &Arc<Service>, generation: u64, origin: &Origin) -> Result<Switched> {
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Ok(Switched::nothing());
    };
    let helper = ActivationProxy::new(&bus).await?;
    let system = origin.system.clone();
    let needs_restart = service
        .apart(move |service| {
            let places = &service.places;
            let real = places.recorded("setup.json").exists();
            Ok(real && system.is_some_and(|system| needs_restart(places, &system)))
        })
        .await?;
    let when = if needs_restart { "next-boot" } else { "now" };
    helper.go_to(generation, when).await?;
    let running = origin.running.clone();
    if needs_restart {
        let list: Vec<Generation> = serde_json::from_str(&helper.generations().await?)?;
        let next = list.into_iter().find(|known| known.number == generation);
        let note = service.apart(move |service| {
            let Some(next) = next else { return Ok(()) };
            let places = &service.places;
            let present = Running::of(places, &places.active(), &*service.loaded()?);
            let its = Running {
                needs: sets::maker(Path::new(&next.system))
                    .map(|_| sets::needs(Path::new(&next.system))),
                ..running
            };
            builds::waits_again(service, &next, its.leads_to(&present))
        });
        note.await?;
    } else {
        service
            .apart(move |service| running.write(&service.places))
            .await?;
        service.switched.notify_one();
        service.printers.changed.notify_one();
    }
    Ok(Switched {
        generation: Some(generation),
        needs_restart,
    })
}

/// Makes the visited version the current one, as a new version on top. Returns it.
pub async fn keep_version(service: &Arc<Service>) -> Result<String> {
    has_room(service).await?;
    service.apart(|service| keep(service)).await
}

fn keep(service: &Service) -> Result<String> {
    let writer = service.write()?;
    if let Now::Good(loaded) = service.now() {
        gather(&writer, &loaded)?;
    }
    let version = service.repository()?.keep_version()?;
    service.names_matter.notify_one();
    Origin::forget(&service.places);
    moved(&writer);
    Ok(version)
}

/// What a version itself changed.
pub fn changes_in(service: &Service, version: &str) -> Result<Vec<doma_profile::Difference>> {
    Ok(service.repository()?.changes_in(version)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Doma 0.2.1 knows these settings, and refuses a setup with any other.
    const SINCE_EVER: [&str; 3] = ["schema", "name", "build"];

    #[test]
    fn an_older_doma_finds_the_way_back_too() {
        let setup = json!({"schema": 1, "name": "Studio", "build": "0.2.2", "software": {"apps": ["foot"]}});
        let origin = Origin {
            generation: Some(4),
            system: Some("/nix/store/newer".into()),
            running: Running {
                setup: serde_json::from_value(setup).unwrap(),
                lock: Some("abc".into()),
                hardware: None,
                from_folder: false,
                needs: None,
            },
            set: Some("/nix/store/apps".into()),
            to: None,
            visited: None,
            more: Map::new(),
        };
        let text = origin.text().unwrap();
        assert_eq!(Origin::of(&text).unwrap(), origin);
        let mut file: Value = serde_json::from_slice(&text).unwrap();
        let known = file["running"]["setup"].as_object().unwrap();
        assert!(known.keys().all(|key| SINCE_EVER.contains(&key.as_str())));
        // This Doma is the older one now.
        file["running-here"]["setup"]["from-the-future"] = json!(true);
        let read = Origin::of(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert_eq!(
            (read.generation, read.system),
            (origin.generation, origin.system)
        );
        assert_eq!(read.running.lock, origin.running.lock);
        // What 0.2.1 has written itself.
        file["running"]["setup"]["software"] = json!({"apps": ["foot"]});
        file.as_object_mut().unwrap().remove("running-here");
        let read = Origin::of(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert_eq!(read.running, origin.running);
    }
}
