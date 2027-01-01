//! Protected files (docs/PROTECTED_FILES.md): tells the kernel which programs may open which files of the owner, and says what it refused.
//!
//! | File | What it does |
//! | --- | --- |
//! | `mod.rs` | Everything that is known, and what the kernel should know because of that |
//! | `run.rs` | Waits for what happens: refusals, new folders, new packages |
//! | `bus.rs` | `os.doma.GuardFiles1`, and who may call what |
//! | `asks.rs` | Everything that the owner is asked |
//! | `audit.rs` | Which protected file operations the kernel allowed, apart from decisions and refusals |
//! | `notes.rs` | From a note of the kernel to a line in the list and a balloon |
//! | `refusals.rs` | Many refusals are one line, and one balloon |
//! | `look.rs` | What a program is called, and which programs use a folder |
//! | `kernel.rs` | The programs in the kernel (`crates/protected`), or a stand-in |
//! | `told.rs` | What the kernel knows already |
//! | `places.rs` | The folders on the disk |
//! | `store.rs`, `nix.rs` | The programs of the list in the store of Nix, and whether they are real |
//! | `keep.rs`, `systemd.rs` | What outlives this service |
//! | `tries.rs` | What the kernel would say, for virtual screens |
//!
//! **Nothing here may end the service,** because then a program could turn the protection off. So there is no `unwrap`, every wait has an
//! end, and what somebody else can add has a limit.

pub mod asks;
mod audit;
pub mod bus;
pub mod keep;
pub mod kernel;
pub mod look;
pub mod nix;
pub mod notes;
pub mod places;
pub mod refusals;
pub mod run;
pub mod store;
pub mod systemd;
pub mod told;
pub mod tries;

use crate::Guard;
use doma_guard::Kind;
use doma_guard::files::{
    Elsewhere, InRoom, Include, Included, Program, Refused, State, Step, Thing, rows,
};
use doma_protected::Reach;
use jiff::Timestamp;
use keep::{Kept, Known, OpenRoom, Picked, Running, Trashed};
use kernel::{Kernel, Key};
use places::{Expected, FileId, Found as Place, Home};
use refusals::Refusals;
use run::Proof;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use store::{Found, Store, Wanted};
use systemd::Before;
use tokio::sync::{Notify, Semaphore};
use told::{Above, List, Processes, Rank, Told, Want};

/// So long somebody else's drive can hold up a look at a folder.
const DRIVE: Duration = Duration::from_secs(3);
/// So long the last protection waits for a search for files with a second name.
const SEARCH: Duration = Duration::from_secs(60);
/// So many things that strangers ask for can be under way.
const AT_ONCE: usize = 8;
/// So many folders with code are told in one go.
const CODE_AT_ONCE: usize = 50;
/// After so many times without an answer of Nix, only something new in the store is a reason to ask again.
const TRIES: u32 = 8;
/// What a program could fill the memory with otherwise. So many files that were picked, of all apps together.
const MOST_PICKED: usize = 5000;
const MOST_ROOMS: usize = 500;
/// So many places are remembered where one link has led.
const MOST_LINKS: usize = 20;
/// Beside the list: which protected files the owner has included in their repository. An older guard would drop that from the list itself.
const INCLUDED: &str = "included.json";

/// Parts of Doma that may open things as processes, or that hold something for others. Nobody may look into these.
const OWN: [&str; 4] = [
    "doma-explorer",
    "doma-portal",
    "doma-profile-service",
    "doma-room",
];

pub struct Setup {
    pub guard: Arc<Guard>,
    /// The name of the owner's account.
    pub owner: String,
    pub home: Home,
    pub store: Store,
    /// `/var/lib/doma/guard/files.json`
    pub kept: PathBuf,
    /// `/run/doma-guard/files.json`
    pub running: PathBuf,
}

pub struct Files {
    pub guard: Arc<Guard>,
    owner: String,
    pub home: Home,
    pub store: Arc<Store>,
    kept: PathBuf,
    running: PathBuf,
    world: Mutex<World>,
    /// **Lock this before `world`,** if you need both.
    side: Mutex<Side>,
    expected: Mutex<Option<Expected>>,
    /// Somebody writes a file, or looks for programs. One after the other.
    disk: Mutex<()>,
    search: tokio::sync::Mutex<()>,
    /// Somebody looks for the folders of the list.
    turn: tokio::sync::Mutex<()>,
    /// Folders that somebody still waits for, because their drive doesn't answer.
    stuck: Arc<Mutex<HashSet<String>>>,
    pub(crate) slow: Arc<Semaphore>,
    /// Waiting for a package must never use up the places for checking a refusal.
    waiting_for_gh: Semaphore,
    pub(crate) wakes: Wakes,
}

/// Each has one listener.
#[derive(Default)]
pub struct Wakes {
    /// Something about the folders or the list is different.
    pub places: Notify,
    /// There could be new programs.
    pub programs: Notify,
    /// A new gh can already be asking for its token.
    pub urgent: Notify,
    /// A new list has reached the kernel. All waiting launches may check again.
    pub registered: Notify,
    /// For the signal `files_changed`.
    pub changed: Notify,
    /// For the signal `refused_something`.
    pub refused: Notify,
}

/// Everything about the kernel.
#[derive(Default)]
struct Side {
    kernel: Option<Box<dyn Kernel>>,
    told: Told,
    /// What the service before this one has left, until this one knows everything.
    before: Option<Before>,
    /// So many times somebody looks for files with a second name. Until then, only the old one has them.
    searching: usize,
    /// A helper is waiting for the next change to reach the kernel.
    waits_for_program: bool,
}

#[derive(Default)]
pub(crate) struct World {
    pub kept: Kept,
    pub included: Included,
    pub running: Running,
    pub found: Found,
    /// Without that, nobody knows who may open anything, so nothing is protected yet.
    pub is_ready: bool,
    pub refusals: Refusals,
    /// What programs are called.
    pub names: BTreeMap<Program, Known>,
    /// Names in the store that somebody has to look at, and whether to look at all.
    pub new: BTreeSet<String>,
    pub all_anew: bool,
    /// Processes that have loaded something from elsewhere, and what.
    pub foreign: BTreeMap<Key, Vec<PathBuf>>,
    /// Refusals that the owner is being asked about.
    pub asking: HashSet<u64>,
    /// The owner is being asked about the list in the profile.
    pub is_settling: bool,
    /// What the profile service heard the last time. Once the profile says the same, that is no wish.
    pub told: Option<doma_guard::files::Rules>,
    is_there: BTreeSet<String>,
    /// Those on the list that are a single file.
    files: BTreeSet<String>,
    troubles: BTreeMap<String, String>,
    /// Why nothing is protected.
    trouble: String,
    /// How often Nix hasn't answered in a row.
    tries: u32,
    /// Why something isn't written down.
    disk: String,
}

