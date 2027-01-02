//! The apps that need no part of the system: getting those that the profile names, and taking the others out
//! (docs/ARCHITECTURE.md).
//!
//! Whoever installs an app, removes one, takes that back, edits the profile by hand or goes to another version only changes
//! what is *wanted*. [`settle`] compares that with what is *there*, behind the link of [`crate::sets`], and does the rest. So
//! there is one way to a set, however the wish came about, and a service that was killed goes on where it was.
//!
//! - **Each app that is missing has a job of its own.** A small one doesn't wait for a large one, and one that can't be had
//!   keeps no other out. Each job makes the set of what is there and its app, and moves the link.
//! - **A set belongs to a system.** It is always made by the maker of the system that it is for, so installing an app never
//!   changes the version of another one. Every job that switches brings the set for the new system along, with
//!   [`for_system`]. While they change things, nothing in here moves the link.
//! - **Nothing repeats by itself.** What went wrong stays that way until the wish changes, somebody asks, or the service starts
//!   again.

use crate::builds;
use crate::desktop::SWITCHING;
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Jobs, Order, Stop};
use crate::others::nix;
use crate::places::Places;
use crate::service::{Loaded, News, Now, Service};
use crate::sets::{self, Set};
use doma_bus::types::{Pending, PendingState};
use doma_profile::{Activation, Difference, NeedsSystem, Setup, app_title, differences};
use doma_updates::updates::{Error as Trouble, trial};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, Semaphore, watch};

/// More downloads at the same time only make each of them slower.
const SIDE_BY_SIDE: usize = 3;

/// How long the message bus and the service manager may take to read their files again.
const OTHERS_READ: Duration = Duration::from_secs(10);

/// What this module remembers while the service runs.
pub struct Apps {
    now: Mutex<State>,
    /// Held by whoever moves the link, and as long as a switch to another system goes on.
    turn: tokio::sync::Mutex<()>,
    /// Working sets out takes a processor and a lot of memory, so that happens one after another.
    working_out: tokio::sync::Mutex<()>,
    /// Sets that are made and only wait for the disk, by their keys. Whoever wants the same one waits together with them.
    nearly: Mutex<BTreeMap<String, Set>>,
    downloads: Semaphore,
    /// Rings when other apps may be wanted than there are.
    pub(crate) matter: Notify,
    /// Goes up with everything that [`State`] or one of the jobs says, for [`wait_for_all`].
    steps: watch::Sender<u64>,
}

impl Default for Apps {
    fn default() -> Apps {
        Apps {
            now: Mutex::default(),
            turn: tokio::sync::Mutex::default(),
            working_out: tokio::sync::Mutex::default(),
            nearly: Mutex::default(),
            downloads: Semaphore::new(SIDE_BY_SIDE),
            matter: Notify::new(),
            steps: watch::Sender::new(0),
        }
    }
}

#[derive(Default)]
struct State {
    /// Somebody calls [`settle`] whenever it matters. A `doma` command that works without the service has nobody.
    is_followed: bool,
    /// The wishes that were there when the service started have been looked at. Nobody has clicked for them just now.
    has_begun: bool,
    /// The next service takes over, and does what is left.
    is_over: bool,
    going: Vec<Going>,
    stuck: BTreeMap<String, Stuck>,
    /// Apps that are on the disk as far as anybody knows, but couldn't be had together with others.
    alone: BTreeSet<String>,
    /// The maker and the wish for which not even a part of the set could be made.
    given_up: Option<GivenUp>,
    /// The last set that was made for a system that is still to come. Whether it worked or not, once is enough.
    ahead: Option<Ahead>,
    /// That one waits for a network that costs nothing.
    ahead_waits: bool,
}

#[derive(Debug, PartialEq)]
struct GivenUp {
    maker: PathBuf,
    aim: BTreeSet<String>,
    why: Stuck,
}

/// The set for a system that is still to come.
struct Ahead {
    maker: PathBuf,
    apps: BTreeSet<String>,
    stop: Stop,
    goes_on: bool,
}

impl Ahead {
    /// Whether there is no reason to end it, or to make another one.
    fn is_right(&self, to_come: &ToCome) -> bool {
        let all: BTreeSet<&String> = to_come.apps.all.iter().collect();
        match self.goes_on {
            // Whatever it brings is in the right set as well, and that one comes after it.
            true => {
                to_come.makers.contains(&self.maker)
                    && self.apps.iter().all(|app| all.contains(app))
            }
            false => to_come.next.as_ref() == Some(&self.maker) && self.apps.iter().eq(all),
        }
    }
}

/// What the systems need that are still to come.
struct ToCome {
    makers: Vec<PathBuf>,
    /// The first one whose set isn't there.
    next: Option<PathBuf>,
    apps: ForNext,
}

