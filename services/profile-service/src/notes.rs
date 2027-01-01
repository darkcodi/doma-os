//! Which system and which set of apps each version had here, and what the menu before the start offers because of that
//! (docs/ARCHITECTURE.md).
//!
//! A version alone doesn't lead to a system: Wi-Fi, the keyboard and the account are those of today, whichever version is
//! built. After one new network, every older version leads to a system that was never built. So this writes down what is true
//! while it is true: each version gets a number and a **note** with its system and its set, as soon as both are there. The
//! number is what the menu hands to the next start (see [`crate::start`]).
//!
//! `versions.json` in the state folder:
//!
//! ```text
//! next       the number that the next note gets. None is ever given twice
//! waiting    versions of the branch without a note, because their system or their apps aren't there yet
//! notes      number, commit, system, set, name, and when it was made
//! sent       what the activation helper was told last
//! seen       the last version of the branch at the last look. Whatever comes on top of it is new
//! looked     what the last look at those that are waiting was about, so that nobody works that out again for nothing
//! ```
//!
//! The number 0 is the computer as it was left, if no version is just that. The menu has a line for it, and it has no note.

use crate::builds::{self, Keys};
use crate::desktop::SWITCHING;
use crate::error::{Failure, Result};
use crate::layers;
use crate::places::{Places, boot};
use crate::service::{Now, Service};
use crate::sets::{self, Set};
use crate::visits::{LOOKED_AT, Origin, first_line, leads_of};
use crate::{apps, changes};
use doma_bus::ActivationProxy;
use doma_history::{Listed, Overview};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::Notify;

/// How many versions the menu takes.
const OFFERED: usize = 100;
/// No version ever gets this number.
const NOBODYS: u32 = u32::MAX;
/// How many versions can wait for their system. Most of those from another computer wait for good.
const WAITING: usize = 100;
/// How many notes stay.
const REMEMBERED: usize = 500;

/// What this module remembers while the service runs.
#[derive(Default)]
pub struct State {
    /// Rings when a version may have a note now, or another one, and when the menu may have something else to offer.
    pub(crate) matter: Notify,
    /// Only one at a time looks and tells the helper.
    turn: tokio::sync::Mutex<()>,
    /// The helper has heard the list since this service started.
    has_told: AtomicBool,
    /// An older helper was there, and this service has waited for the next one or still does.
    waits_for_helper: AtomicBool,
    sets: Mutex<Sets>,
}

/// The sets for versions that aren't the present one.
#[derive(Default)]
struct Sets {
    /// One is on its way.
    is_making: bool,
    /// Those that couldn't be made since the service started, by their keys.
    given_up: BTreeSet<String>,
    /// There is one left, and the network is gone or costs money. Everything should be on the disk, but Nix can miss something.
    waits_for_network: bool,
}

impl State {
    fn sets(&self) -> MutexGuard<'_, Sets> {
        self.sets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn network_changed(&self) {
        let mut sets = self.sets();
        if std::mem::take(&mut sets.waits_for_network) {
            sets.given_up.clear();
            self.matter.notify_one();
        }
    }
}

/// `versions.json`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Notes {
    next: u32,
    waiting: Vec<String>,
    notes: Vec<Note>,
    sent: Option<Sent>,
    seen: Option<String>,
    looked: Option<String>,
    /// What a newer Doma has written.
    #[serde(flatten)]
    more: Map<String, Value>,
}

/// What a version had when it was active here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Note {
    pub number: u32,
    pub commit: String,
    pub system: PathBuf,
    /// `None` for a system that has its apps in it.
    pub set: Option<PathBuf>,
    /// The first line of its message.
    pub name: String,
    /// RFC 3339.
    pub made: String,
    #[serde(flatten)]
    more: Map<String, Value>,
}

/// A line for the menu, as in `OfferVersions`: number, seconds since 1970, system and name.
type Offer = (u32, i64, String, String);

/// What the helper was told, and in which start of the computer and by which system.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Sent {
    boot: String,
    system: PathBuf,
    here: u32,
    versions: Vec<Offer>,
}

impl Note {
    /// What the menu calls it.
    pub fn title(&self) -> String {
        match self.name.trim() {
            "" => format!("Version {}", self.number),
            name => name.into(),
        }
    }
}