/// Something that has to be looked for on the disk.
struct Asked {
    list: String,
    /// The name of a folder, or the whole path of a file.
    place: String,
    sockets: bool,
    at: At,
}

/// Why it is looked for there.
#[derive(Clone)]
enum At {
    /// The list says so. A link can lead from there to somewhere else.
    Listed {
        is_usual: bool,
    },
    /// Such a link, with this name, has led there before.
    Before(String),
    /// The folder helper has a copy there that it shows from now on, or soon.
    Kept,
    Picked,
    /// With the folder `files` of its Trash.
    Trash(PathBuf),
}

/// What came of one look at all of it.
#[derive(Default)]
struct Round {
    places: Vec<(Asked, places::Place)>,
    /// These aren't there yet. A single file that is on the list is in here, too: programs write a new one and put it in the place of the old
    /// one, and that is another file for the kernel.
    missing: Vec<PathBuf>,
    /// The lists that are one of those.
    files: BTreeSet<String>,
    /// A link is on the way to these.
    linked: Vec<PathBuf>,
    /// What was at these places, because it can be something else before anybody waits for that.
    seen: Vec<(PathBuf, Option<FileId>)>,
    /// Where the links lead now, by the names on the list.
    links: BTreeMap<String, PathBuf>,
    /// Where they led before, if that isn't there now.
    lost: Vec<(String, PathBuf)>,
    /// What was emptied from the Trash, or put back.
    gone: Vec<PathBuf>,
    troubles: BTreeMap<String, String>,
    /// Something that Doma protects by itself can be there and isn't seen.
    is_hidden: bool,
}

impl Round {
    fn waits_for(&mut self, place: PathBuf, was: Option<FileId>) {
        self.seen.push((place.clone(), was));
        self.missing.push(place);
    }
}

/// Files that were picked, and who may open them.
struct Pick<'a> {
    thing: &'a str,
    files: BTreeSet<&'a Path>,
    who: BTreeMap<Key, u8>,
}

/// Why an app can't start in its room.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum No {
    /// What the owner should read.
    Says(String),
    /// The last service still protects its files, and this one doesn't know yet who may open them.
    Later,
}

/// Files with another name somewhere else have to be looked for in these.
#[derive(Clone)]
struct Search {
    list: String,
    path: PathBuf,
    sockets: bool,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The name of a list for the kernel that belongs to something in the Trash.
fn in_trash(item: &Path) -> String {
    format!("trash {}", item.display())
}

/// All folders of a thing, by their names on the list.
fn places_of(thing: &str) -> Vec<String> {
    match Thing::of(thing) {
        Some(usual) => usual.places().map(|place| format!("~/{place}")).collect(),
        None => vec![thing.to_owned()],
    }
}

impl World {
    /// The same list for looking in the store, telling the kernel and checking a refusal.
    fn with_helpers(&self, thing: &str) -> impl Iterator<Item = Program> {
        let helpers = Thing::of(thing).into_iter().flat_map(|thing| thing.helpers);
        let lines = self.kept.rules.programs(thing).into_iter();
        lines.chain(helpers.map(|helper| Program::from(*helper)))
    }

    /// Whom a line of the list means, in the store.
    fn programs(&self, thing: &str) -> BTreeSet<PathBuf> {
        let lines = self.with_helpers(thing);
        let files = lines.filter_map(|line| self.found.programs.get(&line));
        files.flatten().cloned().collect()
    }

    /// Whether an app in a room is on the list of a thing.
    fn is_on(&self, thing: &str, room: &OpenRoom) -> bool {
        let is_known = |line: &Program| matches!(line, Program::App(_)) || room.is_real;
        let lines = self.kept.rules.programs(thing);
        lines
            .iter()
            .any(|line| room.room.is(line) && is_known(line))
    }

    /// Which processes may open a thing, beside those that may open everything.
    fn processes(&self, thing: &str) -> Processes {
        let mut all = Processes::new();
        for room in &self.running.rooms {
            if !self.is_on(thing, room) {
                continue;
            }
            // Everything in its room is the app. The owner's own folders come through `doma-room`, which opens them itself.
            let is_home = Thing::of_room(&room.room.app).is_some_and(|own| own.id == thing);
            let reach = if is_home {
                Reach::Family
            } else {
                Reach::Itself
            };
            all.insert(room.who, (reach as u8, None));
        }
        for given in self
            .running
            .given
            .iter()
            .filter(|given| given.thing == thing)
        {
            let until = Duration::from_millis(given.until);
            all.insert(given.who, (given.reach, Some(until)));
        }
        all
    }

    /// What was picked, by the names of their lists. A file has only one list in the kernel, so what two apps have picked belongs to both, and all
    /// files that the same apps have picked are together.
    fn picks(&self) -> BTreeMap<String, Pick<'_>> {
        let mut files: BTreeMap<&Path, (&str, BTreeMap<Key, u8>)> = BTreeMap::new();
        let picked = self.running.picked.iter();
        for one in picked.filter(|one| self.kept.rules.protects(&one.thing)) {
            for file in &one.files {
                let (thing, who) = files.entry(file).or_default();
                *thing = &one.thing;
                // The number of the one with everything that it starts is the lowest.
                let reach = who.entry(one.who).or_insert(one.reach);
                *reach = (*reach).min(one.reach);
            }
        }
        let mut picks: BTreeMap<String, Pick<'_>> = BTreeMap::new();
        for (file, (thing, who)) in files {
            let name = format!("picked {thing} {who:?}");
            let pick = picks.entry(name).or_insert_with(|| Pick {
                thing,
                files: BTreeSet::new(),
                who,
            });
            pick.files.insert(file);
        }
        picks
    }

    /// Everything that has to be looked for on the disk.
    fn asked(&self) -> Vec<Asked> {
        let rules = &self.kept.rules;
        if !rules.on || !self.is_ready {
            return Vec::new();
        }
        let mut all = Vec::new();
        for id in rules.protected() {
            let is_usual = Thing::of(id).is_some();
            for place in places_of(id) {
                let sockets = is_usual && !place.contains("/doma/rooms/");
                let one = |place: &str, at| Asked {
                    list: id.into(),
                    place: place.into(),
                    sockets,
                    at,
                };
                for before in self.kept.led_to.get(&place).into_iter().flatten() {
                    let Some(before) = before.to_str() else {
                        continue;
                    };
                    all.push(one(before, At::Kept));
                    all.push(one(before, At::Before(place.clone())));
                }
                all.push(one(&place, At::Kept));
                all.push(one(&place, At::Listed { is_usual }));
            }
        }
        let single = |list: String, path: &Path, at| Asked {
            list,
            place: path.to_string_lossy().into_owned(),
            sockets: false,
            at,
        };
        for (name, pick) in self.picks() {
            let files = pick.files.iter();
            all.extend(files.map(|file| single(name.clone(), file, At::Picked)));
        }
        for (item, of) in &self.kept.in_trash {
            if rules.protects(&of.thing) {
                all.push(single(in_trash(item), item, At::Kept));
                all.push(single(in_trash(item), item, At::Trash(of.trash.clone())));
            }
        }
        all
    }