/// A job that is under way.
#[derive(Debug, Clone, PartialEq)]
struct Going {
    job: String,
    what: What,
    /// Nobody wants it any more, so its end says nothing.
    is_dropped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    /// Gets one app.
    One(String),
    /// Takes apps out, and brings back what is on the disk already.
    Few { get: Vec<String>, out: Vec<String> },
    /// Everything, for a system with another maker than the set has.
    Whole(Whole),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Whole {
    aim: BTreeSet<String>,
    /// Those that a session doesn't find now, in whatever version.
    missing: BTreeSet<String>,
}

/// Why nobody works on an app.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stuck {
    /// The owner has stopped it.
    Stopped,
    /// It would cost money, and nobody has clicked.
    ForNetwork,
    Failed(Reason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Reason {
    /// Of this system. Another one can have the app.
    maker: PathBuf,
    code: String,
    error: String,
    log: Option<String>,
}

impl Reason {
    fn of(maker: &Path, failure: &Failure) -> Reason {
        let (error, log) = builds::split(&failure.text);
        Reason {
            maker: maker.to_owned(),
            code: failure.code.clone().into_owned(),
            error,
            log,
        }
    }

    /// The nixpkgs of this system doesn't have the app at all (`nix/app-set/apps.nix`).
    fn is_unknown_there(&self) -> bool {
        self.error.contains("nixpkgs has no package named")
    }
}

impl Apps {
    fn now(&self) -> MutexGuard<'_, State> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn nearly(&self) -> MutexGuard<'_, BTreeMap<String, Set>> {
        self.nearly.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Something that this service got has arrived, or didn't. [`follow`] looks once more.
    pub(crate) fn settle_again(&self) {
        self.matter.notify_one();
    }

    fn step(&self) {
        self.steps.send_modify(|steps| *steps += 1);
    }

    /// The owner has changed something about these settings, by their dotted keys. What went wrong before says nothing about
    /// the new wish.
    pub(crate) fn wish_changed(&self, keys: &[String]) {
        let mut now = self.now();
        for key in keys {
            if let Some(app) = key.strip_prefix("software.apps.") {
                now.stuck.remove(app);
            }
        }
    }

    /// Notes how a job ended.
    fn ended(&self, job: &Handle, maker: Option<&Path>, failure: Option<&Failure>) {
        let mut now = self.now();
        let Some(at) = now.going.iter().position(|going| going.job == job.id) else {
            return;
        };
        let going = now.going.remove(at);
        let (stuck, by_itself) = match (failure, maker) {
            (Some(failure), _) if failure.is_cancelled() => (Stuck::Stopped, !job.stop.is_set()),
            (Some(failure), Some(maker)) => (Stuck::Failed(Reason::of(maker, failure)), false),
            _ => return,
        };
        if going.is_dropped || by_itself {
            return;
        }
        match going.what {
            What::One(app) => drop(now.stuck.insert(app, stuck)),
            // One of those to bring back may be to blame. Each of them gets a job of its own now.
            What::Few { get, .. } if !get.is_empty() && stuck != Stuck::Stopped => {
                now.alone.extend(get);
            }
            What::Few { get, out } => {
                for app in get.into_iter().chain(out) {
                    now.stuck.insert(app, stuck.clone());
                }
            }
            What::Whole(Whole { aim, missing }) => {
                for app in missing {
                    now.stuck.entry(app).or_insert(stuck.clone());
                }
                now.given_up = maker.map(|maker| GivenUp {
                    maker: maker.to_owned(),
                    aim,
                    why: stuck,
                });
            }
        }
    }
}

// What is wanted, and what is there.

/// The apps of this computer that are links in a set.
#[derive(Debug, Clone, PartialEq)]
struct View {
    /// `None` for a system that has the apps it was made with, and never others.
    maker: Option<PathBuf>,
    /// The apps of the profile that are a part of the system. The maker wants to know them as well.
    in_system: Vec<String>,
    wanted: BTreeSet<String>,
    there: BTreeSet<String>,
    /// The set behind the link.
    set: Option<PathBuf>,
    /// It is for the running system, or there is nothing in it that would have to be.
    fits: bool,
    /// Changes of these wait for the next start, together with the system.
    held: BTreeSet<String>,
}

impl View {
    /// `apps` are all that the profile names for this computer. `None` if the running system has no set: then all apps are a
    /// part of it.
    fn of(places: &Places, apps: &[String]) -> Option<View> {
        let system = &places.system;
        let maker = sets::maker(system).filter(|_| !sets::is_fixed(system));
        if maker.is_none() && !sets::is_fixed(system) {
            return None;
        }
        let needs = sets::needs(system);
        let (in_system, wanted): (Vec<&String>, Vec<&String>) =
            apps.iter().partition(|app| needs.has(app));
        let wanted: BTreeSet<String> = wanted.into_iter().cloned().collect();
        let set = sets::present(places);
        let fits = match (&maker, &set) {
            (Some(maker), Some(set)) => set.apps.is_empty() || set.is_of(places, maker),
            _ => true,
        };
        let there = set.as_ref().map(|set| set.apps.clone()).unwrap_or_default();
        let held = match builds::apps_that_wait(places) {
            None => BTreeSet::new(),
            // Whatever the owner has changed since then counts at once.
            Some(then) => wanted
                .symmetric_difference(&there)
                .filter(|app| then.contains(app) == wanted.contains(*app))
                .cloned()
                .collect(),
        };
        Some(View {
            in_system: in_system.into_iter().cloned().collect(),
            set: set.map(|set| set.path),
            maker,
            wanted,
            there,
            fits,
            held,
        })
    }

    /// Of the present profile. `None` as well while nobody can read that. Then nothing is wanted, and everything stays.
    fn now(service: &Service) -> Option<View> {
        match service.now() {
            Now::Good(loaded) => View::of(&service.places, &loaded.setup.software.apps),
            _ => None,
        }
    }

    /// Whether an app should be there by now.
    fn aims_at(&self, app: &str) -> bool {
        self.wanted.contains(app) != self.held.contains(app)
    }

    fn aim(&self) -> BTreeSet<String> {
        let all = self.wanted.union(&self.there);
        all.filter(|app| self.aims_at(app)).cloned().collect()
    }

    /// Whether an app is in a set for the running system.
    fn has(&self, app: &str) -> bool {
        self.fits && self.there.contains(app)
    }

    /// What is there and stays there.
    fn stays(&self) -> BTreeSet<String> {
        let there = self.there.iter().filter(|app| self.aims_at(app));
        there.filter(|_| self.fits).cloned().collect()
    }

    /// What a maker wants to know for a set with these apps.
    fn asked(&self, apps: &BTreeSet<String>) -> Vec<String> {
        apps.iter().chain(&self.in_system).cloned().collect()
    }

    /// What another system has to have from its first moment on.
    fn for_the_next(&self, stuck: &BTreeMap<String, Stuck>) -> ForNext {
        let is_there = |app: &&String| self.there.contains(*app) || self.held.contains(*app);
        let there: BTreeSet<String> = self.wanted.iter().filter(is_there).cloned().collect();
        let is_new = |app: &&String| match stuck.get(*app) {
            Some(Stuck::Failed(reason)) => reason.is_unknown_there(),
            _ => false,
        };
        let new = self.wanted.iter().filter(is_new).cloned();
        let all: BTreeSet<String> = new.chain(there.iter().cloned()).collect();
        ForNext {
            there: self.asked(&there),
            all: self.asked(&all),
        }
    }

    /// In words, as if it were the setup of a computer.
    fn differences(&self, setup: &Setup) -> Vec<Difference> {
        let with = |apps: &BTreeSet<String>| {
            let mut setup = setup.clone();
            setup.software.apps = apps.iter().cloned().collect();
            setup
        };
        let mut found = differences(&with(&self.there), &with(&self.wanted));
        for difference in &mut found {
            difference.activation = Activation::Live;
        }
        found
    }
}

/// The apps for a system that takes over, by what is there now. Whatever is missing doesn't hold that up, and comes as soon as it can.
/// Both have the apps that are a part of the system as well.
#[derive(Debug, PartialEq)]
struct ForNext {
    /// Those that are there now. The owner would lose them.
    there: Vec<String>,
    /// The same, and those that the nixpkgs of the running system doesn't know. They come with the next one, if that has them.
    all: Vec<String>,
}

/// All apps that are there: those of the system, which it has `recorded`, and those of the set.
pub fn running(places: &Places, recorded: &[String]) -> Vec<String> {
    let Some(needs) = needs(places) else {
        return recorded.to_vec();
    };
    let own = recorded.iter().filter(|app| needs.has(app)).cloned();
    let set = sets::present(places).map(|set| set.apps);
    let all: BTreeSet<String> = own.chain(set.unwrap_or_default()).collect();
    all.into_iter().collect()
}

/// Which apps are a part of the running system. `None`: all of them, because it is from before there were sets.
pub fn needs(places: &Places) -> Option<NeedsSystem> {
    let system = &places.system;
    let has_sets = sets::is_fixed(system) || sets::maker(system).is_some();
    has_sets.then(|| sets::needs(system))
}

/// Everything in which the wanted apps and those that are there differ, in plain words. Those that are a part of the system
/// are in [`builds::not_active`].
pub fn not_active(places: &Places, loaded: &Loaded) -> Vec<Difference> {
    let view = View::of(places, &loaded.setup.software.apps);
    view.map(|view| view.differences(&loaded.setup))
        .unwrap_or_default()
}

/// The same, and how far each of them is. `system` is what waits for another system.
pub fn pending(service: &Service, loaded: &Loaded, system: &[Pending]) -> Vec<Pending> {
    let Some(view) = View::of(&service.places, &loaded.setup.software.apps) else {
        return Vec::new();
    };
    let now = service.apps.now();
    // How far the next system is, and its snapshot if **Activate** is all that is left to do.
    let with_system = system.first().map(|pending| match pending.state {
        // The app isn't built itself.
        PendingState::Built => (PendingState::Waiting, pending.snapshot.clone()),
        PendingState::Failed => (PendingState::Waiting, None),
        state => (state, None),
    });
    let found = view.differences(&loaded.setup).into_iter();
    found
        .map(|difference| {
            let app = difference.key.trim_start_matches("software.apps.");
            let mut snapshot = None;
            let (state, reason) = match now.why_not(&view, app) {
                _ if view.held.contains(app) => (PendingState::NeedsRestart, None),
                _ if view.maker.is_none() => (PendingState::Failed, Some(never_here())),
                Some(Stuck::Failed(reason)) => match &with_system {
                    // It comes with the next system.
                    Some((state, its)) if reason.is_unknown_there() => {
                        snapshot.clone_from(its);
                        (*state, None)
                    }
                    _ => (PendingState::Failed, Some(reason.clone())),
                },
                Some(Stuck::Stopped | Stuck::ForNetwork) => (PendingState::Waiting, None),
                None if now.is_followed => (PendingState::Building, None),
                None => (PendingState::Waiting, None),
            };
            let (error, log) = reason.map(|reason| (reason.error, reason.log)).unzip();
            Pending {
                difference,
                state,
                snapshot,
                error,
                log: log.flatten(),
            }
        })
        .collect()
}

/// In the live system of an image.
fn never_here() -> Reason {
    Reason::of(Path::new(""), &nix::not_here())
}

// Settling.

/// Sees to it that the wanted apps are there. Never ends.
pub async fn follow(service: Arc<Service>) {
    service.apps.now().is_followed = true;
    loop {
        if let Err(failure) = settle(&service).await {
            tracing::warn!("Nobody knows which apps are missing: {failure}");
        }
        if let Err(failure) = crate::flathub::settle(&service).await {
            tracing::warn!("Nobody knows which apps from Flathub are missing: {failure}");
        }
        if let Err(failure) = crate::file_apps::settle(&service).await {
            tracing::warn!("Nobody knows which apps from files are missing: {failure}");
        }
        service.apps.matter.notified().await;
    }
}

/// What to do next about the difference.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    /// Jobs that nobody needs any more.
    cancel: Vec<String>,
    /// The whole wish is on the disk already.
    set: Option<Set>,
    begin: Vec<What>,
}

/// Whether the profile, the system and the apps are about to change together. Whoever does that brings the set along.
///
/// Until then, everything is as ever, also if a system is built for an hour. Only **Restore** has another profile from
/// its start on, and nobody needs the apps in there for the system from before.
fn is_switching(jobs: &Jobs) -> bool {
    jobs.is_any_running(&["use"]) || jobs.is_any_halfway(SWITCHING)
}

/// What is wanted and what is there, once both belong together. Until then, nothing begins. But a download that nobody wants any more
/// ends right away.
async fn look_when_it_counts(service: &Arc<Service>) -> Result<Option<View>> {
    loop {
        let view = service.apart(|service| Ok(View::now(service))).await?;
        // Asked after the look, because it can have begun meanwhile.
        if !is_switching(&service.jobs) {
            return Ok(view);
        }
        if let Some(view) = view {
            let unwanted = service.apps.now().drop_unwanted(&view);
            for job in unwanted {
                let _ = service.jobs.cancel(&job);
            }
        }
        tokio::select! {
            () = service.jobs.until(|jobs| !is_switching(jobs)) => {}
            () = service.apps.matter.notified() => {}
        }
    }
}

/// Compares what is wanted with what is there, and begins what is missing. Doesn't wait for that.
async fn settle(service: &Arc<Service>) -> Result<()> {
    let apps = &service.apps;
    let view = look_when_it_counts(service).await?;
    let without_a_click = !std::mem::replace(&mut apps.now().has_begun, true);
    let metered = without_a_click && service.is_metered().await;
    let Some(view) = view else {
        return Ok(());
    };
    let plan = service
        .apart(move |service| {
            let places = &service.places;
            let Some(maker) = view.maker.clone() else {
                return Ok(None);
            };
            if let Err(failure) = sets::adopt(places, &maker) {
                tracing::warn!("The apps of the installation may be cleared away: {failure}");
            }
            let lines = sets::lines(places);
            let mut now = service.apps.now();
            // One that broke has said nothing.
            now.going.retain(|going| service.jobs.goes_on(&going.job));
            let known = |apps: &BTreeSet<String>| sets::known(places, &maker, &view.asked(apps));
            let is_here = |app: &str| sets::is_here(&lines, &maker, app);
            let plan = now.plan(&view, &maker, metered, known, is_here);
            Ok(Some((plan, view)))
        })
        .await?;
    let Some((plan, view)) = plan else {
        return Ok(());
    };
    for job in &plan.cancel {
        let _ = service.jobs.cancel(job);
    }
    if let Some(set) = plan.set {
        let _turn = apps.turn.lock().await;
        // Whatever switches has begun meanwhile knows better.
        if !is_switching(&service.jobs)
            && let Err(failure) = move_to(service, &set).await
        {
            // As without room for a link.
            let reason = Reason::of(view.maker.as_deref().unwrap_or(Path::new("")), &failure);
            let open = view.wanted.symmetric_difference(&view.there);
            let mut now = apps.now();
            for app in open.filter(|app| !view.held.contains(*app)) {
                now.stuck.insert(app.clone(), Stuck::Failed(reason.clone()));
            }
            drop(now);
            service.tell(News::Status);
            return Err(failure);
        }
        apps.matter.notify_one();
        return Ok(());
    }
    let is_busy = !plan.begin.is_empty();
    for what in plan.begin {
        begin(service, what);
    }
    apps.step();
    let is_busy = is_busy || !apps.now().going.is_empty();
    get_ahead(service, is_busy).await?;
    // Some may wait now, and nobody else would say so.
    if metered {
        service.tell(News::Status);
    }
    Ok(())
}

impl State {
    /// Why nobody works on an app that is missing, or that should be gone. If the whole set couldn't be made, that is the
    /// reason for every app that has none of its own.
    fn why_not(&self, view: &View, app: &str) -> Option<&Stuck> {
        let whole = self.given_up.as_ref().filter(|known| {
            !view.fits && Some(&known.maker) == view.maker.as_ref() && known.aim == view.aim()
        });
        let own = self.stuck.get(app);
        own.or_else(|| whole.map(|known| &known.why))
    }

    /// `metered` says that every byte costs money, and that nobody has clicked. `known` finds a set that is on the disk, and
    /// `is_here` an app.
    fn plan(
        &mut self,
        view: &View,
        maker: &Path,
        metered: bool,
        known: impl Fn(&BTreeSet<String>) -> Option<Set>,
        is_here: impl Fn(&str) -> bool,
    ) -> Plan {
        if self.is_over {
            return Plan::default();
        }
        let aim = view.aim();
        // A wish that is fulfilled or gone has no history.
        let is_open = |app: &String| match view.fits {
            true => aim.contains(app) != view.there.contains(app),
            false => aim.contains(app),
        };
        self.stuck.retain(|app, stuck| {
            is_open(app) && !matches!(stuck, Stuck::Failed(reason) if reason.maker != maker)
        });
        self.alone.retain(is_open);
        let is_same = |known: &mut GivenUp| known.maker == maker && known.aim == aim;
        self.given_up.take_if(|known| !is_same(known));

        // As far as it goes: without what is stuck, on its way in or out.
        let all = aim.union(&view.there);
        let reach: BTreeSet<String> = all
            .filter(|app| match self.stuck.contains_key(*app) {
                true => view.has(app),
                false => aim.contains(*app),
            })
            .cloned()
            .collect();
        let mut plan = Plan::default();
        for going in &mut self.going {
            let is_needed = match &going.what {
                What::One(app) => view.fits && reach.contains(app) && !view.has(app),
                What::Few { .. } => view.fits,
                What::Whole(whole) => !view.fits && whole.aim == aim,
            };
            if !is_needed && !going.is_dropped {
                going.is_dropped = true;
                plan.cancel.push(going.job.clone());
            }
        }
        if view.fits && reach == view.there {
            return plan;
        }
        if let Some(set) = known(&reach) {
            plan.set = Some(set);
            return plan;
        }
        let going: Vec<&What> = self
            .going
            .iter()
            .filter(|going| !going.is_dropped)
            .map(|going| &going.what)
            .collect();
        if !view.fits {
            if self.given_up.is_some() || !going.is_empty() {
                return plan;
            }
            let missing: BTreeSet<String> = aim.difference(&view.there).cloned().collect();
            if metered {
                self.wait_for_network(missing);
                self.given_up = Some(GivenUp {
                    maker: maker.to_owned(),
                    aim,
                    why: Stuck::ForNetwork,
                });
                return plan;
            }
            plan.begin.push(What::Whole(Whole { aim, missing }));
            return plan;
        }

        let has_job = |app: &String| {
            let mut going = going.iter();
            going.any(|what| matches!(what, What::One(one) if one == app))
        };
        let missing = reach.iter().filter(|app| !view.has(app) && !has_job(app));
        let (here, elsewhere): (Vec<String>, Vec<String>) = missing
            .cloned()
            .partition(|app| is_here(app) && !self.alone.contains(app));
        let out: Vec<String> = view.there.difference(&reach).cloned().collect();
        let is_busy = going.iter().any(|what| matches!(what, What::Few { .. }));
        if !is_busy && !(here.is_empty() && out.is_empty()) {
            plan.begin.push(What::Few { get: here, out });
        }
        if metered {
            self.wait_for_network(elsewhere);
        } else {
            plan.begin.extend(elsewhere.into_iter().map(What::One));
        }
        plan
    }

    /// The jobs of apps that nobody wants any more.
    fn drop_unwanted(&mut self, view: &View) -> Vec<String> {
        let going = self.going.iter_mut().filter(|going| !going.is_dropped);
        let unwanted = going.filter(|going| match &going.what {
            What::One(app) => !view.aims_at(app),
            // They take a moment, or are for all apps.
            What::Few { .. } | What::Whole(_) => false,
        });
        let drop = |going: &mut Going| {
            going.is_dropped = true;
            going.job.clone()
        };
        unwanted.map(drop).collect()
    }

    fn wait_for_network(&mut self, apps: impl IntoIterator<Item = String>) {
        for app in apps {
            self.stuck.insert(app, Stuck::ForNetwork);
        }
    }
}

/// Another network is there, or the computer has woken up. Whatever waited because of the money can go on, if this one costs
/// nothing.
pub async fn network_changed(service: &Arc<Service>) {
    service.notes.network_changed();
    service.firefox.network_changed();
    service.start.network.notify_one();
    crate::first_start::network_changed(service).await;
    let from_flathub = crate::flathub::waits_for_network(service);
    let from_files = crate::file_apps::waits_for_network(service);
    let waits = |now: &State| {
        let mut stuck = now.stuck.values();
        now.ahead_waits || stuck.any(|stuck| *stuck == Stuck::ForNetwork)
    };
    if (!waits(&service.apps.now()) && !from_flathub && !from_files) || service.is_metered().await {
        return;
    }
    let mut now = service.apps.now();
    now.stuck.retain(|_, stuck| *stuck != Stuck::ForNetwork);
    now.given_up = None;
    now.ahead_waits = false;
    drop(now);
    crate::flathub::network_is_free(service);
    crate::file_apps::network_is_free(service);
    service.apps.matter.notify_one();
    service.tell(News::Status);
}

/// `Taking Krita out`
fn words(what: &What) -> String {
    let title = |apps: &[String]| match apps {
        [app] => app_title(app),
        apps => format!("{} apps", apps.len()),
    };
    match what {
        What::One(app) => format!("Getting {} ready", app_title(app)),
        What::Few { get, out } if get.is_empty() => format!("Taking {} out", title(out)),
        What::Few { get, out } if out.is_empty() => format!("Getting {} ready", title(get)),
        What::Few { .. } | What::Whole(_) => "Getting your apps ready".into(),
    }
}

fn begin(service: &Arc<Service>, what: What) {
    let about = match &what {
        What::One(app) => Some(app.clone()),
        What::Few { get, out } => match (&get[..], &out[..]) {
            ([app], []) | ([], [app]) => Some(app.clone()),
            _ => None,
        },
        What::Whole(_) => None,
    };
    let order = Order::new("apps", words(&what)).app(about);
    let (worker, task) = (Arc::clone(service), what.clone());
    // The work looks at this first, so it finds itself in there.
    let mut now = service.apps.now();
    let job = service.jobs.start(order, |job| async move {
        let service = worker;
        let mut maker = None;
        let done = match &task {
            What::One(app) => get_one(&service, &job, app, &mut maker).await,
            What::Few { get, .. } => exchange(&service, &job, get, &mut maker).await,
            What::Whole(_) => get_all(&service, &job, &mut maker).await,
        };
        service
            .apps
            .ended(&job, maker.as_deref(), done.as_ref().err());
        let done = match done {
            // Nothing is wrong. It comes with the next system.
            Err(failure) if is_newer(&service, &failure).await => Ok(Value::Null),
            done => done,
        };
        service.apps.step();
        service.tell(News::Status);
        service.apps.matter.notify_one();
        done.map_err(|failure| Failure {
            text: builds::split(&failure.text).0,
            ..failure
        })
    });
    now.going.push(Going {
        job,
        what,
        is_dropped: false,
    });
}

/// Whether an app is only missing because the running system is older than the profile.
async fn is_newer(service: &Arc<Service>, failure: &Failure) -> bool {
    if !Reason::of(Path::new(""), failure).is_unknown_there() {
        return false;
    }
    let waits = service.apart(|service| {
        let waiting = builds::not_active(&service.places, &*service.loaded()?)?;
        Ok(!waiting.is_empty())
    });
    waits.await.unwrap_or(false)
}

/// Looks at what is wanted and what is there, for a job. It ends if there is nothing left to do for it, such as when the
/// owner doesn't want the app any more, or when another system runs by now.
async fn look(service: &Arc<Service>, maker: &mut Option<PathBuf>) -> Result<(View, PathBuf)> {
    let view = service.apart(|service| Ok(View::now(service))).await?;
    let view = view.ok_or_else(Failure::cancelled)?;
    let its = view.maker.clone().ok_or_else(Failure::cancelled)?;
    *maker = Some(its.clone());
    Ok((view, its))
}

async fn get_one(
    service: &Arc<Service>,
    job: &Handle,
    app: &str,
    maker: &mut Option<PathBuf>,
) -> Result<Value> {
    let mut turn = None;
    loop {
        job.check()?;
        let (view, maker) = look(service, maker).await?;
        if view.has(app) {
            return Ok(Value::Null);
        }
        if !view.fits || !view.aims_at(app) {
            return Err(Failure::cancelled());
        }
        // With many at once, others arrive while this one waits for its turn. So it looks once more then. A set for what was
        // there before would be made for nothing.
        let Some(turn) = turn.take() else {
            let next = async { Ok(service.apps.working_out.lock().await) };
            turn = Some(job.unless_cancelled(next).await?);
            continue;
        };
        let mut apps = view.stays();
        apps.insert(app.to_owned());
        apps.extend(arrived(service, &view, &maker).await?);
        let apps = view.asked(&apps);
        let set = make_in_turn(service, job, &maker, &apps, Line::Stands, turn).await?;
        // If the link leads somewhere else by now, everything is on the disk, and the next round is a short one.
        move_from(service, job, &view, &set).await?;
    }
}

/// The apps that are on the disk by now and still aren't there, because the link has moved while a set with them was made.
/// Whoever makes the next set takes all of them along, or each of them would have to make one more.
async fn arrived(service: &Arc<Service>, view: &View, maker: &Path) -> Result<BTreeSet<String>> {
    let (mut apps, there) = (view.aim(), view.stays());
    let maker = maker.to_owned();
    let find = service.apart(move |service| {
        let lines = sets::lines(&service.places);
        let now = service.apps.now();
        apps.retain(|app| {
            let is_free = !now.stuck.contains_key(app) && !now.alone.contains(app);
            is_free && !there.contains(app) && sets::is_here(&lines, &maker, app)
        });
        Ok(apps)
    });
    find.await
}

/// Takes out what isn't wanted any more, and brings these back.
async fn exchange(
    service: &Arc<Service>,
    job: &Handle,
    get: &[String],
    maker: &mut Option<PathBuf>,
) -> Result<Value> {
    loop {
        job.check()?;
        let (view, maker) = look(service, maker).await?;
        if !view.fits {
            return Err(Failure::cancelled());
        }
        let mut apps = view.stays();
        apps.extend(get.iter().filter(|app| view.aims_at(app)).cloned());
        if apps == view.there {
            return Ok(Value::Null);
        }
        let set = make(service, job, &maker, &view.asked(&apps), Line::Goes).await?;
        move_from(service, job, &view, &set).await?;
    }
}

/// Makes the whole set for the running system, because the one that is there is for another. If some apps can't be had, it
/// goes on without them.
async fn get_all(
    service: &Arc<Service>,
    job: &Handle,
    maker: &mut Option<PathBuf>,
) -> Result<Value> {
    loop {
        job.check()?;
        let (view, maker) = look(service, maker).await?;
        if view.fits {
            return Ok(Value::Null);
        }
        let mut apps = view.aim();
        apps.retain(|app| !service.apps.now().stuck.contains_key(app));
        match make(service, job, &maker, &view.asked(&apps), Line::Goes).await {
            Ok(set) => {
                move_from(service, job, &view, &set).await?;
            }
            Err(failure) if somebody_is_to_blame(&failure) => {
                let blamed = blame(service, job, &maker, &apps, &view.in_system).await?;
                if blamed.is_empty() {
                    return Err(failure);
                }
                let mut now = service.apps.now();
                for (app, failure) in blamed {
                    let reason = Reason::of(&maker, &failure);
                    now.stuck.insert(app, Stuck::Failed(reason));
                }
            }
            Err(failure) => return Err(failure),
        }
    }
}

/// Moves the link, if everything still is as it was in `view`. Waits for whoever switches to another system.
async fn move_from(service: &Arc<Service>, job: &Handle, view: &View, set: &Set) -> Result<()> {
    loop {
        let others = async {
            service.jobs.until(|jobs| !is_switching(jobs)).await;
            Ok(())
        };
        job.unless_cancelled(others).await?;
        let _turn = service.apps.turn.lock().await;
        if is_switching(&service.jobs) {
            continue;
        }
        job.check()?;
        let now = service.apart(|service| Ok(View::now(service))).await?;
        let is_the_same = now.is_some_and(|now| {
            (&now.maker, &now.set) == (&view.maker, &view.set)
                && set.apps.iter().all(|app| now.aims_at(app))
        });
        if is_the_same {
            move_to(service, set).await?;
        }
        return Ok(());
    }
}

/// Moves the link, and tells everybody who has to know. Only for whoever has the [turn](Apps::turn).
async fn move_to(service: &Arc<Service>, set: &Set) -> Result<()> {
    let to = set.clone();
    let (before, moved) = service
        .apart(move |service| {
            let before = sets::present(&service.places);
            let moved = sets::move_to(&service.places, &to)?;
            Ok((before, moved))
        })
        .await?;
    if !moved {
        return Ok(());
    }
    if set.has_services() || before.is_some_and(|before| before.has_services()) {
        let told = tokio::time::timeout(OTHERS_READ, tell_others(service)).await;
        if let Ok(Err(error)) = told {
            tracing::info!("Services of apps may only be found after the next sign-in: {error}");
        }
    }
    // Whoever follows the versions of this computer finds here that the present one has all of its apps.
    service.apps.step();
    service.tell(News::Status);
    Ok(())
}

/// The message bus and the owner's service manager read their files once, and not again when the link moves.
async fn tell_others(service: &Service) -> Result<()> {
    let bus = service.session_bus()?;
    let reads = async {
        let names = zbus::fdo::DBusProxy::new(bus).await?;
        names.reload_config().await.map_err(zbus::Error::from)
    };
    let read = reads.await;
    let name = "org.freedesktop.systemd1";
    bus.call_method(
        Some(name),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "Reload",
        &(),
    )
    .await?;
    Ok(read?)
}

// Making sets.

/// Whether something large stands in line behind other downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    /// One app of several, or something that nobody has asked for yet.
    Stands,
    /// Somebody waits for a system, or for nearly nothing.
    Goes,
}

/// Works a set out and puts it together, unless it is there. From then on, all of it is on the disk, and its root keeps it. `apps`
/// are all of a profile.
async fn make(
    service: &Arc<Service>,
    job: &Handle,
    maker: &Path,
    apps: &[String],
    line: Line,
) -> Result<Set> {
    let next = async { Ok(service.apps.working_out.lock().await) };
    let turn = job.unless_cancelled(next).await?;
    make_in_turn(service, job, maker, apps, line, turn).await
}

/// The same for whoever has the turn to work a set out. The next one gets it as soon as that is done.
async fn make_in_turn(
    service: &Arc<Service>,
    job: &Handle,
    maker: &Path,
    apps: &[String],
    line: Line,
    turn: tokio::sync::MutexGuard<'_, ()>,
) -> Result<Set> {
    let (its_maker, its_apps) = (maker.to_owned(), apps.to_vec());
    let find = service.apart(move |service| {
        let places = &service.places;
        let key = sets::key(&its_maker, &its_apps);
        // In this order, because it goes from here to there.
        let nearly = service.apps.nearly().get(&key).cloned();
        let set = sets::known(places, &its_maker, &its_apps);
        if set.is_none() {
            sets::ready_for_roots(places)?;
        }
        Ok((set, nearly, sets::present(places)))
    });
    let (known, nearly, present) = find.await?;
    if let Some(set) = known {
        return Ok(set);
    }
    let key = sets::key(maker, apps);
    if let Some(set) = nearly {
        drop(turn);
        let kept = service.apart(move |service| {
            sets::keep(&service.places, &key, &set)?;
            Ok(set)
        });
        return job.unless_cancelled(kept).await;
    }
    let nix = nix::nix(&service.places)?;
    let plan = job.unless_cancelled(async {
        let _turn = turn;
        let present = present.as_ref().map(|set| &*set.path);
        let plan = nix.work_out_set(maker, apps, present).await;
        plan.map_err(in_words)
    });
    let plan = plan.await?;
    let draft = sets::draft(&service.places, &key);
    let built = job.unless_cancelled(async {
        let _place = match line {
            Line::Stands => service.apps.downloads.acquire().await.ok(),
            Line::Goes => None,
        };
        let built = nix.build_set(&plan, Some(&draft), |now| {
            // How the links are put together matters to nobody.
            if !now.text.contains(" doma-") {
                job.say(now.text, now.percent);
                service.apps.step();
            }
        });
        built.await.map_err(in_words)
    });
    let path = built.await?;
    let (maker, apps) = (maker.to_owned(), apps.to_vec());
    let kept = service.apart(move |service| {
        let set = Set::at(&path).ok_or_else(|| {
            Failure::failed("Nix has made something else than a set of apps. Nothing has changed.")
        })?;
        // First, so whoever makes the next set takes these apps along, and doesn't wait for the disk before.
        service.apps.nearly().insert(key.clone(), set.clone());
        // Without it, the set is only cleared away at another time.
        if let Err(failure) = sets::is_made(&service.places, &maker, &apps, &set) {
            tracing::warn!("{failure}");
        }
        let kept = sets::keep(&service.places, &key, &set);
        service.apps.nearly().remove(&key);
        kept.map(|()| set)
    });
    job.unless_cancelled(kept).await
}

/// What Nix says, and what that means for the owner.
pub(crate) fn in_words(error: doma_activation_helper::error::Error) -> Failure {
    let text = error.to_string();
    match trial::of_nix(error.clone()) {
        Trouble::Offline(_) => Failure::new(
            "not-reachable",
            format!(
                "The download broke off. Nothing has changed, and what has arrived is kept.\n\n{text}"
            ),
        ),
        Trouble::Full => Failure::new(
            "disk-full",
            format!("The disk is full. Nothing has changed.\n\n{text}"),
        ),
        _ => error.into(),
    }
}

/// Whether a set can work without one of its apps. Without a network or room on the disk, none of them can be had.
fn somebody_is_to_blame(failure: &Failure) -> bool {
    failure.code == "build-failed"
}

/// Which of these apps can't be had, each by itself, and why.
async fn blame(
    service: &Arc<Service>,
    job: &Handle,
    maker: &Path,
    apps: &BTreeSet<String>,
    in_system: &[String],
) -> Result<Vec<(String, Failure)>> {
    let nix = nix::nix(&service.places)?;
    let mut blamed = Vec::new();
    let mut plans = Vec::new();
    for app in apps {
        let mut alone = in_system.to_vec();
        alone.push(app.clone());
        let plan = job.unless_cancelled(async {
            let _one = service.apps.working_out.lock().await;
            let plan = nix.work_out_set(maker, &alone, None).await;
            plan.map_err(in_words)
        });
        match plan.await {
            Ok(plan) => plans.push((app, plan)),
            Err(failure) if somebody_is_to_blame(&failure) => blamed.push((app.clone(), failure)),
            Err(failure) => return Err(failure),
        }
    }
    if !blamed.is_empty() {
        return Ok(blamed);
    }
    for (app, plan) in plans {
        let built = job.unless_cancelled(async {
            let _place = service.apps.downloads.acquire().await;
            let built = nix.build_set(&plan, None, |now| job.say(now.text, now.percent));
            built.await.map_err(in_words)
        });
        match built.await {
            Ok(_) => {}
            Err(failure) if somebody_is_to_blame(&failure) => blamed.push((app.clone(), failure)),
            Err(failure) => return Err(failure),
        }
    }
    Ok(blamed)
}

async fn make_for_the_next(
    service: &Arc<Service>,
    job: &Handle,
    maker: &Path,
    apps: &ForNext,
    line: Line,
) -> Result<Set> {
    match make(service, job, maker, &apps.all, line).await {
        Err(failure) if apps.all != apps.there && somebody_is_to_blame(&failure) => {
            tracing::warn!("The new system starts without an app that is new: {failure}");
            make(service, job, maker, &apps.there, line).await
        }
        made => made,
    }
}

/// Which apps a system has to have when it takes over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exactly {
    /// All that are named, as in a version from History.
    These,
    /// All that can be had, as in a setup that was opened. An app that is there now is never lost.
    AllButTheBroken,
    /// Those that are there now, see [`ForNext`].
    WhatIsThere,
}