impl Notes {
    fn path(places: &Places) -> PathBuf {
        places.state.join("versions.json")
    }

    /// Without the file, or with a damaged one, the numbers begin again. The menu hears that at the next look.
    pub fn read(places: &Places) -> Notes {
        let text = places.read_own(&Notes::path(places)).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn write(&self, places: &Places) -> Result<()> {
        places.write_own(&Notes::path(places), &serde_json::to_vec(self)?)
    }

    /// The note with this number.
    pub fn number(&self, number: u32) -> Option<&Note> {
        self.notes.iter().find(|note| note.number == number)
    }

    /// The note of this version.
    pub fn of(&self, commit: &str) -> Option<&Note> {
        self.notes.iter().find(|note| note.commit == commit)
    }

    /// Notes what a version has. It keeps the number that it has already.
    fn put(&mut self, version: &Listed, system: &Path, set: Option<&Path>) {
        self.waiting.retain(|commit| *commit != version.id);
        let mut notes = self.notes.iter_mut();
        if let Some(note) = notes.find(|note| note.commit == version.id) {
            note.system = system.to_owned();
            note.set = set.map(Path::to_owned);
            return;
        }
        let highest = self.notes.iter().map(|note| note.number).max();
        let number = self.next.max(highest.unwrap_or(0) + 1);
        self.next = number + 1;
        self.notes.push(Note {
            number,
            commit: version.id.clone(),
            system: system.to_owned(),
            set: set.map(Path::to_owned),
            name: first_line(&version.message).trim().to_owned(),
            made: version.time.clone(),
            more: Map::new(),
        });
    }

    /// Versions that weren't there at the last look have to wait for their notes. The first time, those that History shows
    /// at once are new.
    fn take_in(&mut self, all: &Overview) {
        if self.seen != all.head {
            let seen = self.seen.as_deref();
            let old = seen.and_then(|seen| with_all_before(all, seen));
            let is_new = |version: &&Listed| match &old {
                Some(old) => !old.contains(&*version.id),
                None => true,
            };
            let most = match old {
                Some(_) => usize::MAX,
                // Somebody can also have changed the branch by hand.
                None => LOOKED_AT,
            };
            let branch = all.versions.iter().filter(|version| !version.local);
            for version in branch.take(most).filter(is_new) {
                if self.of(&version.id).is_none() {
                    self.waiting.push(version.id.clone());
                }
            }
            self.seen.clone_from(&all.head);
        }
        let waiting: BTreeSet<&str> = self.waiting.iter().map(String::as_str).collect();
        let ids = all.versions.iter().map(|version| &*version.id);
        let ids = ids.filter(|id| waiting.contains(id)).take(WAITING);
        self.waiting = ids.map(str::to_owned).collect();
    }
}

/// This version and all that it is built on. `None` if it isn't there.
fn with_all_before<'a>(all: &'a Overview, version: &'a str) -> Option<BTreeSet<&'a str>> {
    all.find(version)?;
    let mut found = BTreeSet::from([version]);
    let by_id: std::collections::HashMap<&str, &Listed> = all
        .versions
        .iter()
        .map(|version| (&*version.id, version))
        .collect();
    let mut left = vec![version];
    while let Some(id) = left.pop() {
        let parents = by_id.get(id).map(|version| &version.parents);
        for parent in parents.into_iter().flatten() {
            if found.insert(parent) {
                left.push(parent);
            }
        }
    }
    Some(found)
}

// Looking.

/// Never ends.
pub async fn follow(service: Arc<Service>) {
    loop {
        if let Err(failure) = look(&service).await {
            tracing::info!("The menu before the start isn't up to date: {failure}");
        }
        service.notes.matter.notified().await;
    }
}

/// A set that a version would need: the file that makes it, and all apps of the version.
type Missing = (PathBuf, Vec<String>);

async fn look(service: &Arc<Service>) -> Result<()> {
    // Meanwhile, the profile, the system and the apps don't belong together.
    service.jobs.over(SWITCHING).await;
    let missing = tell(service).await?;
    make_next(service, missing);
    Ok(())
}

/// Writes down what has become true, and tells the menu. Returns the sets that nobody has made yet.
pub(crate) async fn tell(service: &Arc<Service>) -> Result<Vec<Missing>> {
    let _turn = service.notes.turn.lock().await;
    let found = service.apart(|service| note(service)).await?;
    let Some((offers, missing)) = found else {
        return Ok(Vec::new());
    };
    send(service, offers).await?;
    Ok(missing)
}

/// Whether the running system can go to a version before anybody signs in. If not, nobody has to know any numbers.
fn matters(places: &Places) -> bool {
    let system = &places.system;
    sets::maker(system).is_some() && !sets::is_fixed(system) && places.profile.join(".git").exists()
}

fn note(service: &Service) -> Result<Option<(Sent, Vec<Missing>)>> {
    let places = &service.places;
    // Nobody changes the profile while this compares it with its versions. Whoever makes a new one holds this until its first version
    // is there, and has everybody told before that. So only now it is certain whether there are any.
    let writer = service.write()?;
    if !matters(places) {
        return Ok(None);
    }
    writer.reload();
    let all = service.repository()?.overview()?;
    let before = Notes::read(places);
    let mut notes = before.clone();
    notes.take_in(&all);
    notes
        .notes
        .retain(|note| builds::is_on_the_disk(places, &note.system));
    let is_too_much = notes.notes.len().saturating_sub(REMEMBERED);
    notes.notes.drain(..is_too_much);
    let mut missing = Vec::new();
    if let Now::Good(loaded) = service.now() {
        let is_active = builds::not_active(places, &loaded)?.is_empty();
        // Somebody may be editing it with something else than Doma.
        if all.is_clean && layers::files(&places.active()) == loaded.files {
            let apps = &loaded.setup.software.apps;
            note_present(places, &mut notes, &all, is_active, apps);
        }
        let keys = builds::present_keys(service, &loaded)?;
        drop(writer);
        missing = note_waiting(service, &mut notes, &all, is_active, &keys);
    }
    // The number has to be known before the menu can hand it over.
    if notes != before {
        notes.write(places)?;
    }
    let offers = offers(places, &notes, &all, &BTreeSet::new());
    Ok(Some((offers, missing)))
}

/// The version in the folder has the running system and the apps that are there, or those that a visit leads to.
fn note_present(
    places: &Places,
    notes: &mut Notes,
    all: &Overview,
    is_active: bool,
    apps: &[String],
) {
    let version = all.current().and_then(|id| all.find(id));
    let running = || places.system.canonicalize().ok();
    let leads_to = match &all.visiting {
        Some(visiting) => {
            let to = Origin::of_visit(places, visiting).and_then(|origin| origin.to);
            to.or_else(|| running().filter(|_| is_active))
        }
        None => running().filter(|_| is_active),
    };
    let (Some(version), Some(system)) = (version, leads_to) else {
        return;
    };
    if !builds::is_on_the_disk(places, &system) {
        return;
    }
    match sets::maker(&system) {
        None => notes.put(version, &system, None),
        Some(maker) => {
            if let Some(set) = set_for(places, &maker, apps) {
                notes.put(version, &system, Some(&set.path));
            }
        }
    }
}

/// The set for these apps, if all of it is there.
fn set_for(places: &Places, maker: &Path, apps: &[String]) -> Option<Set> {
    let is_it = |set: &Set| {
        let asked: BTreeSet<String> = apps.iter().cloned().collect();
        set.asked() == asked.into_iter().collect::<Vec<_>>() && set.is_of(places, maker)
    };
    sets::known(places, maker, apps).or_else(|| sets::present(places).filter(is_it))
}

/// Looks for the systems and the sets of the versions that are waiting. Returns the sets that nobody has made yet, although all
/// apps in them are on the disk. Nobody has asked for the others, so nothing is downloaded for a line in the menu.
fn note_waiting(
    service: &Service,
    notes: &mut Notes,
    all: &Overview,
    is_active: bool,
    keys: &Keys,
) -> Vec<Missing> {
    let places = &service.places;
    let systems = builds::systems(places);
    let (lines, present) = (sets::lines(places), sets::present(places));
    let looked = {
        let ready = systems.iter().map(|(key, ready)| (key, &ready.system));
        let about = json!([
            keys.apart,
            keys.inside,
            is_active,
            places.system.canonicalize().ok(),
            ready.collect::<Vec<_>>(),
            lines.keys().collect::<Vec<_>>(),
            present.as_ref().map(|set| &set.path),
            notes.waiting,
        ]);
        hex::encode(Sha256::digest(about.to_string()))
    };
    if notes.looked.as_ref() == Some(&looked) {
        return Vec::new();
    }
    let mut missing = Vec::new();
    let waiting = notes.waiting.clone();
    for version in all.versions.iter().filter(|one| waiting.contains(&one.id)) {
        let Some(leads) = leads_of(service, &version.id, keys) else {
            continue;
        };
        let system = if is_active && keys.is_same(&leads.keys, places) {
            // It may have been built elsewhere, as by the installer.
            places.system.canonicalize().ok()
        } else {
            let ready = leads.keys.find(&systems).map(|(_, ready)| ready);
            let ready = ready.filter(|ready| ready.is_there(places));
            ready.map(|ready| ready.system.clone())
        };
        let Some(system) = system else { continue };
        match sets::maker(&system) {
            None => notes.put(version, &system, None),
            Some(maker) => match set_for(places, &maker, &leads.apps) {
                Some(set) => notes.put(version, &system, Some(&set.path)),
                None => {
                    let (needs, mut there) = (sets::needs(&system), present.clone());
                    there.take_if(|set| !set.is_of(places, &maker));
                    let is_here = |app: &String| {
                        needs.has(app)
                            || there.as_ref().is_some_and(|set| set.apps.contains(app))
                            || sets::is_here(&lines, &maker, app)
                    };
                    if leads.apps.iter().all(is_here) {
                        missing.push((maker, leads.apps));
                    }
                }
            },
        }
    }
    // Those that still wait are the ones for which nothing was there.
    if missing.is_empty() && notes.waiting == waiting {
        notes.looked = Some(looked);
    }
    missing
}

// For the menu.

/// What the menu can offer. `leaving` are the keys of sets that are about to go.
fn offers(places: &Places, notes: &Notes, all: &Overview, leaving: &BTreeSet<String>) -> Sent {
    let rooted = sets::rooted(places).into_iter();
    let mut kept: BTreeSet<PathBuf> = rooted
        .filter(|(key, ..)| !leaving.contains(key))
        .map(|(_, set, _)| set)
        .collect();
    kept.extend(sets::present(places).map(|set| set.path));
    let offered = |commit: &str| {
        notes.of(commit).filter(|note| {
            let set = note.set.as_ref();
            set.is_some_and(|set| kept.contains(set) && set.exists())
                && builds::is_on_the_disk(places, &note.system)
                // One from before there were sets only starts its system, as ever.
                && sets::maker(&note.system).is_some()
        })
    };
    let seconds = |time: &str| {
        let time: Option<jiff::Timestamp> = time.parse().ok();
        time.map_or(0, jiff::Timestamp::as_second)
    };
    let mut versions: Vec<Offer> = all
        .versions
        .iter()
        .filter_map(|version| offered(&version.id))
        .map(|note| {
            let system = note.system.display().to_string();
            (note.number, seconds(&note.made), system, note.name.clone())
        })
        .collect();

    let running = places.system.canonicalize().ok();
    let by_default = builds::by_default(places).map(|(_, system)| system);
    // Without the list of versions, as on a virtual screen, it is taken for right.
    let starts = |system: &Path| by_default.as_deref().is_none_or(|next| next == system);
    let head = all.head.as_deref();
    let as_it_was_left = |commit: Option<&str>, system: Option<PathBuf>| -> Option<Offer> {
        let version = commit.and_then(|id| all.find(id));
        // What isn't committed has the time at which that began.
        let is_committed = version.filter(|version| !version.local);
        let time = match version {
            Some(version) => seconds(&version.time),
            None => {
                let sent = notes.sent.as_ref();
                let before = sent.and_then(|sent| sent.versions.iter().find(|one| one.0 == 0));
                before.map_or_else(|| seconds(&changes::timestamp()), |one| one.1)
            }
        };
        let name = is_committed.map_or("", |version| first_line(&version.message));
        Some((0, time, system?.display().to_string(), name.to_owned()))
    };
    let (here, left) = match (&all.visiting, Origin::read(places)) {
        (None, _) => match head.and_then(offered) {
            Some(note) if all.is_clean && starts(&note.system) => (note.number, None),
            _ => {
                // All of it can be committed, and only its system isn't the one that starts.
                let version = head.filter(|_| all.is_clean);
                (0, as_it_was_left(version, by_default.clone().or(running)))
            }
        },
        (Some(visited), origin) => {
            let home = origin.and_then(|origin| origin.system);
            let returns_to = all.returns_to.as_deref();
            // Where Return leads can be a version like the others.
            let note = returns_to.and_then(offered);
            let note = note.filter(|note| Some(&note.system) == home.as_ref());
            let left = match note {
                Some(_) => None,
                None => as_it_was_left(returns_to, home),
            };
            // Never 0, or the helper would take that for whatever starts by default, and not for where Return leads. The menu
            // knows which system starts. If this version has no line, or another system, it finds one that fits.
            let visited = notes.of(visited);
            (visited.map_or(NOBODYS, |note| note.number), left)
        }
    };
    versions.splice(0..0, left);
    let last = versions.iter().position(|offer| offer.0 == here);
    if let Some(last) = last.filter(|last| *last >= OFFERED) {
        versions.swap(last, OFFERED - 1);
    }
    versions.truncate(OFFERED);
    Sent {
        boot: boot(),
        system: places.system.canonicalize().unwrap_or_default(),
        here,
        versions,
    }
}

/// Tells the helper, if it is something new. Each service says it once in any case, and once with each system: nobody knows what
/// has become of the list meanwhile. The helper of Doma 0.2.1 writes one without any versions of the profile.
async fn send(service: &Arc<Service>, offers: Sent) -> Result<()> {
    let state = &service.notes;
    let is_known = || Notes::read(&service.places).sent.as_ref() == Some(&offers);
    if state.has_told.load(Ordering::Relaxed) && is_known() {
        return Ok(());
    }
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Ok(());
    };
    let helper = ActivationProxy::new(&bus).await?;
    let list: Vec<(u32, i64, &str, &str)> = offers
        .versions
        .iter()
        .map(|(number, made, system, name)| (*number, *made, &**system, &**name))
        .collect();
    match helper.offer_versions(offers.here, &list).await {
        // An older one has a menu with systems, and nothing to take back. After a switch it is still there for a while.
        Err(zbus::Error::MethodError(name, ..))
            if name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod" =>
        {
            tell_the_next(service, bus);
            return Ok(());
        }
        done => done?,
    }
    state.has_told.store(true, Ordering::Relaxed);
    service
        .apart(move |service| {
            let mut notes = Notes::read(&service.places);
            notes.sent = Some(offers);
            notes.write(&service.places)
        })
        .await
}

