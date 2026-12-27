//! The start of the computer: going to the version that somebody has chosen in the menu before it (docs/ARCHITECTURE.md).
//!
//! The menu starts a system, and many versions can have the same one. So it also leaves the number of the version in the
//! firmware, for this one start. [`arrive`] runs before anybody can sign in, as a program of its own
//! (`nix/modules/arrival.nix`). It goes to that version as History does, and lets the link of [`crate::sets`] lead to the apps
//! that belong to the system that has started, whether somebody has chosen anything or not.
//!
//! - **It is never in the way of the start.** It builds nothing, asks no network, and ends after some seconds in any case. What
//!   it can't do stays as it is, and the owner hears about that after signing in.
//! - **Nobody has signed in yet,** so nothing says that the owner wants to stay with that version. If the computer starts once
//!   more before anybody has, the visit ends. Otherwise [`follow`] sees to it that the next start leads here as well.
//!
//! `arrival.json` in the state folder:
//!
//! ```text
//! boot       the start of the computer that this is about
//! went-to    the version that the profile was brought to, or none
//! why        `chosen`, or `another-system`: the one that a visit leads to didn't start
//! problem    why the chosen version couldn't be reached, for the owner
//! told       nothing is left to do or to say about it
//! ```

use crate::builds::{self, Running, Switched, not_active};
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::notes::{Note, Notes};
use crate::places::{Places, boot, write_whole};
use crate::service::{Loaded, News, Now, Service};
use crate::sets::{self, Set};
use crate::visits::{self, HALFWAY, Origin, first_line};
use doma_activation_helper::journal;
use doma_bus::ActivationProxy;
use doma_bus::types::Generation;
use doma_history::Repository;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;
use tokio::sync::Notify;

/// How long the way to a version may take. Then the computer goes on without it. systemd waits for twice as long.
pub const PATIENCE: Duration = Duration::from_secs(10);

const CHOSEN: &str = "chosen";
const ANOTHER_SYSTEM: &str = "another-system";

/// `arrival.json`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Arrival {
    boot: String,
    went_to: Option<String>,
    why: Option<String>,
    problem: Option<String>,
    told: bool,
    /// What a newer Doma has written.
    #[serde(flatten)]
    more: Map<String, Value>,
}

impl Arrival {
    fn path(places: &Places) -> PathBuf {
        places.state.join("arrival.json")
    }