/// The set of apps for a system that is about to take over, as a part of the job that switches to it. That comes before
/// anything has changed, while the job can still be cancelled. `apps` are all of the profile.
///
/// `None` if the link can stay as it is: the system has its apps inside, or it goes with the set that is there.
pub async fn for_system(
    service: &Arc<Service>,
    job: &Handle,
    system: &Path,
    apps: &[String],
    exactly: Exactly,
) -> Result<Option<Set>> {
    let (its_system, its_apps) = (system.to_owned(), apps.to_vec());
    let find = service.apart(move |service| {
        let places = &service.places;
        let Some(maker) = sets::maker(&its_system) else {
            return Ok(None);
        };
        let view = View::of(places, &its_apps);
        let next = view.map(|view| view.for_the_next(&service.apps.now().stuck));
        let known = sets::known(places, &maker, &its_apps);
        let present = sets::present(places);
        let fits = present
            .as_ref()
            .is_some_and(|set| set.is_of(places, &maker));
        Ok(Some((maker, known, present, fits, next)))
    });
    let Some((maker, known, present, fits, next)) = find.await? else {
        return Ok(None);
    };
    if known.is_some() {
        return Ok(known);
    }
    if exactly == Exactly::WhatIsThere {
        if fits {
            return Ok(None);
        }
        // Without this, the running system has all apps in it, and so has the next one.
        if let Some(next) = next {
            let made = make_for_the_next(service, job, &maker, &next, Line::Goes);
            return made.await.map(Some);
        }
    }
    let failure = match make(service, job, &maker, apps, Line::Goes).await {
        Err(failure) if exactly != Exactly::These && somebody_is_to_blame(&failure) => failure,
        done => return done.map(Some),
    };
    let needs = sets::needs(system);
    let (in_system, others): (Vec<String>, Vec<String>) =
        apps.iter().cloned().partition(|app| needs.has(app));
    let mut others: BTreeSet<String> = others.into_iter().collect();
    let blamed = blame(service, job, &maker, &others, &in_system).await?;
    if blamed.is_empty() {
        return Err(failure);
    }
    for (app, failure) in blamed {
        if present.as_ref().is_some_and(|set| set.apps.contains(&app)) {
            // It would be gone, and nobody has asked for that.
            return Err(failure);
        }
        tracing::warn!("The new system starts without {app}: {failure}");
        others.remove(&app);
    }
    let apps: Vec<String> = others.into_iter().chain(in_system).collect();
    make(service, job, &maker, &apps, Line::Goes)
        .await
        .map(Some)
}

