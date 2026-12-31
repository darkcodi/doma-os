//! Protected files (docs/PROTECTED_FILES.md): tells the kernel which programs may open which files of the owner, and says what it refused.
//!
//! | File | What it does |
//! | --- | --- |
//! | `mod.rs` | Everything that is known, and what the kernel should know because of that |
//! | `run.rs` | Waits for what happens: refusals, new folders, new packages |
//! | `bus.rs` | `os.doma.GuardFiles1`, and who may call what |
//! | `asks.rs` | Everything that the owner is asked |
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
use doma_guard::files::{InRoom, Program, Refused, State, Step, Thing, rows};
use doma_protected::Reach;
use keep::{Kept, Known, OpenRoom, Picked, Running};
use kernel::{Kernel, Key};
use places::{Expected, FileId, Found as Place, Home};
use refusals::Refusals;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use store::{Found, Store, Wanted};
use systemd::Before;
use tokio::sync::{Notify, Semaphore};
use told::{List, Processes, Told, Want};

/// So long somebody else's drive can hold up a look at a folder.
const DRIVE: Duration = Duration::from_secs(3);
/// So many things that strangers ask for can be under way.
const AT_ONCE: usize = 8;
/// After so many times without an answer of Nix, only something new in the store is a reason to ask again.
const TRIES: u32 = 8;
/// What a program could fill the memory with otherwise.
const MOST_PICKED: usize = 500;
const MOST_ROOMS: usize = 500;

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
    pub(crate) wakes: Wakes,
}

/// Each has one listener.
#[derive(Default)]
pub struct Wakes {
    /// Something about the folders or the list is different.
    pub places: Notify,
    /// There could be new programs.
    pub programs: Notify,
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
}

#[derive(Default)]
pub(crate) struct World {
    pub kept: Kept,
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
    troubles: BTreeMap<String, String>,
    /// Why nothing is protected.
    trouble: String,
    /// How often Nix hasn't answered in a row.
    tries: u32,
    /// Why something isn't written down.
    disk: String,
}

/// One thing that is protected, and the folders of it.
struct Asked {
    list: String,
    place: String,
    is_usual: bool,
    sockets: bool,
    /// The whole path of a file, and not the name of a folder.
    single: bool,
}

