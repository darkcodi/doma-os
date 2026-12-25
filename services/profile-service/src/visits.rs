//! History: the timeline, and going to another version and back (docs/ARCHITECTURE.md, "Going back and forth").
//!
//! A visit moves the profile and the system together. The system is made ready first, while nothing has changed yet. If
//! switching to it fails, the profile goes back as well.

use crate::builds::{self, Running, Switched, Wanted, build_now, machine, switch};
use crate::caller::Caller;
use crate::changes::gather;
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::places::{Places, write_whole};
use crate::service::{Loaded, News, Now, Service, Writer};
use doma_activation_helper::machine::compare as compare_systems;
use doma_bus::ActivationProxy;
use doma_bus::types::{Generation, Reach, Version, Visit};
use doma_profile::Profile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};

/// For how many versions of the timeline somebody looks whether their system is still on the disk. Working that out
/// means putting the version together with what is here today, which takes a moment for each.
const LOOKED_AT: usize = 60;
/// For so many of them, the timeline waits. The rest follows.
const AT_ONCE: usize = 8;

const HALFWAY: &str = "Doma is going to the other version, and that can't be stopped halfway.";

/// Which system a version leads to here, by the version and by the present system's key.
#[derive(Default)]
pub struct Known(Mutex<HashMap<(String, String), Option<String>>>);

// The timeline.

pub fn versions(service: &Arc<Service>, limit: u32) -> Result<Vec<Version>> {
    let mut versions = service.repository()?.versions(limit)?;
    let Now::Good(loaded) = service.now() else {
        return Ok(versions);
    };
    let present = present_key(service, &loaded)?;
    let mut systems = builds::systems(&service.places);
    systems.remove(&present);
    if systems.is_empty() {
        // No other version was ever built here.
        return Ok(versions);
    }
    let to_build = versions
        .iter_mut()
        .filter(|version| version.reach == Reach::Build);
    let mut left = Vec::new();
    for (number, version) in to_build.take(LOOKED_AT).enumerate() {
        let key = match service.known_systems.get(&version.id, &present) {
            Some(key) => key,
            None if number < AT_ONCE => find_out(service, &version.id, &present),
            None => {
                left.push(version.id.clone());
                continue;
            }
        };
        if let Some(ready) = key.and_then(|key| systems.get(&key)) {
            version.reach = reach(&service.places, ready);
        }
    }
    if !left.is_empty() {
        let service = Arc::clone(service);
        std::thread::spawn(move || {
            let mut found = left
                .iter()
                .filter_map(|id| find_out(&service, id, &present));
            // Whoever shows the timeline then asks for it again. Looks through all of them in any case.
            let news = found
                .by_ref()
                .fold(false, |news, key| news | systems.contains_key(&key));
            if news {
                service.tell(News::Status);
            }
        });
    }
    Ok(versions)
}

impl Known {
    fn get(&self, version: &str, present: &str) -> Option<Option<String>> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known
            .get(&(version.to_owned(), present.to_owned()))
            .cloned()
    }
}

/// Which system a version leads to here. `None` if it can't be used here. Going there says why.
fn find_out(service: &Service, version: &str, present: &str) -> Option<String> {
    let key = lay_out(service, version).ok().map(|laid| laid.key);
    let mut known = service
        .known_systems
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    known.insert((version.to_owned(), present.to_owned()), key.clone());
    key
}

fn present_key(service: &Service, loaded: &Loaded) -> Result<String> {
    let places = &service.places;
    builds::key(
        places,
        &places.profile,
        &loaded.setup,
        &machine(places, loaded),
    )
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
    let here = doma_activation_helper::places::Places {
        running: places.system.clone(),
        ..doma_activation_helper::places::Places::default()
    };
    // If nobody can tell, a restart is the way that always works.
    compare_systems(&here, system).map_or(true, |reasons| !reasons.is_empty())
}

/// What going to a version would change here.
pub fn compare(service: &Service, version: &str) -> Result<Visit> {
    let writer = service.write()?;
    if let Now::Good(loaded) = service.now() {
        gather(&writer, &loaded)?;
    }
    let mut visit = service.repository()?.compare(version)?;
    if visit.version.reach == Reach::Build
        && let Ok(laid) = lay_out(service, version)
        && let Some(ready) = builds::systems(&service.places).get(&laid.key)
    {
        visit.version.reach = reach(&service.places, ready);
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
    folder: tempfile::TempDir,
    loaded: Loaded,
    key: String,
}

fn lay_out(service: &Service, version: &str) -> Result<LaidOut> {
    let places = &service.places;
    let place = places.state.join("visits");
    std::fs::create_dir_all(&place).map_err(Failure::io(&place))?;
    let folder = tempfile::tempdir_in(&place).map_err(Failure::io(&place))?;
    service.repository()?.lay_out(version, folder.path())?;
    let profile = Profile::load(folder.path(), None)?;
    let loaded = Loaded::of(places, profile)?;
    let key = builds::key(
        places,
        folder.path(),
        &loaded.setup,
        &machine(places, &loaded),
    )?;
    Ok(LaidOut {
        folder,
        loaded,
        key,
    })
}

/// `visit.json`: the system that ran when the visit began. **Return** leads there, whatever wasn't active then.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Origin {
    generation: Option<u64>,
    system: Option<PathBuf>,
    running: Running,
}

impl Origin {
    fn path(places: &Places) -> PathBuf {
        places.state.join("visit.json")
    }