/// The set for a version that isn't the present one, so that somebody can choose it before the next start. Nobody waits for it, and
/// nobody sees it. `apps` are all of that version.
pub async fn for_later(service: &Arc<Service>, maker: &Path, apps: &[String]) -> Result<Set> {
    let nobody = Handle::nobodys(&service.jobs);
    make(service, &nobody, maker, apps, Line::Stands).await
}

/// Nobody else moves the link as long as this is held.
pub async fn turn(service: &Arc<Service>) -> tokio::sync::MutexGuard<'_, ()> {
    service.apps.turn.lock().await
}

/// After the system: lets its set count. Only for whoever has the [`turn`].
pub async fn take(service: &Arc<Service>, set: Option<&Set>) -> Result<()> {
    let moved = match set {
        Some(set) => move_to(service, set).await,
        None => Ok(()),
    };
    service.firefox.is_another();
    // Whatever is left to do, also if this didn't work.
    service.apps.matter.notify_one();
    moved
}

/// Makes the set for a system that is still to come: one that is built, or that waits for a restart. So its first moment has
/// the apps of this one. Nobody has asked for it, so nobody sees it, and it downloads nothing where that costs money. If `is_busy`,
/// something that the owner waits for goes first. What nobody needs any more ends in any case.
async fn get_ahead(service: &Arc<Service>, is_busy: bool) -> Result<()> {
    let find = service.apart(|service| {
        let Now::Good(loaded) = service.now() else {
            return Ok(None);
        };
        let places = &service.places;
        let wanted = &loaded.setup.software.apps;
        let Some(view) = View::of(places, wanted) else {
            return Ok(None);
        };
        let apps = view.for_the_next(&service.apps.now().stuck);
        let running = sets::maker(&places.system);
        let systems = builds::still_to_come(service, &loaded)?.into_iter();
        let makers = systems.filter_map(|system| sets::maker(&system));
        let makers: Vec<PathBuf> = makers
            .filter(|maker| Some(maker) != running.as_ref())
            .collect();
        let is_there = |maker: &Path| {
            let mut sets = [wanted, &apps.all].into_iter();
            sets.any(|apps| sets::known(places, maker, apps).is_some())
        };
        let next = makers.iter().find(|maker| !is_there(maker)).cloned();
        Ok(Some(ToCome { makers, next, apps }))
    });
    let Some(to_come) = find.await? else {
        return Ok(());
    };
    let (old, is_enough) = {
        let mut now = service.apps.now();
        let old = now.ahead.take_if(|ahead| !ahead.is_right(&to_come));
        (old, now.is_over || now.ahead.is_some())
    };
    if let Some(old) = old {
        old.stop.stop();
    }
    let ToCome { next, apps, .. } = to_come;
    let Some(maker) = next.filter(|_| !is_busy && !is_enough) else {
        return Ok(());
    };
    if service.is_metered().await {
        service.apps.now().ahead_waits = true;
        return Ok(());
    }
    let nobody = Handle::nobodys(&service.jobs);
    service.apps.now().ahead = Some(Ahead {
        maker: maker.clone(),
        apps: apps.all.iter().cloned().collect(),
        stop: nobody.stop.clone(),
        goes_on: true,
    });
    let service = Arc::clone(service);
    tokio::spawn(async move {
        let _beside = service.jobs.beside();
        let made = make_for_the_next(&service, &nobody, &maker, &apps, Line::Stands).await;
        if nobody.stop.is_set() {
            return;
        }
        if let Err(failure) = made {
            tracing::warn!("The apps for the next system aren't there yet: {failure}");
        }
        if let Some(ahead) = &mut service.apps.now().ahead {
            ahead.goes_on = false;
        }
        // There may be another one.
        service.apps.matter.notify_one();
    });
    Ok(())
}

