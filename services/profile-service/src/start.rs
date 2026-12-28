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
//!   more before anybody has, the profile goes back to where it was before. Otherwise [`follow`] sees to it that the next start
//!   leads here as well.
//!
//! `arrival.json` in the state folder:
//!
//! ```text
//! boot       the start of the computer that this is about
//! went-to    the version that the profile was brought to, or none
//! why        `chosen`, or `another-system`: the one that a visit leads to didn't start
//! problem    why the chosen version couldn't be reached, for the owner
//! told       nothing is left to do or to say about it
//! from       where the profile was before that: the visited version and its `visit.json`, or neither
//! signed-in  somebody has signed in since, so there is no way back to that any more
//! to-build   a version that was chosen, and that may still need a system with the Wi-Fi and the keyboard of today
//! ```

use crate::builds::{self, Running, Switched, not_active};
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::notes::{self, Note, Notes};
use crate::places::{Places, boot, write_whole};
use crate::service::{Loaded, News, Now, Service};
use crate::sets::{self, Set};
use crate::visits::{self, Fits, HALFWAY, Origin, first_line};
use doma_activation_helper::{error::Error as HelperError, journal};
use doma_bus::ActivationProxy;
use doma_bus::types::Generation;
use doma_history::Repository;
use doma_updates::updates::{Error as Trouble, trial};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};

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
    from: Place,
    signed_in: bool,
    to_build: Option<String>,
    /// What a newer Doma has written.
    #[serde(flatten)]
    more: Map<String, Value>,
}

/// Where the profile was before it was brought to another version.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Place {
    /// `None` without a visit.
    visiting: Option<String>,
    origin: Option<Origin>,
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
    let complaint = complaint(trip.note.as_ref(), trip.chosen);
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

/// What to say if it doesn't get there. `None` if nobody has chosen anything. `note` is the one with the number `chosen`.
fn complaint(note: Option<&Note>, chosen: Option<u32>) -> Option<String> {
    match (note, chosen) {
        (Some(note), _) => Some(format!(
            "Doma couldn't go to \"{}\", which was chosen before the start.",
            note.title()
        )),
        (None, Some(0)) => Some("Doma couldn't return from the earlier version.".into()),
        _ => None,
    }
}

enum Way {
    Nowhere,
    /// The visit goes on where it is, although `visit.json` says otherwise.
    Stay,
    To(Note),
    /// Where the visit began.
    Back,
}