    fn read(places: &Places) -> Arrival {
        let text = std::fs::read(Arrival::path(places)).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn write(&self, places: &Places) -> Result<()> {
        write_whole(&Arrival::path(places), &serde_json::to_vec(self)?)
    }
}

// Before anybody can sign in.

/// Goes to the version that was chosen before this start, and lets the link lead to the apps of the system that has started.
/// Says nothing: whatever happens here, the computer goes on. `boot` names this start.
pub fn arrive(places: &Places, boot: &str, patience: Duration) {
    let here = builds::on_the_disk(places);
    let (Ok(booted), Ok(running)) = (here.booted.canonicalize(), here.running.canonicalize())
    else {
        tracing::warn!("Nobody knows which system has started.");
        return;
    };
    let before = Arrival::read(places);
    // Somebody has switched to another system, and that has started this. Or it has run already.
    if booted != running || before.boot == boot {
        return;
    }
    let chosen = journal::chosen(&places.firmware);
    let note = chosen.and_then(|number| Notes::read(places).number(number).cloned());
    let note = note.filter(|note| note.system == booted);
    // What the last arrival has left to do stays in there until it is done.
    let arrival = Arrival {
        boot: boot.to_owned(),
        why: None,
        problem: None,
        ..before
    };
    let went = match arrival.write(places) {
        // Without that, nobody would know afterwards what this has done.
        Err(failure) => {
            tracing::error!("Nothing can be written: {failure}");
            false
        }
        Ok(()) => {
            let trip = Trip {
                places: places.clone(),
                booted: booted.clone(),
                chosen,
                note: note.clone(),
                arrival,
            };
            in_time(places, trip, patience)
        }
    };
    let missed = note.filter(|_| !went);
    if let Err(failure) = lead_to_its_apps(places, &booted, missed.as_ref()) {
        tracing::error!("The apps stay as they are: {failure}");
    }
}

/// Lets it go. Returns whether it got to where it wanted to be.
fn in_time(places: &Places, mut trip: Trip, patience: Duration) -> bool {
    let complaint = trip.complaint();
    let (send, receive) = mpsc::channel();
    // If Git hangs, or the disk, this ends together with the program. Whatever was interrupted then is finished by the next one
    // who uses the repository.
    std::thread::spawn(move || {
        let went = trip.go();
        let _ = send.send(went.map_err(|failure| failure.text));
    });
    let mut arrival;
    let why = match receive.recv_timeout(patience) {
        Ok(Ok(())) => return true,
        Ok(Err(why)) => {
            // Nothing has moved.
            arrival = Arrival::read(places);
            (arrival.went_to, arrival.why) = (None, None);
            why
        }
        Err(_) => {
            // It may still get there. Whoever says the problem looks at that first.
            arrival = Arrival::read(places);
            "It took too long.".into()
        }
    };
    tracing::error!("The profile isn't where it should be: {why}");
    arrival.problem = complaint.map(|complaint| format!("{complaint} {why}"));
    arrival.told = arrival.problem.is_none() && arrival.went_to.is_none();
    if let Err(failure) = arrival.write(places) {
        tracing::error!("{failure}");
    }
    false
}

/// From where the profile is to where it should be.
struct Trip {
    places: Places,
    /// The system that has started.
    booted: PathBuf,
    /// What the menu has left in the firmware.
    chosen: Option<u32>,
    /// The version with that number, if it has this system.
    note: Option<Note>,
    arrival: Arrival,
}

enum Way {
    Nowhere,
    To(Note),
    /// Where the visit began.
    Back,
}

impl Trip {
    /// What to say if it doesn't get there. `None` if nobody has chosen anything.
    fn complaint(&self) -> Option<String> {
        match (&self.note, self.chosen) {
            (Some(note), _) => Some(format!(
                "Doma couldn't go to \"{}\", which was chosen before the start.",
                note.title()
            )),
            (None, Some(0)) => Some("Doma couldn't return from the earlier version.".into()),
            _ => None,
        }
    }

    fn go(&mut self) -> Result<()> {
        let places = self.places.clone();
        if !places.profile.join(".git").exists() {
            return self.is_at(None, None);
        }
        // It has no bus and starts nothing. It only knows how to read a profile and who may change it.
        let (service, _) = Service::new(places.clone());
        let writer = service.write()?;
        writer.reload();
        if !Repository::exists(&places.profile, &doma_history::Options::default())? {
            // It would be made now, and an empty one is worse than none.
            return Err(Failure::failed(
                "Git can't find the versions of your profile any more.",
            ));
        }
        let repository = service.repository()?;
        let mut visiting = service.visiting()?.map(|version| version.id);
        if visiting.is_none() {
            // A visit was interrupted before it began.
            Origin::forget(&places);
        }
        let last = self.arrival.went_to.clone().filter(|_| !self.arrival.told);
        if last.is_some() && visiting == last {
            // Nobody has signed in since.
            repository.end_visit()?;
            Origin::forget(&places);
            visiting = None;
        }

        let origin = visiting.as_ref().and(Origin::read(&places));
        let (way, why) = self.way(&repository, origin.as_ref())?;
        let by_default = builds::by_default(&places);
        let starts_here = by_default
            .as_ref()
            .is_none_or(|(_, system)| *system == self.booted);
        match way {
            Way::Nowhere => self.is_at(None, None),
            Way::To(note) if visiting.as_ref() == Some(&note.commit) => {
                // Only the next start may have to lead here.
                let there = (!starts_here).then_some(note.commit);
                self.is_at(there, Some(why))
            }
            Way::To(note) => {
                self.is_at(Some(note.commit.clone()), Some(why))?;
                let to = Some(self.booted.clone());
                let new = match &origin {
                    Some(origin) => Some(Origin {
                        to,
                        ..origin.clone()
                    }),
                    None if visiting.is_none() => Some(Origin {
                        to,
                        ..self.origin(by_default)?
                    }),
                    // Somebody has lost it. Return goes back with the profile alone.
                    None => None,
                };
                if let Some(new) = new {
                    new.write(&places)?;
                }
                let arrived = repository.visit(&note.commit);
                match (&arrived, origin) {
                    (Err(_), Some(origin)) => origin.write(&places)?,
                    (Err(_), None) if visiting.is_none() => Origin::forget(&places),
                    (Err(_), None) => {}
                    // It can have led to where the visit began, or to where the profile was already.
                    (Ok(_), _) => {
                        if let Ok(None) = repository.visiting() {
                            Origin::forget(&places);
                        }
                    }
                }
                arrived?;
                Ok(())
            }
            Way::Back => {
                let home = repository.overview()?.head;
                self.is_at(home, Some(why))?;
                repository.end_visit()?;
                Origin::forget(&places);
                Ok(())
            }
        }
    }