// Asked for.

/// Which of these changes install or remove an app at once, on this computer. Whoever isn't trusted needs the owner's yes for
/// them, because no **Activate** comes later that would ask.
pub fn at_once(places: &Places, changes: Vec<Difference>) -> Vec<Difference> {
    let Some(needs) = needs(places) else {
        return Vec::new();
    };
    let is_one = |change: &Difference| {
        let app = change.key.strip_prefix("software.apps.");
        app.is_some_and(|app| !needs.has(app))
    };
    changes.into_iter().filter(is_one).collect()
}

/// What a program wants, for the question. `install Blender`
pub fn in_the_question(changes: &[Difference]) -> String {
    let verb = |change: &Difference| match change.text.ends_with(" removed") {
        true => "remove",
        false => "install",
    };
    match changes {
        [one] => {
            let app = one.key.trim_start_matches("software.apps.");
            format!("{} {}", verb(one), app_title(app))
        }
        all if all.iter().all(|one| verb(one) == "install") => "install apps".into(),
        all if all.iter().all(|one| verb(one) == "remove") => "remove apps".into(),
        _ => "install and remove apps".into(),
    }
}

/// Whatever failed or was stopped is tried once more, whatever it costs. The next status has it on its way. Only an app that the
/// nixpkgs of the running system doesn't have won't be in there the next time either.
pub fn ask(service: &Service) {
    let mut now = service.apps.now();
    now.stuck
        .retain(|_, stuck| matches!(stuck, Stuck::Failed(reason) if reason.is_unknown_there()));
    now.alone.clear();
    now.given_up = None;
    now.ahead.take_if(|ahead| !ahead.goes_on);
    now.has_begun = true;
    drop(now);
    service.apps.matter.notify_one();
    service.tell(News::Status);
}