impl Trip {
    fn go(&mut self) -> Result<()> {
        let places = self.places.clone();
        if !places.profile.join(".git").exists() {
            return self.is_at(None, None, Place::default());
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
        let nobody_came = !self.arrival.told && !self.arrival.signed_in;
        let last = self.arrival.went_to.as_deref().filter(|_| nobody_came);
        if last.is_some() && last == repository.overview()?.current() {
            visiting = self.go_back(&repository, visiting)?;
        }

        let origin = visiting
            .as_ref()
            .and_then(|visiting| Origin::of_visit(&places, visiting));
        let (way, why) = self.way(&repository, visiting.as_deref(), origin.as_ref())?;
        let from = Place {
            visiting: visiting.clone(),
            origin: origin.clone(),
        };
        let by_default = builds::by_default(&places);
        let starts_here = by_default
            .as_ref()
            .is_none_or(|(_, system)| *system == self.booted);
        match way {
            Way::Nowhere => self.is_at(None, None, Place::default()),
            Way::Stay => {
                if let Some(origin) = origin {
                    let to = Some(self.booted.clone());
                    Origin { to, ..origin }.write(&places)?;
                }
                self.is_at(None, None, Place::default())
            }
            Way::To(note) if visiting.as_ref() == Some(&note.commit) => {
                // Only the next start may have to lead here.
                let there = (!starts_here).then_some(note.commit);
                self.is_at(there, Some(why), from)
            }
            Way::To(note) => {
                self.is_at(Some(note.commit.clone()), Some(why), from)?;
                let to = Some(self.booted.clone());
                let visited = Some(note.commit.clone());
                let new = match origin {
                    Some(origin) => Some(Origin {
                        to,
                        visited,
                        ..origin
                    }),
                    None if visiting.is_none() => {
                        let new = Origin {
                            to,
                            visited,
                            ..self.origin(by_default)?
                        };
                        // Without it, there would be no way back.
                        new.write(&places)?;
                        Some(new)
                    }
                    // Somebody has lost it. Return goes back with the profile alone.
                    None => None,
                };
                if let Err(failure) = repository.visit(&note.commit) {
                    if visiting.is_none() {
                        Origin::forget(&places);
                    }
                    return Err(failure.into());
                }
                match (repository.visiting(), new) {
                    // It can have led to where the visit began, or to where the profile was already.
                    (Ok(None), _) => Origin::forget(&places),
                    // From one visit to another, that comes last: until the profile has moved, the visit leads to where it did.
                    (_, Some(new)) if visiting.is_some() => new.write(&places)?,
                    _ => {}
                }
                Ok(())
            }
            Way::Back => {
                let home = repository.overview()?.head;
                self.is_at(home, Some(why), from)?;
                repository.end_visit()?;
                Origin::forget(&places);
                Ok(())
            }
        }
    }

    /// Nobody has signed in since the last arrival. So the profile goes back to where it was before, and that can be a visit as
    /// well. Returns the version that is visited then.
    fn go_back(&self, repository: &Repository, visiting: Option<String>) -> Result<Option<String>> {
        let Place {
            visiting: before,
            origin,
        } = &self.arrival.from;
        if *before == visiting {
            return Ok(visiting);
        }
        match before {
            None => {
                repository.end_visit()?;
                Origin::forget(&self.places);
            }
            Some(version) => {
                if let Some(origin) = origin {
                    origin.write(&self.places)?;
                }
                repository.visit(version)?;
            }
        }
        Ok(before.clone())
    }

    /// Where to go, and why.
    fn way(
        &self,
        repository: &Repository,
        visiting: Option<&str>,
        origin: Option<&Origin>,
    ) -> Result<(Way, &'static str)> {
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
        let notes = Notes::read(&self.places);
        let its = visiting.and_then(|version| notes.of(version));
        if its.is_some_and(|note| note.system == self.booted) {
            // Somebody was on the way to another version, and has never left this one.
            return Ok((Way::Stay, ANOTHER_SYSTEM));
        }
        if is_home {
            return Ok((Way::Back, ANOTHER_SYSTEM));
        }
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
            visited: None,
            more: Map::new(),
        })
    }

    /// Writes down where the profile is from now on, and where it was. That comes first, so a step that was interrupted isn't
    /// forgotten.
    fn is_at(&mut self, version: Option<String>, why: Option<&str>, from: Place) -> Result<()> {
        self.arrival.told = version.is_none();
        self.arrival.signed_in = false;
        self.arrival.from = from;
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
    let Some((there, starts_elsewhere)) = service.apart(|service| look(service)).await? else {
        return Ok(());
    };
    // Whatever the owner wants to do instead comes first.
    let order = || Order::new("visit", format!("Going to \"{}\"", there.name)).makes_room();
    if starts_elsewhere {
        // But the helper has to hear of this start in any case.
        let order = order().keeps_going(HALFWAY);
        let done = as_a_job(service, &there, order, |service, job, there| async move {
            start_here_again(&service, &job, &there).await
        });
        match done.await {
            Err(failure) if failure.is_cancelled() => return Ok(()),
            // The rest of it needs one.
            Err(failure) if is_for_want_of_a_network(&failure) => {
                service.start.network.notified().await;
            }
            Ok(Done::Built(_)) => return service.apart(|service| is_built(&service.places)).await,
            Err(failure) => return Err(failure),
            Ok(Done::Starts(_)) => {}
        }
    }
    loop {
        // The owner may be on the way to somewhere else.
        service.jobs.over(&["visit"]).await;
        if !is_to_build(service, &there).await? {
            return Ok(());
        }
        // Where every byte costs money, it waits for another network, as without any.
        if !service.is_metered().await {
            if service.jobs.is_running("visit") {
                continue;
            }
            let done = as_a_job(service, &there, order(), |service, job, there| async move {
                let switched = visits::go(&service, &job, &there.id, Fits::WithItsFiles).await?;
                Ok(Done::Built(switched))
            });
            match done.await {
                Err(failure) if failure.is_cancelled() => return Ok(()),
                Err(failure) if is_for_want_of_a_network(&failure) => {}
                // Nothing repeats by itself, except once after each sign-in.
                Err(failure) => return Err(failure),
                Ok(_) => return service.apart(|service| is_built(&service.places)).await,
            }
        }
        service.start.network.notified().await;
    }
}