/// Looks again as soon as the present helper has ended, which it does by itself. Only once: if the next one is just as old,
/// each question would only start it again.
fn tell_the_next(service: &Arc<Service>, bus: zbus::Connection) {
    let state = &service.notes;
    if state.waits_for_helper.swap(true, Ordering::Relaxed) {
        return;
    }
    let service = Arc::clone(service);
    tokio::spawn(async move {
        match is_over(&bus).await {
            Ok(()) => service.notes.matter.notify_one(),
            Err(error) => tracing::info!("The menu hears of the next version only: {error}"),
        }
    });
}

/// Waits until the present helper has ended.
async fn is_over(bus: &zbus::Connection) -> zbus::Result<()> {
    let name = doma_bus::ACTIVATION.bus;
    let names = zbus::fdo::DBusProxy::new(bus).await?;
    let mut owners = names
        .receive_name_owner_changed_with_args(&[(0, name)])
        .await?;
    if names.name_has_owner(name.try_into()?).await? {
        owners.next().await;
    }
    Ok(())
}

/// The sets with these keys are about to go. From now on, the menu offers no version that needs one of them.
pub async fn forget_sets(service: &Arc<Service>, keys: &[String]) -> Result<()> {
    let _turn = service.notes.turn.lock().await;
    let leaving: BTreeSet<String> = keys.iter().cloned().collect();
    let find = service.apart(move |service| {
        let places = &service.places;
        if !matters(places) {
            return Ok(None);
        }
        let all = service.repository()?.overview()?;
        Ok(Some(offers(places, &Notes::read(places), &all, &leaving)))
    });
    match find.await? {
        Some(offers) => send(service, offers).await,
        None => Ok(()),
    }
}