/// What a job says that waits for everything. `None` if there is nothing to wait for.
fn words_for_all(view: &View) -> Option<String> {
    let get: Vec<String> = view.wanted.difference(&view.there).cloned().collect();
    let out: Vec<String> = view.there.difference(&view.wanted).cloned().collect();
    match (&get[..], &out[..]) {
        ([], []) if view.fits => None,
        ([_], []) | ([], [_, ..]) => Some(words(&What::Few { get, out })),
        // All of them can be there, but for another system.
        _ => Some("Getting your apps ready".into()),
    }
}

/// A job that ends when each missing app is there or has failed, or `None` if none is missing. For whoever asks for a build:
/// an older window waits for that kind of job, and so does `doma profile build`.
pub async fn wait_for_all(service: &Arc<Service>, loaded: &Arc<Loaded>) -> Result<Option<String>> {
    let its = Arc::clone(loaded);
    let find = service.apart(move |service| {
        let apps = &its.setup.software.apps;
        Ok(View::of(&service.places, apps))
    });
    let Some(view) = find.await? else {
        return Ok(None);
    };
    let Some(text) = words_for_all(&view) else {
        return Ok(None);
    };
    ask(service);
    let order = Order::new("build", text).about("apps");
    let service = Arc::clone(service);
    let id = Arc::clone(&service.jobs).start(order, |job| async move {
        let waiting = wait(&service, &job);
        let stopped = job.stop.set();
        tokio::select! {
            done = waiting => done,
            () = stopped => {
                // Whoever stops this one means the apps.
                let going = service.apps.now().going.clone();
                for going in going {
                    let _ = service.jobs.cancel(&going.job);
                }
                Err(Failure::cancelled())
            }
        }
    });
    Ok(Some(id))
}