    /// What the kernel should know, with these folders.
    fn want(&self, places: Vec<(Asked, places::Place)>) -> Want {
        let mut want = Want::default();
        if !self.kept.rules.on || !self.is_ready {
            return want;
        }
        let like = |thing: &str, rank, above| List {
            thing: thing.into(),
            rank,
            above,
            programs: self.programs(thing),
            processes: self.processes(thing),
            ..List::default()
        };
        for id in self.kept.rules.protected() {
            let usual = Thing::of(id);
            let above = match usual {
                Some(_) => Above::Root,
                None => Above::Explorer,
            };
            let open = usual.into_iter().flat_map(|thing| thing.open);
            let list = List {
                open: open.map(|name| (*name).into()).collect(),
                ..like(id, Rank::Thing, above)
            };
            want.lists.insert(id.into(), list);
        }
        for (name, pick) in self.picks() {
            // The folders around it are those of the thing.
            let mut list = like(pick.thing, Rank::Picked, Above::Nothing);
            let who = pick.who.into_iter();
            list.processes
                .extend(who.map(|(who, reach)| (who, (reach, None))));
            want.lists.insert(name, list);
        }
        for (item, of) in &self.kept.in_trash {
            if self.kept.rules.protects(&of.thing) {
                let list = like(&of.thing, Rank::Trash, Above::Explorer);
                want.lists.insert(in_trash(item), list);
            }
        }
        for (asked, mut place) in places {
            place.sockets = asked.sockets;
            if let Some(list) = want.lists.get_mut(&asked.list) {
                list.places.push(place);
            }
        }
        let here = self.running.here.iter();
        want.everything = here.map(|(who, reach)| (*who, (*reach, None))).collect();
        want.guarded = self.found.own.clone();
        for room in &self.running.rooms {
            if let Some(program) = room.supervisor() {
                want.supervisors.insert(room.who, program.into());
            }
        }
        want.code = self.found.code.clone();
        want
    }

    /// Notes since when everything on the list is protected. Whether that is new.
    fn counts_since(&mut self, is_closed: bool) -> bool {
        let before = self.kept.since.clone();
        let Kept { rules, since, .. } = &mut self.kept;
        let things: BTreeSet<&str> = rules.protected().into_iter().collect();
        since.retain(|thing, _| is_closed && things.contains(thing.as_str()));
        // Without the programs, only the last service protects something, and that has its times already.
        if is_closed && self.is_ready {
            for thing in things {
                since.entry(thing.into()).or_insert_with(Timestamp::now);
            }
        }
        *since != before
    }

    /// Something on the list has another name now, and so has everything that belongs to it.
    fn moved(&mut self, from: &str, to: &str) {
        let new = |thing: &mut String| {
            let rest = thing.strip_prefix(from);
            let rest = rest.filter(|rest| rest.is_empty() || rest.starts_with('/'));
            if let Some(rest) = rest {
                *thing = format!("{to}{rest}");
            }
        };
        self.kept
            .in_trash
            .values_mut()
            .for_each(|of| new(&mut of.thing));
        let running = &mut self.running;
        running
            .picked
            .iter_mut()
            .for_each(|one| new(&mut one.thing));
        running.given.iter_mut().for_each(|one| new(&mut one.thing));
    }

    fn wanted(&self) -> Wanted {
        let rules = &self.kept.rules;
        let programs = rules
            .protected()
            .into_iter()
            .flat_map(|id| self.with_helpers(id));
        Wanted {
            programs: programs.collect(),
            own: OWN
                .map(|name| (name.to_owned(), format!("bin/{name}")))
                .into(),
        }
    }
}

impl Files {
    pub fn new(setup: Setup) -> Files {
        let kept: Option<Kept> = keep::load(&setup.kept);
        let running: Option<Running> = keep::load(&setup.running);
        let included: Option<Included> = keep::load(&setup.kept.with_file_name(INCLUDED));
        let world = World {
            all_anew: true,
            kept: kept.unwrap_or_default(),
            included: included.unwrap_or_default(),
            running: running.unwrap_or_default(),
            ..World::default()
        };
        Files {
            guard: setup.guard,
            owner: setup.owner,
            home: setup.home,
            store: Arc::new(setup.store),
            kept: setup.kept,
            running: setup.running,
            world: Mutex::new(world),
            side: Mutex::default(),
            expected: Mutex::new(
                Expected::new()
                    .map_err(|error| tracing::error!("New folders aren't noticed: {error}"))
                    .ok(),
            ),
            disk: Mutex::new(()),
            search: tokio::sync::Mutex::new(()),
            turn: tokio::sync::Mutex::new(()),
            stuck: Arc::default(),
            slow: Arc::new(Semaphore::new(AT_ONCE)),
            waiting_for_gh: Semaphore::new(AT_ONCE),
            wakes: Wakes::default(),
        }
    }