    /// Where to go, and why.
    fn way(&self, repository: &Repository, origin: Option<&Origin>) -> Result<(Way, &'static str)> {
        let is_home = origin.is_some_and(|origin| origin.system.as_ref() == Some(&self.booted));
        if let Some(note) = &self.note {
            return Ok((Way::To(note.clone()), CHOSEN));
        }
        if self.chosen == Some(0) && is_home {
            return Ok((Way::Back, CHOSEN));
        }
        let to = origin.and_then(|origin| origin.to.as_ref());
        if to.is_none_or(|to| *to == self.booted) {
            // Also after an update that didn't start: nobody has chosen anything, and the profile stays the newer one.
            return Ok((Way::Nowhere, ANOTHER_SYSTEM));
        }
        if is_home {
            return Ok((Way::Back, ANOTHER_SYSTEM));
        }
        let notes = Notes::read(&self.places);
        let all = repository.overview()?.versions;
        let mut known = all.iter().filter_map(|version| notes.of(&version.id));
        let newest = known.find(|note| note.system == self.booted);
        let way = newest.map_or(Way::Nowhere, |note| Way::To(note.clone()));
        Ok((way, ANOTHER_SYSTEM))
    }

    /// Where **Return** leads after this start: to what starts by default, with the profile as it is now. Whoever has the
    /// computer started with something else has chosen that for this once.
    fn origin(&self, by_default: Option<(u64, PathBuf)>) -> Result<Origin> {
        let places = &self.places;
        let (generation, system) = match by_default {
            Some((generation, system)) => (Some(generation), system),
            None => (None, self.booted.clone()),
        };
        let running = Running::of_system(places, &system).ok_or_else(|| {
            Failure::failed(
                "The version of the system that usually starts doesn't say what is in it.",
            )
        })?;
        let maker = sets::maker(&system);
        let set = maker.and_then(|maker| {
            let known = wanted(places).and_then(|apps| sets::known(places, &maker, &apps));
            known.or_else(|| sets::present(places).filter(|set| set.is_of(places, &maker)))
        });
        Ok(Origin {
            generation,
            system: Some(system),
            running,
            set: set.map(|set| set.path),
            to: None,
            more: Map::new(),
        })
    }