async fn wait(service: &Arc<Service>, job: &Handle) -> Result<Value> {
    let mut steps = service.apps.steps.subscribe();
    loop {
        steps.borrow_and_update();
        if service.apps.now().is_over {
            return Err(Failure::cancelled());
        }
        if !service.apps.now().is_followed {
            settle(service).await?;
        }
        let find = service.apart(|service| {
            let loaded = service.loaded()?;
            let view = View::of(&service.places, &loaded.setup.software.apps);
            Ok((pending(service, &loaded, &[]), view))
        });
        let (pending, view) = find.await?;
        let fits = view.as_ref().is_none_or(|view| view.fits);
        let why_not = |one: &Pending| {
            let app = one.difference.key.trim_start_matches("software.apps.");
            service.apps.now().why_not(view.as_ref()?, app).cloned()
        };
        let given_up = service
            .apps
            .now()
            .given_up
            .as_ref()
            .map(|known| known.why.clone());
        let is_on_its_way = |one: &Pending| match one.state {
            PendingState::Building => true,
            // Nobody has looked yet.
            PendingState::Waiting => why_not(one).is_none(),
            _ => false,
        };
        if (fits || given_up.is_some()) && !pending.iter().any(is_on_its_way) {
            if let Some(Stuck::Failed(reason)) = given_up {
                return Err(Failure::new(reason.code, reason.error));
            }
            let failed = pending.iter().find(|one| one.state == PendingState::Failed);
            if let Some(failed) = failed {
                let code = match why_not(failed) {
                    Some(Stuck::Failed(reason)) => reason.code,
                    _ => "unavailable".into(),
                };
                return Err(Failure::new(code, failed.error.clone().unwrap_or_default()));
            }
            // Somebody has stopped the last one.
            let is_stopped = |one: &Pending| one.state == PendingState::Waiting;
            return match pending.iter().any(is_stopped) {
                true => Err(Failure::cancelled()),
                false => Ok(json!({"snapshot": null})),
            };
        }
        let first = service
            .apps
            .now()
            .going
            .first()
            .map(|going| going.job.clone());
        if let Some(first) = first.and_then(|first| service.jobs.get(&first).ok()) {
            job.say(first.text, first.percent);
        }
        let _ = steps.changed().await;
    }
}