/// The sets of the last version, and of the one before it that was here. The apps can have changed many times in between.
pub fn sets_that_stay(service: &Service) -> Result<Vec<PathBuf>> {
    let places = &service.places;
    if !places.profile.join(".git").exists() {
        return Ok(Vec::new());
    }
    let all = service.repository()?.overview()?;
    let notes = Notes::read(places);
    let (last, before): (Vec<&Listed>, Vec<&Listed>) = all
        .versions
        .iter()
        .filter(|version| !version.local)
        .partition(|version| Some(&version.id) == all.head.as_ref());
    let set = |version: &&Listed| notes.of(&version.id)?.set.clone();
    let last = last.iter().find_map(set);
    Ok(last
        .into_iter()
        .chain(before.iter().find_map(set))
        .collect())
}

/// Makes the first of these sets that can be made, after everything that the owner waits for. The next one follows after
/// another look.
fn make_next(service: &Arc<Service>, missing: Vec<Missing>) {
    let mut sets = service.notes.sets();
    let mut missing = missing.into_iter();
    let next = missing.find(|(maker, apps)| !sets.given_up.contains(&sets::key(maker, apps)));
    let Some((maker, apps)) = next.filter(|_| !sets.is_making) else {
        return;
    };
    sets.is_making = true;
    drop(sets);
    let service = Arc::clone(service);
    tokio::spawn(async move {
        let is_metered = service.is_metered().await;
        let made = match is_metered {
            true => None,
            false => {
                let work = apps::for_later(&service, &maker, &apps);
                service.jobs.at_the_end(work).await
            }
        };
        let mut sets = service.notes.sets();
        sets.is_making = false;
        sets.waits_for_network |= is_metered;
        if let Some(Err(Failure { code, text })) = made {
            tracing::info!(
                "A version isn't in the menu before the start, for want of its apps: {text}"
            );
            sets.given_up.insert(sets::key(&maker, &apps));
            sets.waits_for_network |= code == "not-reachable";
        }
        drop(sets);
        if !is_metered {
            service.notes.matter.notify_one();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A timeline, the newest first: each version with those that it is built on.
    fn timeline(versions: &[(&str, &[&str])]) -> Overview {
        let listed = |(id, parents): &(&str, &[&str])| Listed {
            id: (*id).into(),
            parents: parents.iter().map(|id| (*id).into()).collect(),
            time: "2026-12-27T09:30:00+01:00".into(),
            message: format!("Add {id}\n\nMore"),
            local: id.starts_with("local"),
        };
        let versions: Vec<Listed> = versions.iter().map(listed).collect();
        Overview {
            head: versions
                .iter()
                .find(|one| !one.local)
                .map(|one| one.id.clone()),
            versions,
            visiting: None,
            returns_to: None,
            is_clean: true,
        }
    }

    #[test]
    fn only_what_is_new_waits_for_a_note() {
        let mut notes = Notes::default();
        let first = timeline(&[("local-1", &["b"]), ("b", &["a"]), ("a", &[])]);
        notes.take_in(&first);
        assert_eq!(notes.waiting, ["b", "a"]);
        notes.put(
            &first.versions[1],
            Path::new("/s"),
            Some(Path::new("/apps")),
        );
        notes.put(&first.versions[2], Path::new("/s"), None);
        assert_eq!(notes.waiting, [""; 0]);
        let known = notes.clone();
        notes.take_in(&first);
        assert_eq!(notes, known);

        // Two came from another computer, and were made before one from here.
        let more = timeline(&[
            ("e", &["b", "d"]),
            ("b", &["a"]),
            ("d", &["c"]),
            ("c", &["a"]),
            ("a", &[]),
        ]);
        notes.take_in(&more);
        assert_eq!(notes.waiting, ["e", "d", "c"]);
        // Without its note, one from before isn't new because of that.
        notes.notes.clear();
        let more = timeline(&[
            ("f", &["e"]),
            ("e", &["b", "d"]),
            ("b", &["a"]),
            ("d", &["c"]),
            ("c", &["a"]),
            ("a", &[]),
        ]);
        notes.take_in(&more);
        assert_eq!(notes.waiting, ["f", "e", "d", "c"]);

        // Somebody has put the last one together anew, with Git.
        let anew = timeline(&[
            ("g", &["e"]),
            ("e", &["b", "d"]),
            ("b", &["a"]),
            ("d", &["c"]),
            ("c", &["a"]),
            ("a", &[]),
        ]);
        notes.take_in(&anew);
        assert_eq!(notes.waiting, ["g", "e", "b", "d", "c", "a"]);
    }

    #[test]
    fn a_number_is_never_given_twice() {
        let mut notes = Notes::default();
        let all = timeline(&[("c", &["b"]), ("b", &["a"]), ("a", &[])]);
        let [c, b, a] = &all.versions[..] else {
            panic!()
        };
        notes.put(a, Path::new("/s"), None);
        notes.put(b, Path::new("/s"), None);
        assert_eq!(
            (notes.of("a").unwrap().number, notes.of("b").unwrap().number),
            (1, 2)
        );
        // It has another system now, and is the same version.
        notes.put(b, Path::new("/t"), Some(Path::new("/apps")));
        let b = notes.number(2).unwrap();
        assert_eq!(
            (&*b.commit, &*b.system, &*b.name),
            ("b", Path::new("/t"), "Add b")
        );
        notes.notes.clear();
        notes.put(c, Path::new("/s"), None);
        assert_eq!(notes.of("c").unwrap().number, 3);
    }

    #[test]
    fn what_a_newer_doma_has_written_stays() {
        let text = json!({
            "next": 58, "waiting": ["a"], "later": {"x": 1},
            "notes": [{"number": 57, "commit": "b", "system": "/s", "set": null, "name": "B", "made": "x", "also": 2}],
        });
        let notes: Notes = serde_json::from_value(text.clone()).unwrap();
        let again = serde_json::to_value(&notes).unwrap();
        for (key, value) in text.as_object().unwrap() {
            assert_eq!(&again[key], value, "{key}");
        }
    }

    /// The menu has room for so many, and the version that a start leads to is always one of them.
    #[test]
    fn a_long_list_ends_with_where_the_computer_is() {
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
        std::fs::create_dir_all(at("set/doma")).unwrap();
        std::fs::write(at("set/doma/apps.json"), "{}").unwrap();
        std::fs::create_dir_all(at("system/doma")).unwrap();
        std::fs::write(at("system/doma/make-apps.nix"), "").unwrap();
        let (system, set) = (
            at("system").canonicalize().unwrap(),
            at("set").canonicalize().unwrap(),
        );
        std::fs::create_dir(at("apps")).unwrap();
        std::os::unix::fs::symlink(&set, at("apps/profile")).unwrap();

        let ids: Vec<String> = (0..150).map(|number| format!("c{number}")).collect();
        let versions: Vec<(&str, &[&str])> = ids.iter().map(|id| (&**id, &[][..])).collect();
        let mut all = timeline(&versions);
        let mut notes = Notes::default();
        for version in &all.versions {
            notes.put(version, &system, Some(&set));
        }
        let none = BTreeSet::new();
        let now = offers(&places, &notes, &all, &none);
        assert_eq!((now.here, now.versions.len()), (1, OFFERED));
        assert_eq!((now.versions[0].0, now.versions[99].0), (1, 100));
        all.visiting = Some("c120".into());
        let visit = offers(&places, &notes, &all, &none);
        assert_eq!((visit.here, visit.versions.len()), (121, OFFERED));
        assert_eq!((visit.versions[98].0, visit.versions[99].0), (99, 121));
        // Nothing keeps the set any more.
        std::fs::remove_file(at("apps/profile")).unwrap();
        all.visiting = None;
        let left = offers(&places, &notes, &all, &none);
        assert_eq!((left.here, left.versions.len()), (0, 1));
        assert_eq!(left.versions[0].3, "Add c0");
    }
}