    /// Writes down where the profile is from now on. That comes first, so a step that was interrupted isn't forgotten.
    fn is_at(&mut self, version: Option<String>, why: Option<&str>) -> Result<()> {
        self.arrival.told = version.is_none();
        self.arrival.went_to = version;
        self.arrival.why = why.map(str::to_owned);
        self.arrival.write(&self.places)
    }
}

/// All apps that the profile names for this computer, as it is on the disk now. `None` if there is none that can be read.
fn wanted(places: &Places) -> Option<Vec<String>> {
    let loaded = Loaded::read(places)?.ok()?;
    let apps: BTreeSet<String> = loaded.setup.software.apps.into_iter().collect();
    Some(apps.into_iter().collect())
}

/// Lets the link lead to a set for the system that has started. `missed` is a version that was chosen and couldn't be reached.
fn lead_to_its_apps(places: &Places, booted: &Path, missed: Option<&Note>) -> Result<()> {
    let Some(maker) = sets::maker(booted).filter(|_| !sets::is_fixed(booted)) else {
        // It has its apps in it.
        return Ok(());
    };
    let its = missed.and_then(|note| note.set.as_ref());
    let its = its.filter(|its| sets::rooted(places).iter().any(|(_, set, _)| set == *its));
    if let Some(set) = its.and_then(|its| Set::at(its)) {
        return sets::move_to(places, &set).map(drop);
    }
    let wanted = wanted(places);
    let known = wanted.as_ref();
    if let Some(set) = known.and_then(|apps| sets::known(places, &maker, apps)) {
        return sets::move_to(places, &set).map(drop);
    }
    let lines = sets::lines(places);
    let is_wanted = |set: &Set| wanted.as_ref().is_some_and(|apps| set.asked() == *apps);
    let is_its = |set: &Set| {
        let mut lines = lines.values();
        lines.any(|line| line.set == set.path && line.maker == maker) || set.is_of(places, &maker)
    };
    if sets::present(places).is_some_and(|set| is_its(&set) || is_wanted(&set)) {
        return Ok(());
    }
    let inside = sets::inside(booted);
    let last = || {
        let its = lines.iter().filter(|(_, line)| line.maker == maker);
        let there = its.filter_map(|(key, line)| {
            let set = Set::at(&sets::root(places, key))?;
            let used: Option<jiff::Timestamp> = line.used.parse().ok();
            Some((used, set))
        });
        there.max_by_key(|(used, _)| *used).map(|(_, set)| set)
    };
    let next = inside.clone().filter(is_wanted).or_else(last).or(inside);
    let Some(set) = next else {
        tracing::warn!("No apps on the disk belong to this system.");
        return Ok(());
    };
    // It has no root of its own yet if it came with the system.
    sets::adopt(places, &maker)?;
    sets::move_to(places, &set).map(drop)
}

// After the sign-in.

/// What this module remembers while the service runs.
#[derive(Default)]
pub struct State {
    /// What the owner has to know about the way here, until anything about the profile changes.
    problem: Mutex<Option<String>>,
    /// Rings when there is another network.
    pub(crate) network: Notify,
}

impl State {
    pub(crate) fn problem(&self) -> Option<String> {
        let problem = self.problem.lock();
        problem.unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn is_over(&self) {
        let problem = self.problem.lock();
        *problem.unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Says what went wrong before the sign-in, and sees to it that the next start leads to the same version. Ends when that is
/// done.
pub async fn follow(service: Arc<Service>) {
    if let Err(failure) = stay(&service).await {
        tracing::warn!("The next start may lead to another version than this one: {failure}");
    }
}

/// The version that this start has led to, by its ID and its name.
#[derive(Clone)]
struct There {
    id: String,
    name: String,
}

async fn stay(service: &Arc<Service>) -> Result<()> {
    let Some(there) = service.apart(|service| look(service)).await? else {
        return Ok(());
    };
    let job = |service: &Arc<Service>, goes_on: bool| {
        let (worker, there) = (Arc::clone(service), there.clone());
        let order = Order::new("visit", format!("Going to \"{}\"", there.name));
        service.jobs.start(order, |job| async move {
            let done = match goes_on {
                true => visits::go(&worker, &job, &there.id).await,
                false => start_here_again(&worker, &job, &there).await,
            };
            worker.tell(News::Status);
            done.map(|switched| switched.result())
        })
    };
    job(service, false);
    service.jobs.over(&["visit"]).await;
    // Where every byte costs money, the rest waits for another network.
    let mut has_waited = false;
    while leads_elsewhere(service, &there).await? {
        if !service.is_metered().await {
            if has_waited && !service.jobs.is_running("visit") {
                job(service, true);
            }
            break;
        }
        has_waited = true;
        service.start.network.notified().await;
    }
    Ok(())
}

/// Finds out whether the next start has to be told about this version. In any other case, nothing is left to do.
fn look(service: &Service) -> Result<Option<There>> {
    let places = &service.places;
    let arrival = Arrival::read(places);
    if arrival.told || arrival.boot.is_empty() {
        return Ok(None);
    }
    let there = where_it_led(service, &arrival)?;
    let is_now = arrival.boot == boot();
    if let Some(problem) = arrival
        .problem
        .as_ref()
        .filter(|_| is_now && there.is_none())
    {
        let shown = service.start.problem.lock();
        *shown.unwrap_or_else(PoisonError::into_inner) = Some(problem.clone());
        service.tell(News::Status);
    }
    let here = builds::on_the_disk(places);
    let booted = here.booted.canonicalize().ok();
    let starts_elsewhere =
        builds::by_default(places).is_some_and(|(_, system)| Some(&system) != booted.as_ref());
    let still_runs = booted.is_some() && here.running.canonicalize().ok() == booted;
    if is_now && starts_elsewhere && still_runs && there.is_some() {
        return Ok(there);
    }
    is_told(places)?;
    Ok(None)
}

/// The version, if the profile is still there.
fn where_it_led(service: &Service, arrival: &Arrival) -> Result<Option<There>> {
    let Some(went_to) = &arrival.went_to else {
        return Ok(None);
    };
    if !service.places.profile.join(".git").exists() {
        return Ok(None);
    }
    let all = service.repository()?.overview()?;
    let version = all.find(went_to).filter(|_| all.current() == Some(went_to));
    Ok(version.map(|version| There {
        id: version.id.clone(),
        name: first_line(&version.message).to_owned(),
    }))
}

fn is_told(places: &Places) -> Result<()> {
    let arrival = Arrival {
        told: true,
        ..Arrival::read(places)
    };
    arrival.write(places)
}

/// Lets the running system be the one that starts by default. If the version leads to another one, because something has
/// changed since that doesn't travel in time, such as Wi-Fi or the keyboard, it goes there as from History.
async fn start_here_again(service: &Arc<Service>, job: &Handle, there: &There) -> Result<Switched> {
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Ok(Switched::nothing());
    };
    let helper = ActivationProxy::new(&bus).await?;
    let list: Vec<Generation> = serde_json::from_str(&helper.generations().await?)?;
    let running = list.into_iter().find(|generation| generation.current);
    let running = running.ok_or_else(|| {
        Failure::not_found("The running version of the system isn't on the disk any more.")
    })?;
    job.keeps_going(HALFWAY)?;
    helper.go_to(running.number, "next-boot").await?;
    service.apart(|service| is_told(&service.places)).await?;
    if leads_elsewhere(service, there).await? && !service.is_metered().await {
        job.can_be_cancelled();
        return visits::go(service, job, &there.id).await;
    }
    Ok(Switched {
        generation: Some(running.number),
        needs_restart: false,
    })
}

/// Whether the profile is still at this version, and needs another system than the running one.
async fn leads_elsewhere(service: &Arc<Service>, there: &There) -> Result<bool> {
    let id = there.id.clone();
    let find = service.apart(move |service| {
        let Now::Good(loaded) = service.now() else {
            return Ok(false);
        };
        let visiting = service.visiting()?.map(|version| version.id);
        Ok(visiting.as_ref() == Some(&id) && !not_active(&service.places, &loaded)?.is_empty())
    });
    find.await
}