/// Ends everything in here, because another service takes over. That one finds what is still wanted.
pub fn make_room(service: &Service) {
    let mut now = service.apps.now();
    now.is_over = true;
    for going in &mut now.going {
        going.is_dropped = true;
    }
    let going = now.going.clone();
    let ahead = now.ahead.take();
    drop(now);
    for going in going {
        let _ = service.jobs.cancel(&going.job);
    }
    if let Some(ahead) = ahead {
        ahead.stop.stop();
    }
    service.apps.step();
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAKER: &str = "/nix/store/a-make-apps.nix";

    fn names(apps: &[&str]) -> BTreeSet<String> {
        apps.iter().map(|app| (*app).into()).collect()
    }

    fn view(wanted: &[&str], there: &[&str]) -> View {
        View {
            maker: Some(MAKER.into()),
            in_system: vec!["steam".into()],
            wanted: names(wanted),
            there: names(there),
            set: Some("/nix/store/b-doma-apps".into()),
            fits: true,
            held: BTreeSet::new(),
        }
    }

    impl State {
        /// With only these apps on the disk, and no other set.
        fn next(&mut self, view: &View, here: &[&str]) -> Plan {
            self.plan(
                view,
                Path::new(MAKER),
                false,
                |_| None,
                |app| here.contains(&app),
            )
        }

        fn begin(&mut self, job: &str, what: What) {
            self.going.push(Going {
                job: job.into(),
                what,
                is_dropped: false,
            });
        }
    }

    fn one(app: &str) -> What {
        What::One(app.into())
    }

    fn few(get: &[&str], out: &[&str]) -> What {
        let list = |apps: &[&str]| apps.iter().map(|app| (*app).into()).collect();
        What::Few {
            get: list(get),
            out: list(out),
        }
    }

    fn given_up(aim: &[&str]) -> GivenUp {
        GivenUp {
            maker: MAKER.into(),
            aim: names(aim),
            why: failed("boom"),
        }
    }

    fn failed(why: &str) -> Stuck {
        Stuck::Failed(Reason::of(
            Path::new(MAKER),
            &Failure::new("build-failed", why),
        ))
    }

    #[test]
    fn each_app_has_a_job_and_what_needs_no_download_goes_together() {
        let mut state = State::default();
        let there = view(&["a"], &["a"]);
        assert_eq!(state.next(&there, &[]), Plan::default());

        let wish = view(&["a", "b", "c", "d"], &["a", "x", "y"]);
        let plan = state.next(&wish, &["d"]);
        let all = [few(&["d"], &["x", "y"]), one("b"), one("c")];
        assert_eq!(plan.begin, all);
        for (at, what) in plan.begin.into_iter().enumerate() {
            state.begin(&format!("job-{at}"), what);
        }
        assert_eq!(state.next(&wish, &["d"]), Plan::default(), "all are begun");
        // One of them isn't wanted any more, and another one is.
        let plan = state.next(&view(&["a", "c", "d", "e"], &["a", "x", "y"]), &["d"]);
        assert_eq!(
            (plan.cancel, plan.begin),
            (vec!["job-1".into()], vec![one("e")])
        );
    }

    #[test]
    fn a_failure_stays_as_long_as_the_wish() {
        let mut state = State::default();
        state.stuck.insert("b".into(), failed("boom"));
        let wish = view(&["a", "b"], &["a"]);
        assert_eq!(state.next(&wish, &[]), Plan::default());
        // Others don't care.
        let more = view(&["a", "b", "c"], &["a"]);
        assert_eq!(state.next(&more, &[]).begin, [one("c")]);
        assert_eq!(state.next(&view(&["a"], &["a"]), &[]), Plan::default());
        assert_eq!(state.next(&wish, &[]).begin, [one("b")], "a new wish");

        // Another system can have it.
        state.stuck.insert("b".into(), failed("boom"));
        let other = Path::new("/nix/store/c-make-apps.nix");
        let plan = state.plan(&wish, other, false, |_| None, |_| false);
        assert_eq!(plan.begin, [one("b")]);

        // One that couldn't be taken out stays, and is no reason to do nothing else.
        let mut state = State::default();
        state.stuck.insert("x".into(), failed("boom"));
        let wish = view(&["a", "b"], &["a", "x"]);
        assert_eq!(state.next(&wish, &[]).begin, [one("b")]);
    }

    #[test]
    fn a_set_for_another_system_is_made_anew_as_a_whole() {
        let mut state = State::default();
        let mut wish = view(&["a", "b"], &["a"]);
        wish.fits = false;
        state.begin("job-1", one("b"));
        let plan = state.next(&wish, &["b"]);
        let whole = |aim: &[&str], missing: &[&str]| {
            What::Whole(Whole {
                aim: names(aim),
                missing: names(missing),
            })
        };
        let both = whole(&["a", "b"], &["b"]);
        assert_eq!(
            (plan.cancel, &plan.begin),
            (vec!["job-1".into()], &vec![both.clone()])
        );
        state.begin("job-2", both);
        assert_eq!(state.next(&wish, &[]), Plan::default());
        // It ends without anything, as without a network.
        state.going.clear();
        state.given_up = Some(given_up(&["a", "b"]));
        assert_eq!(state.next(&wish, &[]), Plan::default());
        wish.wanted = names(&["a", "c"]);
        let plan = state.next(&wish, &[]);
        assert_eq!(plan.begin, [whole(&["a", "c"], &["c"])]);
        // That is the reason for all that it was about, also for an app that should go, and for no other wish.
        state.given_up = Some(given_up(&["c"]));
        wish.wanted = names(&["c"]);
        assert_eq!(state.next(&wish, &[]), Plan::default());
        assert_eq!(state.why_not(&wish, "a"), Some(&failed("boom")));
        wish.wanted = names(&["a", "c"]);
        assert_eq!(state.why_not(&wish, "c"), None);
        // Even if there is a set without any app.
        state.given_up = Some(given_up(&["a", "c"]));
        let empty = |apps: &BTreeSet<String>| apps.is_empty().then(Set::default);
        let plan = state.plan(&wish, Path::new(MAKER), false, empty, |_| false);
        assert_eq!(plan, Plan::default());
        // Nothing in there has to be for this system.
        assert_eq!(state.next(&view(&["a"], &[]), &[]).begin, [one("a")]);
    }

    #[test]
    fn what_is_made_ahead_goes_on_as_long_as_it_is_of_use() {
        let mut state = State::default();
        let mut wish = view(&["a", "b", "c", "d"], &["a", "x"]);
        wish.held = names(&["b"]);
        let unknown = failed("nixpkgs has no package named \"c\".");
        state.stuck.insert("c".into(), unknown);
        state.stuck.insert("d".into(), failed("boom"));
        let apps = wish.for_the_next(&state.stuck);
        assert_eq!(apps.there, ["a", "b", "steam"]);
        assert_eq!(apps.all, ["a", "b", "c", "steam"]);
        state.stuck.insert("c".into(), Stuck::Stopped);
        assert_eq!(wish.for_the_next(&state.stuck).all, ["a", "b", "steam"]);

        let mut to_come = ToCome {
            makers: vec!["/nix/store/c-make-apps.nix".into()],
            next: Some("/nix/store/c-make-apps.nix".into()),
            apps,
        };
        let mut ahead = Ahead {
            maker: "/nix/store/c-make-apps.nix".into(),
            apps: names(&["a", "b", "steam"]),
            stop: Stop::default(),
            goes_on: true,
        };
        assert!(ahead.is_right(&to_come));
        ahead.goes_on = false;
        assert!(!ahead.is_right(&to_come), "there is more to get by now");
        ahead.apps.insert("c".into());
        assert!(ahead.is_right(&to_come), "once is enough");
        ahead.goes_on = true;
        to_come.apps = wish.for_the_next(&state.stuck);
        assert!(!ahead.is_right(&to_come), "nobody wants c any more");
        ahead.apps.remove("c");
        to_come.makers.clear();
        assert!(!ahead.is_right(&to_come), "the update was taken back");
    }

    #[test]
    fn a_known_set_needs_no_job() {
        let mut state = State::default();
        state.stuck.insert("c".into(), failed("boom"));
        let set = Set::default();
        let wish = view(&["a", "b", "c"], &["a", "x"]);
        let known = |apps: &BTreeSet<String>| (*apps == names(&["a", "b"])).then(|| set.clone());
        let plan = state.plan(&wish, Path::new(MAKER), true, known, |_| false);
        assert_eq!((plan.set, plan.begin), (Some(set.clone()), Vec::new()));
    }

    #[test]
    fn what_waits_for_the_next_start_stays_until_then() {
        // A Return has brought back a profile with a and b, and the computer still runs a version with x.
        let mut wish = view(&["a", "b"], &["a", "x"]);
        wish.held = names(&["b", "x"]);
        assert_eq!(wish.aim(), names(&["a", "x"]));
        let mut state = State::default();
        assert_eq!(state.next(&wish, &["b"]), Plan::default());
        // Whatever the owner does after that counts at once.
        wish.wanted.insert("c".into());
        assert_eq!(state.next(&wish, &[]).begin, [one("c")]);
    }

    #[test]
    fn nothing_is_downloaded_for_money_without_a_click() {
        let mut state = State::default();
        let wish = view(&["a", "b", "c"], &["x"]);
        let maker = Path::new(MAKER);
        let plan = state.plan(&wish, maker, true, |_| None, |app| app == "c");
        assert_eq!(plan.begin, [few(&["c"], &["x"])]);
        assert_eq!(state.stuck.get("a"), Some(&Stuck::ForNetwork));
        assert!(!state.stuck.contains_key("c"));
        let mut state = State::default();
        let mut other = wish;
        other.fits = false;
        let plan = state.plan(&other, maker, true, |_| None, |_| false);
        assert_eq!(plan, Plan::default());
        assert!(state.given_up.is_some());
    }

    #[test]
    fn a_job_says_what_it_does() {
        assert_eq!(words(&one("blender")), "Getting Blender ready");
        assert_eq!(words(&few(&["krita"], &[])), "Getting Krita ready");
        assert_eq!(words(&few(&[], &["krita"])), "Taking Krita out");
        assert_eq!(words(&few(&[], &["krita", "gimp"])), "Taking 2 apps out");
        assert_eq!(
            words(&few(&["krita"], &["gimp"])),
            "Getting your apps ready"
        );

        // So does one that waits for all of them.
        let waits = |wanted: &[&str], there: &[&str]| words_for_all(&view(wanted, there));
        assert_eq!(waits(&["krita"], &["krita"]), None);
        let says = |wanted: &[&str], there: &[&str]| waits(wanted, there).unwrap();
        assert_eq!(says(&["krita"], &[]), "Getting Krita ready");
        assert_eq!(says(&[], &["krita"]), "Taking Krita out");
        assert_eq!(says(&[], &["krita", "gimp"]), "Taking 2 apps out");
        assert_eq!(says(&["krita", "gimp"], &[]), "Getting your apps ready");
        assert_eq!(says(&["krita"], &["gimp"]), "Getting your apps ready");
    }

    #[test]
    fn a_question_says_what_a_program_wants() {
        let change = |app: &str, did: &str| Difference {
            key: format!("software.apps.{app}"),
            text: format!("{} {did}", app_title(app)),
            activation: Activation::Live,
            sensitive: false,
            computers: Vec::new(),
        };
        let (blender, krita) = (change("blender", "installed"), change("krita", "removed"));
        assert_eq!(
            in_the_question(std::slice::from_ref(&blender)),
            "install Blender"
        );
        assert_eq!(
            in_the_question(std::slice::from_ref(&krita)),
            "remove Krita"
        );
        assert_eq!(
            in_the_question(&[blender, krita]),
            "install and remove apps"
        );
    }
}