/// What has come of the way to a version.
#[derive(Clone)]
enum Done {
    /// It starts by default now. Its system can be one from before the Wi-Fi of today.
    Starts(Switched),
    /// Its system has everything that is of today.
    Built(Switched),
}

/// Does something about the way to this version that windows show, and waits for its end.
async fn as_a_job<Work>(
    service: &Arc<Service>,
    there: &There,
    order: Order,
    work: impl FnOnce(Arc<Service>, Handle, There) -> Work + Send + 'static,
) -> Result<Done>
where
    Work: Future<Output = Result<Done>> + Send + 'static,
{
    let (worker, there) = (Arc::clone(service), there.clone());
    let (tell, told) = oneshot::channel();
    service.jobs.start(order, |job| async move {
        let done = work(Arc::clone(&worker), job, there).await;
        worker.tell(News::Status);
        let _ = tell.send(done.clone());
        done.map(|(Done::Starts(switched) | Done::Built(switched))| switched.result())
    });
    let broke = |_| {
        Err(Failure::failed(
            "Something in Doma's profile service broke.",
        ))
    };
    told.await.unwrap_or_else(broke)
}

/// Whether something failed only because there is no network. The helper has no code for that, and says what Nix has said.
fn is_for_want_of_a_network(failure: &Failure) -> bool {
    let of_nix = || trial::of_nix(HelperError::build(failure.text.clone()));
    failure.code == "not-reachable"
        || failure.code == "build-failed" && matches!(of_nix(), Trouble::Offline(_))
}

/// Finds out what is left to do about the way here: the version, and whether another system starts by default. `None` if that is
/// nothing.
fn look(service: &Service) -> Result<Option<(There, bool)>> {
    let places = &service.places;
    let mut arrival = Arrival::read(places);
    let is_now = arrival.boot == boot();
    if !is_now && let Some(problem) = what_was_missed(service)? {
        say(service, problem);
        // It is said once, if that can be written down by now.
        (arrival.boot, arrival.told) = (boot(), true);
        arrival.write(places)?;
        return Ok(None);
    }
    if arrival.boot.is_empty() {
        return Ok(None);
    }
    if arrival.told {
        // Without a network, there was no way to build it when somebody signed in for the first time.
        let there = where_it_is(service, arrival.to_build.as_ref())?;
        return Ok(there.map(|there| (there, false)));
    }
    let there = where_it_is(service, arrival.went_to.as_ref())?;
    if let Some(problem) = arrival
        .problem
        .as_ref()
        .filter(|_| is_now && there.is_none())
    {
        say(service, problem.clone());
    }
    let here = builds::on_the_disk(places);
    let booted = here.booted.canonicalize().ok();
    let starts_elsewhere =
        builds::by_default(places).is_some_and(|(_, system)| Some(&system) != booted.as_ref());
    let still_runs = booted.is_some() && here.running.canonicalize().ok() == booted;
    let there = there.filter(|_| is_now && still_runs);
    // From now on, a start before all of this is done doesn't lead back to where the profile was before.
    arrival.signed_in = true;
    arrival.told = there.is_none() || !starts_elsewhere;
    arrival.to_build = there.as_ref().map(|there| there.id.clone());
    arrival.write(places)?;
    Ok(there.map(|there| (there, starts_elsewhere)))
}

fn say(service: &Service, problem: String) {
    let shown = service.start.problem.lock();
    *shown.unwrap_or_else(PoisonError::into_inner) = Some(problem);
    service.tell(News::Status);
}

/// What to say if somebody has chosen something before this start, and [`arrive`] couldn't even write down that it began. That is
/// so on a full disk.
fn what_was_missed(service: &Service) -> Result<Option<String>> {
    let places = &service.places;
    let Some(chosen) = journal::chosen(&places.firmware) else {
        return Ok(None);
    };
    let booted = builds::on_the_disk(places).booted.canonicalize().ok();
    if booted.is_none() || !places.profile.join(".git").exists() {
        return Ok(None);
    }
    let note = Notes::read(places).number(chosen).cloned();
    let note = note.filter(|note| Some(&note.system) == booted.as_ref());
    let all = service.repository()?.overview()?;
    let is_there = match &note {
        // What isn't committed would have been put aside.
        Some(note) => {
            all.current() == Some(&*note.commit) && (all.visiting.is_some() || all.is_clean)
        }
        None => all.visiting.is_none(),
    };
    let missed = complaint(note.as_ref(), Some(chosen)).filter(|_| !is_there);
    Ok(missed.map(|missed| format!("{missed} Nothing could be written to the disk.")))
}