    fn read(places: &Places) -> Option<Origin> {
        let text = std::fs::read(Origin::path(places)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    fn forget(places: &Places) {
        let _ = std::fs::remove_file(Origin::path(places));
    }
}

/// The system that runs now.
async fn running_generation(service: &Arc<Service>) -> Result<Option<Generation>> {
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Ok(None);
    };
    let list = ActivationProxy::new(&bus).await?.generations().await?;
    let list: Vec<Generation> = serde_json::from_str(&list)?;
    Ok(list.into_iter().find(|generation| generation.current))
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
    if service.jobs.is_running("visit") {
        return Err(busy());
    }
    let text = format!("Going to \"{}\"", first_line(&visit.version.message));
    let (traveller, id) = (Arc::clone(service), visit.version.id);
    Ok(service
        .jobs
        .start(Order::new("visit", text), |job| async move {
            let switched = go(&traveller, &job, &id).await;
            // The disk may have changed even if the end was a failure.
            traveller.tell(News::Status);
            switched.map(|switched| switched.result())
        }))
}

fn busy() -> Failure {
    Failure::new(
        "busy",
        "Doma is still going to another version. Wait until it is there.",
    )
}

fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or_default()
}

async fn go(service: &Arc<Service>, job: &Handle, version: &str) -> Result<Switched> {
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
            let same =
                service.apart(move |service| is_running(service, laid.folder.path(), &laid.loaded));
            same.await?
        };
        let ready = match same {
            true => None,
            false => {
                let frozen = {
                    let laid = Arc::clone(&laid);
                    service
                        .apart(move |service| {
                            let places = &service.places;
                            Ok(Wanted {
                                key: laid.key.clone(),
                                snapshot: builds::freeze(
                                    service,
                                    laid.folder.path(),
                                    &laid.loaded,
                                )?,
                                machine: machine(places, &laid.loaded),
                            })
                        })
                        .await?
                };
                Some(build_now(service, job, Some(frozen)).await?.1)
            }
        };
        let origin = running_generation(service).await?;
        let running = origin.as_ref().map(|generation| generation.number);
        job.keeps_going(HALFWAY)?;
        let (id, there) = (version.to_owned(), Arc::clone(&laid));
        let before = service
            .apart(move |service| put_there(service, &id, &there, origin))
            .await?;
        let Some(before) = before else {
            job.can_be_cancelled();
            continue;
        };
        let Some(prepared) = ready else {
            if let Some(running) = running {
                builds::stay_with(service, running).await?;
            }
            return Ok(Switched::nothing());
        };
        let running = {
            let laid = Arc::clone(&laid);
            let running = service.apart(move |service| {
                Ok(Running::of(
                    &service.places,
                    laid.folder.path(),
                    &laid.loaded,
                ))
            });
            running.await?
        };
        job.say("Switching to this version", None);
        return match switch(service, &prepared, &laid.key, running).await {
            Ok(switched) => Ok(switched),
            Err(failure) => {
                let back = service
                    .apart(move |service| take_back(service, before))
                    .await;
                if let Err(error) = back {
                    tracing::error!("The profile can't go back: {error}");
                }
                Err(failure)
            }
        };
    }
    Err(Failure::new(
        "keeps-changing",
        "Your profile keeps changing, so Doma can't go to another version. Try again when nothing writes to it.",
    ))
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
}

/// Puts a version into the profile folder. `None` if it would lead to another system by now than the one that is ready.
fn put_there(
    service: &Service,
    version: &str,
    laid: &LaidOut,
    generation: Option<Generation>,
) -> Result<Option<Before>> {
    let writer = service.write()?;
    let places = &service.places;
    if let Now::Good(loaded) = service.now() {
        gather(&writer, &loaded)?;
    }
    if lay_out(service, version)?.key != laid.key {
        return Ok(None);
    }
    let visiting = service.visiting()?.map(|version| version.id);
    if visiting.is_none() {
        let origin = Origin {
            running: Running::read(places, &*service.loaded()?)?,
            system: generation
                .as_ref()
                .map(|generation| generation.system.clone().into()),
            generation: generation.map(|generation| generation.number),
        };
        write_whole(&Origin::path(places), &serde_json::to_vec(&origin)?)?;
    }
    let arrived = service.repository()?.visit(version);
    moved(&writer);
    arrived?;
    if service.visiting()?.is_none() {
        // It led to where the visit began.
        Origin::forget(places);
    }
    Ok(Some(Before { visiting }))
}

/// The files in the profile folder are others now.
fn moved(writer: &Writer) {
    writer.service.forget_visit();
    writer.reload();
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
    if before.visiting.is_none() {
        Origin::forget(&service.places);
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
    if service.jobs.is_running("visit") {
        return Err(busy());
    }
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
    let switched = match (same, origin.generation) {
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
    if !needs_restart {
        let running = origin.running.clone();
        service
            .apart(move |service| running.write(&service.places))
            .await?;
    }
    Ok(Switched {
        generation: Some(generation),
        needs_restart,
    })
}

/// Makes the visited version the current one, as a new version on top. Returns it.
pub fn keep_version(service: &Service) -> Result<String> {
    if service.jobs.is_running("visit") {
        return Err(busy());
    }
    let writer = service.write()?;
    if let Now::Good(loaded) = service.now() {
        gather(&writer, &loaded)?;
    }
    let version = service.repository()?.keep_version()?;
    Origin::forget(&service.places);
    moved(&writer);
    Ok(version)
}

/// What a version itself changed.
pub fn changes_in(service: &Service, version: &str) -> Result<Vec<doma_profile::Difference>> {
    Ok(service.repository()?.changes_in(version)?)
}