/// Files with another name somewhere else have to be looked for in these.
struct Search {
    list: String,
    path: PathBuf,
    sockets: bool,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The name of a list for the kernel that belongs to files that were picked, or to something in the Trash.
fn picked(one: &Picked) -> String {
    format!("picked {}", one.number)
}

fn in_trash(item: &std::path::Path) -> String {
    format!("trash {}", item.display())
}

impl World {
    /// Whom a line of the list means, in the store.
    fn programs(&self, thing: &str) -> BTreeSet<PathBuf> {
        let helpers = Thing::of(thing).into_iter().flat_map(|thing| thing.helpers);
        let lines = self.kept.rules.programs(thing).into_iter();
        let lines = lines.chain(helpers.map(|helper| Program::from(*helper)));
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

    /// Everything that has to be looked for on the disk.
    fn asked(&self) -> Vec<Asked> {
        let rules = &self.kept.rules;
        if !rules.on || !self.is_ready {
            return Vec::new();
        }
        let mut all = Vec::new();
        for id in rules.protected() {
            let usual = Thing::of(id);
            let places = match usual {
                Some(thing) => thing.places().map(|place| format!("~/{place}")).collect(),
                None => vec![id.to_owned()],
            };
            for place in places {
                let is_room = place.contains("/doma/rooms/");
                let one = |place: String, is_usual| Asked {
                    list: id.into(),
                    place,
                    is_usual,
                    sockets: usual.is_some() && !is_room,
                    single: false,
                };
                // Where it was before somebody changed the link.
                if let Some(real) = self.kept.links.get(&place).and_then(|real| real.to_str()) {
                    all.push(one(real.into(), false));
                }
                all.push(one(place, usual.is_some()));
            }
        }
        let single = |list: String, path: &std::path::Path| Asked {
            list,
            place: path.to_string_lossy().into_owned(),
            is_usual: false,
            sockets: false,
            single: true,
        };
        for one in &self.running.picked {
            if rules.protects(&one.thing) {
                let files = one.files.iter().map(|file| single(picked(one), file));
                all.extend(files);
            }
        }
        for (item, thing) in &self.kept.trashed {
            if rules.protects(thing) {
                all.push(single(in_trash(item), item));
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
        for id in self.kept.rules.protected() {
            let usual = Thing::of(id);
            let list = List {
                open: usual.map_or(Vec::new(), |thing| {
                    thing.open.iter().map(|name| (*name).into()).collect()
                }),
                only_root: usual.is_some(),
                programs: self.programs(id),
                processes: self.processes(id),
                places: Vec::new(),
            };
            want.lists.insert(id.into(), list);
        }
        let like = |thing: &str| List {
            programs: self.programs(thing),
            processes: self.processes(thing),
            ..List::default()
        };
        for one in &self.running.picked {
            if self.kept.rules.protects(&one.thing) {
                let mut list = like(&one.thing);
                list.processes.insert(one.who, (one.reach, None));
                want.lists.insert(picked(one), list);
            }
        }
        for (item, thing) in &self.kept.trashed {
            if self.kept.rules.protects(thing) {
                want.lists.insert(in_trash(item), like(thing));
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
        want.code = self.found.code.clone();
        want
    }

    fn wanted(&self) -> Wanted {
        let rules = &self.kept.rules;
        let mut programs: BTreeSet<Program> = BTreeSet::new();
        for id in rules.protected() {
            programs.extend(rules.programs(id));
            let helpers = Thing::of(id).into_iter().flat_map(|thing| thing.helpers);
            programs.extend(helpers.map(|helper| Program::from(*helper)));
        }
        Wanted {
            programs,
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
        let world = World {
            all_anew: true,
            kept: kept.unwrap_or_default(),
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
            wakes: Wakes::default(),
        }
    }

    pub(crate) fn world(&self) -> MutexGuard<'_, World> {
        locked(&self.world)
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

    /// An app starts in its room. What the owner should hear if it may not, and whether something protected can be opened in there.
    pub(crate) fn enters(
        self: &Arc<Self>,
        who: Key,
        room: InRoom,
        is_real: bool,
    ) -> Result<bool, String> {
        let opened = OpenRoom { who, room, is_real };
        let app = opened.room.app.clone();
        let mut may: Vec<(String, Reach)> = Vec::new();
        {
            let mut world = self.world();
            let home = Thing::of_room(&app)
                .filter(|thing| world.kept.rules.on && world.kept.rules.protects(thing.id));
            if let Some(home) = home
                && !world.is_on(home.id, &opened)
            {
                let name = doma_guard::clean(&opened.room.name, 60);
                let name = if name.is_empty() { app } else { name };
                return Err(
                    match opened.room.is(&opened.room.listed()) && !opened.is_real {
                        true => format!(
                            "{name} doesn't start, because its files are protected and Doma can't tell whether this is the real one. You can change that in Control Panel, under Protected files."
                        ),
                        false => format!(
                            "This doesn't start in the room of {name}, because the files in there are protected. Only {name} may open them."
                        ),
                    },
                );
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
                world.running.rooms.push(opened);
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
            let real = files.iter().filter_map(|file| {
                let place = places::single(&home, file, true)?;
                (!place.is_folder).then_some(place.path)
            });
            real.collect::<Vec<PathBuf>>()
        });
        let Ok(Ok(found)) = tokio::time::timeout(DRIVE, found).await else {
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
            for (thing, files) in by_thing {
                let last = world.running.picked.iter().map(|one| one.number).max();
                world.running.picked.push(Picked {
                    number: last.unwrap_or(0) + 1,
                    thing,
                    files,
                    who,
                    reach: reach as u8,
                });
            }
            // The oldest ones have been opened long ago.
            let over = world.running.picked.len().saturating_sub(MOST_PICKED);
            world.running.picked.drain(..over);
        }
        self.write_running();
        self.watch(who);
        self.refresh().await;
    }

    /// Which thing a file belongs to, also behind a link.
    pub(crate) fn thing_at(&self, world: &World, file: &std::path::Path) -> Option<String> {
        let mut links = world.kept.links.iter();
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

    /// Explorer has moved something to the Trash.
    pub(crate) async fn is_trashed(self: &Arc<Self>, thing: String, item: PathBuf) {
        self.world().kept.trashed.insert(item, thing);
        self.write_kept();
        self.refresh().await;
    }

    /// Changes the list, and has the kernel know it when this comes back. `false` if there was nothing to change.
    pub(crate) async fn apply(self: &Arc<Self>, steps: &[Step]) -> bool {
        let done = {
            let mut world = self.world();
            let before = world.kept.rules.clone();
            for step in steps {
                world.kept.rules.apply(step);
            }
            world.kept.rules != before
        };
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
        let store = self.store.clone();
        let known = tokio::task::spawn_blocking(move || {
            let found = match first {
                true => store.search_first(&wanted),
                false => store.search(&wanted, new.as_deref()),
            };
            let names = look::names(&found, &wanted.programs);
            (found, names)
        });
        let Ok((found, names)) = known.await else {
            tracing::error!("Looking for programs has failed");
            return;
        };
        let mut world = self.world();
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

    /// Looks for all folders of the list, and tells the kernel what is different.
    pub async fn refresh(self: &Arc<Self>) {
        let _turn = self.turn.lock().await;
        let asked = self.world().asked();
        let looks: Vec<_> = asked.into_iter().map(|one| self.look_for(one)).collect();
        let mut places = Vec::new();
        let mut missing: Vec<PathBuf> = Vec::new();
        let mut troubles: BTreeMap<String, String> = BTreeMap::new();
        let mut links: BTreeMap<String, PathBuf> = BTreeMap::new();
        let mut gone: Vec<PathBuf> = Vec::new();
        for look in looks {
            let (asked, found) = look.await;
            match found {
                Some(Place::Here(place)) => {
                    if asked.is_usual || (!asked.single && !asked.place.starts_with('/')) {
                        let wanted = self.home.whole(&asked.place);
                        if place.path != wanted {
                            links.insert(asked.place.clone(), place.path.clone());
                        }
                    }
                    places.push((asked, place));
                }
                Some(Place::Missing) if asked.single => gone.push(asked.place.into()),
                Some(Place::Missing) => missing.push(self.home.whole(&asked.place)),
                Some(Place::Not(why)) => _ = troubles.insert(asked.list, why),
                None => _ = troubles.insert(asked.list, "Its drive doesn't answer.".into()),
            }
        }
        let files = self.clone();
        let done =
            tokio::task::spawn_blocking(move || files.tell(places, &gone, &links, troubles)).await;
        let Ok((searches, is_new)) = done else {
            tracing::error!("Telling the kernel has failed");
            return;
        };
        if let Some(expected) = locked(&self.expected).as_mut() {
            expected.wait_for(&missing);
        }
        if !searches.is_empty() {
            let files = self.clone();
            // This can take a while in a large folder, and nobody waits for it.
            tokio::task::spawn_blocking(move || {
                for search in searches {
                    files.protect_other_names(&search);
                }
            });
        }
        if is_new {
            self.wakes.changed.notify_one();
        }
    }

    /// `None` if its drive doesn't answer.
    async fn look_for(&self, asked: Asked) -> (Asked, Option<Place>) {
        let name = asked.place.clone();
        if !locked(&self.stuck).insert(name.clone()) {
            return (asked, None);
        }
        let (home, stuck) = (self.home.clone(), self.stuck.clone());
        let (is_usual, single) = (asked.is_usual, asked.single);
        let look = tokio::task::spawn_blocking(move || {
            let found = match single {
                true => {
                    places::single(&home, name.as_ref(), false).map_or(Place::Missing, Place::Here)
                }
                false => places::find(&home, &name, is_usual),
            };
            locked(&stuck).remove(&name);
            found
        });
        match tokio::time::timeout(DRIVE, look).await {
            Ok(Ok(found)) => (asked, Some(found)),
            _ => (asked, None),
        }
    }

    /// Tells the kernel the difference. Returns where to look for other names, and whether the window has something new to show.
    fn tell(
        &self,
        places: Vec<(Asked, places::Place)>,
        gone: &[PathBuf],
        links: &BTreeMap<String, PathBuf>,
        troubles: BTreeMap<String, String>,
    ) -> (Vec<Search>, bool) {
        let mut side = locked(&self.side);
        let mut world = self.world();
        let is_there: BTreeSet<String> =
            places.iter().map(|(asked, _)| asked.list.clone()).collect();
        let new = |asked: &Asked, id: FileId| !side.told.has_place(&asked.list, id);
        let searches = places
            .iter()
            .filter(|(asked, place)| place.is_folder && new(asked, place.id))
            .map(|(asked, place)| Search {
                list: asked.list.clone(),
                path: place.path.clone(),
                sockets: asked.sockets,
            })
            .collect();
        // The Trash was emptied, or something was put back.
        let trashed = world.kept.trashed.len();
        world.kept.trashed.retain(|item, _| !gone.contains(item));
        let want = world.want(places);
        let (is_ready, is_on) = (world.is_ready, world.kept.rules.on);
        let mut is_kept_new = world.kept.trashed.len() != trashed;
        for (name, real) in links {
            is_kept_new |=
                world.kept.links.insert(name.clone(), real.clone()).as_ref() != Some(real);
        }
        let is_first = is_ready && is_on && !world.kept.has_begun;
        if is_first {
            let usual = is_there.iter().filter(|name| Thing::of(name).is_some());
            world.kept.began_with = usual.cloned().collect();
            world.kept.has_begun = true;
            is_kept_new = true;
        }
        let is_new = is_kept_new || world.is_there != is_there || world.troubles != troubles;
        world.is_there = is_there;
        world.troubles = troubles;
        drop(world);
        let Side {
            kernel,
            told,
            before,
        } = &mut *side;
        if let Some(kernel) = kernel {
            for problem in told.bring(want, kernel.as_mut()) {
                tracing::error!("The kernel wasn't told everything: {problem}");
            }
            // Only now the old one may go. What it refused, this one refuses as well.
            if is_ready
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
        drop(side);
        if is_kept_new {
            self.write_kept();
        }
        (searches, is_new)
    }

    /// A file with another name outside of its folder could be opened by that.
    fn protect_other_names(&self, search: &Search) {
        let Some(place) = places::single(&self.home, &search.path, false) else {
            return;
        };
        let usual = Thing::of(&search.list);
        let inner: BTreeSet<PathBuf> = {
            let world = self.world();
            let own = world.kept.rules.protected().into_iter();
            own.filter(|name| *name != search.list && !name.contains(char::is_whitespace))
                .map(|name| self.home.whole(name))
                .collect()
        };
        let skips = |way: &std::path::Path| {
            let is_open = way.components().count() == 1
                && way
                    .to_str()
                    .is_some_and(|name| usual.is_some_and(|thing| thing.leaves_open(name)));
            is_open || inner.contains(&search.path.join(way))
        };
        let found = |way: &std::path::Path, file: std::os::fd::BorrowedFd| {
            // Something of the system can't be the owner's, whatever is in this folder.
            let is_own = rustix::fs::fstat(file).is_ok_and(|about| about.st_uid == self.home.user);
            let mut side = locked(&self.side);
            let Side { kernel, told, .. } = &mut *side;
            if let (true, Some(number), Some(kernel)) =
                (is_own, told.number_of(&search.list), kernel)
                && let Err(error) = kernel.protect(file, number, search.sockets)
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

    /// Everything that the window shows.
    pub fn state(&self) -> State {
        let world = self.world();
        let mut rows = rows(&world.kept.rules);
        for row in &mut rows {
            row.is_there = world.is_there.contains(&row.id) || !world.kept.rules.on;
            row.trouble = world.troubles.get(&row.id).cloned().unwrap_or_default();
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