/// This version, if the profile is there.
fn where_it_is(service: &Service, version: Option<&String>) -> Result<Option<There>> {
    let Some(id) = version else {
        return Ok(None);
    };
    if !service.places.profile.join(".git").exists() {
        return Ok(None);
    }
    let all = service.repository()?.overview()?;
    let version = all.find(id).filter(|_| all.current() == Some(id));
    Ok(version.map(|version| There {
        id: version.id.clone(),
        name: first_line(&version.message).to_owned(),
    }))
}

/// The next start leads here.
fn is_told(places: &Places) -> Result<()> {
    let arrival = Arrival {
        told: true,
        ..Arrival::read(places)
    };
    arrival.write(places)
}

/// The version has the system that it leads to today, or the profile isn't there any more.
fn is_built(places: &Places) -> Result<()> {
    let arrival = Arrival {
        to_build: None,
        ..Arrival::read(places)
    };
    arrival.write(places)
}

/// Lets the running system be the one that starts by default. If the version leads to another one, because something has
/// changed since that doesn't travel in time, such as Wi-Fi or the keyboard, it goes there as from History.
async fn start_here_again(service: &Arc<Service>, job: &Handle, there: &There) -> Result<Done> {
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Ok(Done::Starts(Switched::nothing()));
    };
    let helper = ActivationProxy::new(&bus).await?;
    let list: Vec<Generation> = serde_json::from_str(&helper.generations().await?)?;
    let running = list.into_iter().find(|generation| generation.current);
    let running = running.ok_or_else(|| {
        Failure::not_found("The running version of the system isn't on the disk any more.")
    })?;
    // For the menu, what isn't committed is whatever starts by default, until it hears that this is a visit.
    if let Err(failure) = notes::tell(service).await {
        tracing::info!("The menu before the start isn't up to date: {failure}");
    }
    helper.go_to(running.number, "next-boot").await?;
    service.apart(|service| is_told(&service.places)).await?;
    if leads_elsewhere(service, there).await? && !service.is_metered().await {
        job.can_be_cancelled();
        let switched = visits::go(service, job, &there.id, Fits::WithItsFiles).await?;
        return Ok(Done::Built(switched));
    }
    Ok(Done::Starts(Switched {
        generation: Some(running.number),
        needs_restart: false,
    }))
}

/// Whether the version still has to be built with what is of today, and nothing stands against that now.
async fn is_to_build(service: &Arc<Service>, there: &There) -> Result<bool> {
    let id = there.id.clone();
    let is_left =
        service.apart(move |service| Ok(Arrival::read(&service.places).to_build == Some(id)));
    if !is_left.await? {
        return Ok(false);
    }
    if !leads_elsewhere(service, there).await? {
        service.apart(|service| is_built(&service.places)).await?;
        return Ok(false);
    }
    // Nobody puts something aside without a click that the owner has begun to change. And a system that waits for a restart may
    // be the right one. After the next sign-in, somebody looks again.
    let is_free = service.apart(|service| {
        Ok(!builds::one_waits(&service.places) && service.repository()?.overview()?.is_clean)
    });
    is_free.await
}

/// Whether the profile is still at this version, and needs another system than the running one.
async fn leads_elsewhere(service: &Arc<Service>, there: &There) -> Result<bool> {
    let id = there.id.clone();
    let find = service.apart(move |service| {
        let Now::Good(loaded) = service.now() else {
            return Ok(false);
        };
        let visiting = service.visiting()?.map(|version| version.id);
        if visiting.as_ref() != Some(&id) {
            return Ok(false);
        }
        let places = &service.places;
        let keys = builds::present_keys(service, &loaded)?;
        Ok(!not_active(places, &loaded)?.is_empty() || builds::has_other_files(places, &keys))
    });
    find.await
}