    pub(crate) fn world(&self) -> MutexGuard<'_, World> {
        locked(&self.world)
    }

    /// A new system can start its helpers before its guard. This grants nothing, and the old protection can still refuse a program
    /// that the new one knows. Ask for the next signal under the same lock so that a refresh can't pass unnoticed.
    fn program_ready(&self, thing: &str, file: &Path) -> bool {
        let mut side = locked(&self.side);
        let world = self.world();
        let rules = &world.kept.rules;
        let protected = side.kernel.is_some() && rules.on && rules.protects(thing);
        let old = side.before.as_ref().is_some_and(|old| !old.is_empty());
        let ready = !old && side.told.program_ready(thing, file, protected);
        side.waits_for_program |= !ready;
        ready
    }

    /// The kernel that everything goes to from now on, or why there is none.
    pub fn has_kernel(&self, kernel: Result<Box<dyn Kernel>, String>, before: Before) {
        let mut side = locked(&self.side);
        match kernel {
            Ok(kernel) => {
                side.kernel = Some(kernel);
                side.before = Some(before);
            }
            Err(why) => {
                tracing::error!("Nothing can be protected: {why}");
                // The old protection goes on, whatever is wrong with the new one.
                side.before = Some(before);
                drop(side);
                self.world().trouble = "This version of Linux can't protect files, so every program can open them. Nothing else is different.".into();
            }
        }
    }

    /// Brings back what the last service knew about processes that still run. Everything else is over.
    pub fn go_on(self: &Arc<Self>) {
        let reader = &self.guard.reader;
        let mut world = self.world();
        let running = &mut world.running;
        running.here.retain(|(who, _)| reader.is_there(*who));
        running.rooms.retain(|room| reader.is_there(room.who));
        for room in &mut running.rooms {
            room.supervisor = reader.room_supervisor(room.who, &room.room.app);
        }
        running.picked.retain(|one| reader.is_there(one.who));
        let now = doma_protected::running_for();
        running
            .given
            .retain(|given| reader.is_there(given.who) && Duration::from_millis(given.until) > now);
        let mut given = std::mem::take(&mut running.given);
        for one in &mut given {
            let left = Duration::from_millis(one.until).saturating_sub(now);
            one.grant.id = self.guard.grants.restore(&one.grant, one.who, left);
        }
        running.given = given;
        let all: BTreeSet<Key> = running
            .here
            .iter()
            .map(|(who, _)| *who)
            .chain(running.rooms.iter().map(|room| room.who))
            .chain(running.picked.iter().map(|one| one.who))
            .collect();
        drop(world);
        for who in all {
            self.watch(who);
        }
    }

    /// Forgets a process once it has ended.
    pub(crate) fn watch(self: &Arc<Self>, who: Key) {
        let files = self.clone();
        let Some(held) = doma_who::hold(who.0) else {
            self.has_ended(who);
            return;
        };
        if !self.guard.reader.is_there(who) {
            self.has_ended(who);
            return;
        }
        tokio::spawn(async move {
            crate::grants::ended(held).await;
            files.has_ended(who);
        });
    }

    fn has_ended(&self, who: Key) {
        let mut world = self.world();
        let running = &mut world.running;
        let before = running.clone();
        running.here.retain(|(one, _)| *one != who);
        running.rooms.retain(|room| room.who != who);
        running.picked.retain(|one| one.who != who);
        let is_new = *running != before;
        drop(world);
        if is_new {
            self.write_running();
            self.wakes.places.notify_one();
        }
    }

    /// Permissions that somebody has taken back, or whose time is over.
    pub(crate) fn grants_changed(&self) {
        let allowed: BTreeSet<u64> = self
            .guard
            .grants
            .list()
            .iter()
            .map(|grant| grant.id)
            .collect();
        let mut world = self.world();
        let before = world.running.given.len();
        world
            .running
            .given
            .retain(|given| allowed.contains(&given.grant.id));
        let is_new = world.running.given.len() != before;
        drop(world);
        if is_new {
            self.write_running();
            self.wakes.places.notify_one();
        }
    }

    pub(crate) fn write_running(&self) {
        let _turn = locked(&self.disk);
        let running = self.world().running.clone();
        if let Err(error) = keep::save(&self.running, &running) {
            tracing::warn!("Which processes may open something isn't written down: {error}");
        }
    }

    /// Writes the list down. It counts at once, whatever comes of that.
    pub(crate) fn write_kept(&self) {
        let _turn = locked(&self.disk);
        let kept = self.world().kept.clone();
        let done = keep::save(&self.kept, &kept);
        self.world().disk = match done {
            Ok(()) => String::new(),
            Err(error) => {
                tracing::error!("The list of protected files can't be written down: {error}");
                "The disk is full or can't be written to, so your last change here only counts until the next start.".into()
            }
        };
    }

    /// Lets a process open something at once, before the kernel hears of anything else. `None`: everything.
    fn tell_at_once(&self, thing: Option<&str>, who: Key, reach: Reach, until: Option<Duration>) {
        let mut side = locked(&self.side);
        let Side { kernel, told, .. } = &mut *side;
        if let Some(kernel) = kernel
            && let Err(error) = told.add(thing, who, (reach as u8, until), kernel.as_mut())
        {
            tracing::error!("Process {} can't be allowed anything: {error}", who.0);
        }
    }

    /// Explorer or the profile service is here.
    pub(crate) fn is_here(self: &Arc<Self>, who: Key, reach: Reach) {
        {
            let mut world = self.world();
            world.running.here.retain(|(one, _)| *one != who);
            world.running.here.push((who, reach as u8));
        }
        self.tell_at_once(None, who, reach, None);
        self.write_running();
        self.watch(who);
    }

    /// An app starts in its room. Why it may not, or whether something protected can be opened in there.
    ///
    /// **It never waits for something that its files don't wait for:** while nothing is protected, every app starts.
    pub(crate) fn enters(
        self: &Arc<Self>,
        who: Key,
        room: InRoom,
        proof: Proof,
    ) -> Result<bool, No> {
        let is_real = proof == Proof::Real;
        let opened = OpenRoom {
            who,
            supervisor: self.guard.reader.room_supervisor(who, &room.app),
            room,
            is_real,
            refused_inspection: false,
        };
        let app = opened.room.app.clone();
        let mut may: Vec<(String, Reach)> = Vec::new();
        {
            let mut side = locked(&self.side);
            let mut world = self.world();
            let is_old = side.before.as_ref().is_some_and(|old| !old.is_empty());
            let home = Thing::of_room(&app)
                .filter(|thing| world.kept.rules.on && world.kept.rules.protects(thing.id));
            if let Some(home) = home
                && !world.is_on(home.id, &opened)
                && (world.is_ready || is_old)
            {
                if !world.is_ready {
                    return Err(No::Later);
                }
                let name = doma_guard::clean(&opened.room.name, 60);
                let name = if name.is_empty() { app } else { name };
                let is_named = opened.room.is(&opened.room.listed());
                let way_out = "You can turn that off in Control Panel, under Protected files.";
                if is_named && proof == Proof::Unsure {
                    world.all_anew = true;
                    self.wakes.programs.notify_one();
                    return Err(No::Says(format!(
                        "{name} can't start right now. Its files are protected, and Doma can't find out whether this is the real one, because Nix doesn't answer. Try again in a moment. {way_out}"
                    )));
                }
                return Err(No::Says(match is_named && !is_real {
                    true => format!(
                        "{name} doesn't start, because its files are protected and Doma can't tell whether this is the real one. {way_out}"
                    ),
                    false => format!(
                        "This doesn't start in the room of {name}, because the files in there are protected. Only {name} may open them."
                    ),
                }));
            }
            let things: Vec<String> = world
                .kept
                .rules
                .protected()
                .into_iter()
                .map(String::from)
                .collect();
            for thing in things {
                if world.is_on(&thing, &opened) {
                    let is_home = home.is_some_and(|home| home.id == thing);
                    may.push((
                        thing,
                        if is_home {
                            Reach::Family
                        } else {
                            Reach::Itself
                        },
                    ));
                }
            }
            // The first program of a room stands for all of it. The others have been looked at now.
            if !world.running.rooms.iter().any(|room| room.who == who)
                && world.running.rooms.len() < MOST_ROOMS
            {
                let supervisor = opened
                    .supervisor()
                    .filter(|_| world.is_ready && world.kept.rules.on)
                    .map(Path::to_owned);
                world.running.rooms.push(opened);
                drop(world);
                let Side { kernel, told, .. } = &mut *side;
                if let (Some(program), Some(kernel)) = (supervisor, kernel) {
                    told.supervise(who, &program, kernel.as_mut());
                }
            }
        }
        let is_careful = !may.is_empty();
        for (thing, reach) in may {
            self.tell_at_once(Some(&thing), who, reach, None);
        }
        self.write_running();
        self.watch(who);
        Ok(is_careful)
    }

    /// The owner has picked these in a dialog.
    pub(crate) async fn are_picked(self: &Arc<Self>, files: Vec<PathBuf>, who: Key, reach: Reach) {
        let home = self.home.clone();
        let found = tokio::task::spawn_blocking(move || {
            let real = files
                .iter()
                .filter_map(|file| match places::single(&home, file, true) {
                    Place::Here(place) if !place.is_folder => Some(place.path),
                    _ => None,
                });
            real.collect::<Vec<PathBuf>>()
        });
        let Ok(Ok(found)) = tokio::time::timeout(DRIVE, found).await else {
            tracing::warn!(
                "Files that were picked can't be found, because their drive doesn't answer"
            );
            return;
        };
        let mut by_thing: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        {
            let mut world = self.world();
            for file in found {
                if let Some(thing) = self.thing_at(&world, &file) {
                    by_thing.entry(thing).or_default().push(file);
                }
            }
            if by_thing.is_empty() {
                return;
            }
            let reach = reach as u8;
            let picked = &mut world.running.picked;
            for (thing, files) in by_thing {
                let is_same =
                    |one: &&mut Picked| (one.who, one.reach) == (who, reach) && one.thing == thing;
                match picked.iter_mut().find(is_same) {
                    Some(one) => {
                        one.files.retain(|file| !files.contains(file));
                        one.files.extend(files);
                    }
                    None => picked.push(Picked {
                        thing,
                        files,
                        who,
                        reach,
                    }),
                }
            }
            // The oldest ones have been opened long ago.
            let all: usize = picked.iter().map(|one| one.files.len()).sum();
            let mut over = all.saturating_sub(MOST_PICKED);
            for one in picked.iter_mut() {
                let some = over.min(one.files.len());
                one.files.drain(..some);
                over -= some;
            }
            picked.retain(|one| !one.files.is_empty());
        }
        self.write_running();
        self.watch(who);
        self.refresh().await;
    }

    /// Which thing a file belongs to, also behind a link and in the Trash.
    pub(crate) fn thing_at(&self, world: &World, file: &Path) -> Option<String> {
        let trashed = world.kept.in_trash.iter();
        let trashed = trashed.filter(|(item, _)| file.starts_with(item));
        if let Some((_, of)) = trashed.max_by_key(|(item, _)| item.as_os_str().len()) {
            return Some(of.thing.clone()).filter(|thing| world.kept.rules.protects(thing));
        }
        let links = world.kept.led_to.iter();
        let mut links = links.flat_map(|(name, all)| all.iter().map(move |real| (name, real)));
        let behind = links.find_map(|(name, real)| {
            let rest = file.strip_prefix(real).ok()?.to_str()?;
            Some(if rest.is_empty() {
                name.clone()
            } else {
                format!("{name}/{rest}")
            })
        });
        let name = behind.or_else(|| self.home.short(file))?;
        world.kept.rules.thing_of(&name).map(String::from)
    }

    /// Explorer has moved something to the Trash. `false` if it isn't there.
    pub(crate) async fn is_trashed(self: &Arc<Self>, thing: String, item: PathBuf) -> bool {
        let Some(trash) = places::trash_of(&self.home, &item) else {
            return false;
        };
        let (home, asked) = (self.home.clone(), item.clone());
        let real = tokio::task::spawn_blocking(move || places::really_in_the_trash(&home, &asked));
        let (item, trash) = match tokio::time::timeout(DRIVE, real).await {
            Ok(Ok(Some(real))) => real,
            Ok(Ok(None)) => return false,
            // Its drive doesn't answer, and most of them have no link on the way.
            _ => (item, trash),
        };
        let of = Trashed { thing, trash };
        self.world().kept.in_trash.insert(item, of);
        self.write_kept();
        self.refresh().await;
        true
    }

    /// Changes the list, and has the kernel know it when this comes back. `false` if there was nothing to change.
    pub(crate) async fn apply(self: &Arc<Self>, steps: &[Step]) -> bool {
        let (done, is_moved) = {
            let mut world = self.world();
            let world = &mut *world;
            let before = world.kept.rules.clone();
            let mut is_moved = false;
            for step in steps {
                let is_new = world.kept.rules.apply(step);
                if let Step::Move { from, to } = step
                    && is_new
                {
                    world.moved(from, to);
                    is_moved = true;
                }
            }
            // Whoever takes something off the list lets go of all places that a link has led to.
            let Kept { rules, led_to, .. } = &mut world.kept;
            let names: BTreeSet<String> =
                rules.protected().into_iter().flat_map(places_of).collect();
            led_to.retain(|name, _| names.contains(name));
            (world.kept.rules != before, is_moved)
        };
        if is_moved {
            self.write_running();
        }
        if done {
            self.write_kept();
            // New programs have to be found first, or they would be refused for a moment.
            self.find_programs().await;
            self.refresh().await;
            self.wakes.changed.notify_one();
        }
        done
    }

    /// Finds the programs of the list. With everything that is new in the store, or everything there is if somebody has said so.
    pub async fn find_programs(self: &Arc<Self>) {
        self.find(false).await;
    }

    /// Only the programs themselves, for the first time on this computer. Everything else is for the next look.
    pub async fn find_first_programs(self: &Arc<Self>) {
        self.find(true).await;
        self.world().all_anew = true;
    }

    async fn find(self: &Arc<Self>, first: bool) {
        let _turn = self.search.lock().await;
        let (wanted, new) = {
            let mut world = self.world();
            let new = std::mem::take(&mut world.new)
                .into_iter()
                .collect::<Vec<String>>();
            let all = std::mem::take(&mut world.all_anew) || !world.is_ready;
            // A line that nobody has looked for yet can mean anything in the store.
            let wanted = world.wanted();
            let is_known = wanted
                .programs
                .iter()
                .all(|line| world.names.contains_key(line));
            (wanted, (!all && is_known).then_some(new))
        };
        // An app that started while nobody knew this is what it says now. Otherwise it would lose its files while it runs.
        let rooms: Vec<OpenRoom> = {
            let world = self.world();
            let open = world.running.rooms.iter().filter(|room| !room.is_real);
            open.cloned().collect()
        };
        let store = self.store.clone();
        let known = tokio::task::spawn_blocking(move || {
            let found = match first {
                true => store.search_first(&wanted),
                false => store.search(&wanted, new.as_deref()),
            };
            let names = look::names(&found, &wanted.programs);
            let is_real = |room: &OpenRoom| run::is_real(&store, &room.room) == Proof::Real;
            let rooms: BTreeSet<Key> = rooms
                .iter()
                .filter(|room| is_real(room))
                .map(|room| room.who)
                .collect();
            (found, names, rooms)
        });
        let Ok((found, names, rooms)) = known.await else {
            tracing::error!("Looking for programs has failed");
            return;
        };
        let mut world = self.world();
        for room in &mut world.running.rooms {
            room.is_real |= rooms.contains(&room.who);
        }
        if !found.is_unsure {
            world.found = found;
            world.names = names;
            world.is_ready = true;
            world.tries = 0;
            return;
        }
        // Without Nix, nobody knows which programs are real, and then all of them would be refused. So what was known stays, and if that is
        // nothing, nothing is protected yet.
        world.is_ready |= !found.programs.is_empty();
        for (program, files) in found.programs {
            world
                .found
                .programs
                .entry(program)
                .or_default()
                .extend(files);
        }
        world.found.own.extend(found.own);
        world.found.code.extend(found.code);
        world.names.extend(names);
        world.all_anew = true;
        world.tries += 1;
        if world.tries <= TRIES {
            let (files, wait) = (self.clone(), Duration::from_secs(1 << world.tries));
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                files.wakes.programs.notify_one();
            });
        }
    }

    /// Takes what was found the last time, without asking anybody. `false` if that isn't enough.
    pub fn knows_programs(&self) -> bool {
        let wanted = self.world().wanted();
        let found = self.store.search(&wanted, Some(&[]));
        if found.programs.is_empty() {
            return false;
        }
        let names = look::names(&found, &wanted.programs);
        let mut world = self.world();
        world.found = found;
        world.names = names;
        world.is_ready = true;
        world.all_anew = true;
        true
    }

    /// Whose list a folder is on already that a link leads into. Every program can make such a link, and it would let the programs of one list
    /// open what is on the other one. If it has led there before, that is as the owner had it.
    fn is_on_another(&self, asked: &Asked, real: &Path) -> Option<String> {
        let world = self.world();
        let known = world.kept.led_to.get(&asked.place);
        if known.is_some_and(|all| all.iter().any(|one| one == real)) {
            return None;
        }
        self.thing_at(&world, real)
            .filter(|thing| *thing != asked.list)
    }

    /// Notes what has come of a look for something.
    fn has_looked(&self, round: &mut Round, asked: Asked, found: Option<Place>) {
        let whole = self.home.whole(&asked.place);
        if let (At::Listed { .. } | At::Before(_), Some(Place::Here(place))) = (&asked.at, &found)
            && !place.is_folder
        {
            round.waits_for(whole.clone(), Some(place.id));
            round.waits_for(place.path.clone(), Some(place.id));
            round.files.insert(asked.list.clone());
        }
        match (&asked.at, found) {
            (At::Listed { .. }, Some(Place::Here(place))) => {
                if place.path != whole {
                    round.seen.push((whole.clone(), Some(place.id)));
                    round.linked.push(whole);
                    if let Some(other) = self.is_on_another(&asked, &place.path) {
                        let words = doma_guard::files::in_words(&other);
                        let why =
                            format!("This leads into {words}, and there only that list counts.");
                        round.troubles.insert(asked.list, why);
                        return;
                    }
                    round.links.insert(asked.place.clone(), place.path.clone());
                }
                round.places.push((asked, place));
            }
            // It was a real folder there. A link in its place is somebody else's, and could lead onto another list.
            (At::Before(_), Some(Place::Here(place))) if place.path != whole => {}
            (_, Some(Place::Here(place))) => round.places.push((asked, place)),
            (At::Kept, Some(Place::Missing)) => {
                if let Some(place) = self.home.kept_at(&asked.place) {
                    round.waits_for(place, None);
                }
            }
            // What is shown says what is wrong.
            (At::Kept, _) => {}
            (At::Trash(_), Some(Place::Missing)) => round.gone.push(whole),
            (At::Trash(_) | At::Picked, _) => {}
            (At::Before(name), Some(Place::Missing)) => {
                round.lost.push((name.clone(), whole.clone()));
                round.waits_for(whole, None);
            }
            (At::Before(_), Some(Place::Not(_))) => {}
            (At::Listed { .. }, Some(Place::Missing)) => {
                round.linked.push(whole.clone());
                round.waits_for(whole, None);
            }
            (At::Listed { .. }, Some(Place::Not(why))) => {
                round.linked.push(whole);
                round.troubles.insert(asked.list, why);
            }
            (_, Some(Place::Hidden(why))) => {
                round.is_hidden |= Thing::of(&asked.list).is_some();
                round.troubles.insert(asked.list, why);
            }
            (_, None) => {
                round.is_hidden |= Thing::of(&asked.list).is_some();
                round
                    .troubles
                    .insert(asked.list, "Its drive doesn't answer.".into());
            }
        }
    }

    /// Looks for all folders of the list, and tells the kernel what is different.
    pub async fn refresh(self: &Arc<Self>) {
        let _turn = self.turn.lock().await;
        // Whoever moves a folder of the owner waits for everybody who holds it, and what comes meanwhile isn't protected yet. So this is before
        // the first one is held.
        let new = self.new_code();
        if !new.is_empty() {
            let files = self.clone();
            let _ = tokio::task::spawn_blocking(move || files.tell_code(&new)).await;
        }
        let asked = self.world().asked();
        let mut round = Round::default();
        for one in asked {
            let (asked, found) = self.look_for(one).await;
            self.has_looked(&mut round, asked, found);
        }
        // Nobody has to have done that who may.
        for (asked, place) in &round.places {
            if let At::Before(name) = &asked.at
                && round.links.get(name) != Some(&place.path)
            {
                let short = self.home.short(&place.path).unwrap_or_default();
                let short = doma_guard::clean(&short, 100);
                let why = format!(
                    "{name} led to {short} before, and both stay protected. If you have changed that, take this off the list and protect it again."
                );
                round.troubles.entry(asked.list.clone()).or_insert(why);
            }
        }
        let (missing, linked, seen) = (
            std::mem::take(&mut round.missing),
            std::mem::take(&mut round.linked),
            std::mem::take(&mut round.seen),
        );
        let files = self.clone();
        let done = tokio::task::spawn_blocking(move || files.tell(round)).await;
        let Ok((searches, is_new)) = done else {
            tracing::error!("Telling the kernel has failed");
            return;
        };
        if let Some(expected) = locked(&self.expected).as_mut() {
            expected.wait_for(&missing, &linked);
            // Whoever makes a folder and at once another one in there is quicker than this.
            if expected.is_late(&seen) {
                self.wakes.places.notify_one();
            }
        }
        if !searches.is_empty() {
            let files = self.clone();
            // This can take a while in a large folder, and nobody waits for it.
            tokio::spawn(async move {
                let own = files.clone();
                let search = tokio::task::spawn_blocking(move || {
                    for search in searches {
                        own.protect_other_names(&search);
                    }
                });
                // A drive can hang meanwhile, and the old protection doesn't know what is new.
                let _ = tokio::time::timeout(SEARCH, search).await;
                let is_waited_for = {
                    let mut side = locked(&files.side);
                    side.searching -= 1;
                    side.before.is_some()
                };
                if is_waited_for {
                    files.wakes.places.notify_one();
                }
            });
        }
        if is_new {
            self.wakes.registered.notify_waiters();
            self.wakes.changed.notify_one();
        }
    }

    /// `None` if its drive doesn't answer.
    async fn look_for(&self, asked: Asked) -> (Asked, Option<Place>) {
        let name = asked.place.clone();
        let turn = match asked.at {
            At::Kept => format!("kept {name}"),
            _ => name.clone(),
        };
        if !locked(&self.stuck).insert(turn.clone()) {
            return (asked, None);
        }
        let (home, stuck) = (self.home.clone(), self.stuck.clone());
        let at = asked.at.clone();
        let look = tokio::task::spawn_blocking(move || {
            let found = match at {
                At::Listed { is_usual } => places::find(&home, &name, is_usual),
                At::Before(_) => places::find(&home, &name, false),
                At::Kept => places::kept(&home, &name),
                At::Picked => places::single(&home, name.as_ref(), false),
                At::Trash(trash) => places::in_the_trash(&home, name.as_ref(), &trash),
            };
            locked(&stuck).remove(&turn);
            found
        });
        match tokio::time::timeout(DRIVE, look).await {
            Ok(Ok(found)) => (asked, Some(found)),
            _ => (asked, None),
        }
    }

    /// Folders with code that the kernel doesn't know yet.
    fn new_code(&self) -> Vec<PathBuf> {
        let side = locked(&self.side);
        let world = self.world();
        match side.kernel.is_some() && world.kept.rules.on && world.is_ready {
            true => side.told.new_code(&world.found.code),
            false => Vec::new(),
        }
    }

    fn tell_code(&self, new: &[PathBuf]) {
        // Others want to tell the kernel something, too, and nobody gets an answer from here while one of them waits.
        for some in new.chunks(CODE_AT_ONCE) {
            let mut side = locked(&self.side);
            let Side { kernel, told, .. } = &mut *side;
            let Some(kernel) = kernel else {
                return;
            };
            for problem in told.know_code(some, kernel.as_mut()) {
                tracing::error!("The kernel wasn't told everything: {problem}");
            }
        }
    }

    /// Tells the kernel the difference. Returns where to look for other names, and whether the window has something new to show.
    fn tell(&self, round: Round) -> (Vec<Search>, bool) {
        let Round {
            places,
            links,
            lost,
            gone,
            troubles,
            files,
            is_hidden,
            ..
        } = round;
        let mut side = locked(&self.side);
        let mut world = self.world();
        let shown = || places.iter().filter(|(_, place)| place.is_shown);
        let is_there: BTreeSet<String> = shown().map(|(asked, _)| asked.list.clone()).collect();
        let mut folders: BTreeMap<(String, FileId), (Search, bool)> = BTreeMap::new();
        for (asked, place) in shown().filter(|(_, place)| place.is_folder) {
            let search = Search {
                list: asked.list.clone(),
                path: place.path.clone(),
                sockets: asked.sockets,
            };
            let is_new = !side.told.has_place(&asked.list, place.id);
            folders.insert((asked.list.clone(), place.id), (search, is_new));
        }
        // The Trash was emptied, or something was put back.
        let trashed = world.kept.in_trash.len();
        world.kept.in_trash.retain(|item, _| !gone.contains(item));
        let want = world.want(places);
        let (is_ready, is_on) = (world.is_ready, world.kept.rules.on);
        let mut is_kept_new = world.kept.in_trash.len() != trashed;
        for (name, real) in links {
            let all = world.kept.led_to.entry(name.clone()).or_default();
            if all.contains(&real) {
                continue;
            }
            if all.len() >= MOST_LINKS {
                let is_lost = |old: &PathBuf| lost.contains(&(name.clone(), old.clone()));
                if let Some(at) = all.iter().position(is_lost) {
                    all.remove(at);
                }
            }
            if all.len() >= MOST_LINKS {
                tracing::error!(
                    "{name} has led to too many folders, so the last one isn't remembered"
                );
                continue;
            }
            all.push(real);
            is_kept_new = true;
        }
        let is_first = is_ready && is_on && !world.kept.has_begun;
        if is_first {
            let usual = is_there.iter().filter(|name| Thing::of(name).is_some());
            world.kept.began_with = usual.cloned().collect();
            world.kept.has_begun = true;
            is_kept_new = true;
        }
        let is_new = is_kept_new
            || world.is_there != is_there
            || world.files != files
            || world.troubles != troubles;
        world.is_there = is_there;
        world.files = files;
        world.troubles = troubles;
        drop(world);
        let Side {
            kernel,
            told,
            before,
            searching,
            ..
        } = &mut *side;
        let mut searches: Vec<Search> = Vec::new();
        if let Some(kernel) = kernel {
            for problem in told.bring(want, kernel.as_mut()) {
                tracing::error!("The kernel wasn't told everything: {problem}");
            }
            let look_again = told.looks_again();
            let folders = folders.into_values();
            let folders = folders.filter(|(_, is_new)| *is_new || look_again);
            searches.extend(folders.map(|(search, _)| search));
            *searching += usize::from(!searches.is_empty());
            // Only now the old one may go. What it refused, this one refuses as well. If something is hidden from this one, the old one still
            // knows it: whoever hides a folder of keys for a moment would open it otherwise.
            let knows_all = !is_hidden && *searching == 0 && told.is_whole();
            let may_go = |old: &Before| knows_all || old.is_empty();
            if is_ready
                && before.as_ref().is_some_and(may_go)
                && let Some(before) = before.take()
                && let Err(error) = kernel.keep(before)
            {
                tracing::error!("systemd doesn't keep the protection: {error}");
            }
        } else if !is_on
            && let Some(before) = before.take()
            && let Err(error) = systemd::let_go(before)
        {
            tracing::error!("systemd doesn't let go of the protection: {error}");
        }
        let is_old = side.before.as_ref().is_some_and(|old| !old.is_empty());
        let is_closed = is_on && (is_ready && side.kernel.is_some() || is_old);
        let is_new = std::mem::take(&mut side.waits_for_program) || is_new;
        drop(side);
        if self.world().counts_since(is_closed) || is_kept_new {
            self.write_kept();
        }
        (searches, is_new)
    }

    /// Where the lists of others are: they have their own programs, and files with a second name in there are theirs.
    fn inner(&self, search: &Search) -> BTreeSet<PathBuf> {
        let world = self.world();
        let others = world.kept.rules.protected().into_iter();
        let mut names = Vec::new();
        for other in others.filter(|other| *other != search.list) {
            names.extend(places_of(other));
        }
        let links = names
            .iter()
            .filter_map(|name| world.kept.led_to.get(name))
            .flatten();
        let mut all: BTreeSet<PathBuf> = links.cloned().collect();
        all.extend(names.iter().map(|name| self.home.whole(name)));
        all.extend(world.kept.in_trash.keys().cloned());
        all
    }

    /// A file with another name outside of its folder could be opened by that.
    fn protect_other_names(&self, search: &Search) {
        let Place::Here(place) = places::single(&self.home, &search.path, false) else {
            return;
        };
        let usual = Thing::of(&search.list);
        let inner = self.inner(search);
        let skips = |way: &Path| {
            let is_open = way.components().count() == 1
                && way
                    .to_str()
                    .is_some_and(|name| usual.is_some_and(|thing| thing.leaves_open(name)));
            is_open || inner.contains(&search.path.join(way))
        };
        let found = |way: &Path, file: std::os::fd::BorrowedFd| {
            // Something of the system can't be the owner's, whatever is in this folder.
            let is_own = rustix::fs::fstat(file).is_ok_and(|about| about.st_uid == self.home.user);
            let mut side = locked(&self.side);
            let Side { kernel, told, .. } = &mut *side;
            if let (true, Some(kernel)) = (is_own, kernel)
                && let Err(error) =
                    told.other_name(&search.list, file, search.sockets, kernel.as_mut())
            {
                tracing::error!(
                    "{} has another name and isn't protected: {error}",
                    way.display()
                );
            }
        };
        use std::os::fd::AsFd;
        if let Err(error) = doma_protected::with_other_names(place.held.as_fd(), skips, found) {
            tracing::warn!("{} can't be looked through: {error}", search.path.display());
        }
    }

    /// What the owner has said about protected files in their repository. **What isn't written down doesn't count:** the profile service would go by
    /// it, and nobody would know of it after the next start.
    pub(crate) fn includes(&self, changes: &[Include]) -> Result<Included, doma_bus::Error> {
        let _turn = locked(&self.disk);
        let before = self.world().included.clone();
        let mut now = before.clone();
        for change in changes {
            now.apply(change);
        }
        if now != before {
            let file = self.kept.with_file_name(INCLUDED);
            if let Err(error) = keep::save(&file, &now) {
                tracing::error!("What is included can't be written down: {error}");
                return Err(doma_bus::Error::Failed(
                    "The disk is full or can't be written to.".into(),
                ));
            }
            self.world().included = now.clone();
        }
        Ok(now)
    }

    /// Everything that the window shows.
    pub fn state(&self) -> State {
        let world = self.world();
        let links = world.kept.led_to.iter().flat_map(|(place, all)| {
            let of = |thing: &&str| places_of(thing).contains(place);
            let thing = world.kept.rules.protected().into_iter().find(of);
            all.iter().map(move |path| Elsewhere {
                thing: thing.unwrap_or(place).into(),
                path: path.clone(),
                in_trash: false,
            })
        });
        let trashed = world.kept.in_trash.iter().map(|(path, of)| Elsewhere {
            thing: of.thing.clone(),
            path: path.clone(),
            in_trash: true,
        });
        let elsewhere = links.chain(trashed).collect();
        let mut rows = rows(&world.kept.rules);
        for row in &mut rows {
            row.is_there = world.is_there.contains(&row.id) || !world.kept.rules.on;
            if world.files.contains(&row.id) {
                row.is_file = true;
                row.icon = "file".into();
            }
            row.trouble = world.troubles.get(&row.id).cloned().unwrap_or_default();
            row.since = world.kept.since.get(&row.id).copied();
            for allowed in row.programs.iter_mut().filter(|allowed| !allowed.is_usual) {
                let known = allowed
                    .programs
                    .first()
                    .and_then(|program| world.names.get(program));
                if let Some(known) = known {
                    allowed.name.clone_from(&known.name);
                    allowed.icon.clone_from(&known.icon);
                }
            }
        }
        State {
            on: world.kept.rules.on,
            trouble: match world.kept.rules.on {
                true if !world.trouble.is_empty() => world.trouble.clone(),
                true if !world.is_ready => "Doma doesn't know yet which programs are the real ones, so every program can still open your files. It goes on trying.".into(),
                _ => world.disk.clone(),
            },
            rows,
            rules: world.kept.rules.clone(),
            began_with: world.kept.began_with.clone(),
            elsewhere,
        }
    }

    pub fn refused(&self) -> Vec<Refused> {
        self.world().refusals.list()
    }

    /// Something that the owner allows for a while: for the list **Allowed now**, for the kernel, and for the next one of these services.
    pub(crate) fn gives(
        self: &Arc<Self>,
        thing: &str,
        who: Key,
        reach: Reach,
        grant: doma_guard::Grant,
        until: Duration,
    ) {
        debug_assert_eq!(grant.kind, Kind::File);
        {
            let mut world = self.world();
            world
                .running
                .given
                .retain(|given| !(given.who == who && given.thing == thing));
            world.running.given.push(keep::Given {
                thing: thing.into(),
                who,
                reach: reach as u8,
                until: until.as_millis() as u64,
                grant,
            });
        }
        self.tell_at_once(Some(thing), who, reach, Some(until));
        self.write_running();
        // What is picked or in the Trash has the same list.
        self.wakes.places.notify_one();
    }
}

#[cfg(test)]
mod tests;
