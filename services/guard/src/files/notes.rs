//! From a note of the kernel to a line in the list, a line in the log, and a balloon.

use super::refusals::{Case, QUIET, Sort, Then, above, people, people_without, wanted};
use super::{Files, World, nix};
use doma_guard::files::{InStore, Program, Refused, Thing, Wanted, Why};
use doma_guard::{Answer, Entry, Kind, clean};
use doma_protected::{Doubt, Hook, Refusal};
use doma_who::Chain;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// So many processes with code from elsewhere are remembered.
const MOST: usize = 1000;
/// Parts of Doma that go through files by themselves. The owner hasn't asked for that, so they hear nothing of it.
const QUIET_PARTS: [&str; 9] = [
    "doma-greeter",
    "doma-lock",
    "doma-lookout",
    "doma-loose-keys",
    "doma-portal",
    "doma-room",
    "doma-search",
    "doma-taskbar",
    "doma-watcher",
];

/// Firefox starts it each time it closes, to send what it reports to Mozilla. **It must not be on the list:** it hands any file to a server on this
/// computer, whoever starts it. Firefox sends the same by itself at its next start, so nobody misses anything, and nobody has to hear of it.
const SENDS_REPORTS: &str = "firefox*:lib/firefox*/pingsender";

/// Shells and Git start these in each project, and their look goes on without what they can't open.
const HOOKS: [&str; 2] = ["doma-project", "doma-push-check"];

impl Files {
    /// What the kernel has refused. It looks through a lot of `/proc` for each program, so it has a thread of its own, one batch after the other:
    /// thousands of programs that are refused in the same moment hold up nobody who waits for the guard.
    pub async fn heard(self: &Arc<Self>, notes: Vec<Refusal>) {
        let files = self.clone();
        let done = tokio::task::spawn_blocking(move || files.takes_down(notes)).await;
        if let Err(error) = done {
            tracing::error!("Refusals are lost: {error}");
        }
    }

    fn takes_down(self: &Arc<Self>, notes: Vec<Refusal>) {
        for note in notes {
            let Some(first) = note.processes.first() else {
                continue;
            };
            let who = (first.id, first.since);
            match note.what {
                Hook::LoadCode => self.has_foreign_code(who, note.file),
                // A room needs to see what its app starts. This isn't a file the owner can allow. Log once, without any of its words.
                Hook::Control => {
                    let mut world = self.world();
                    if let Some(room) = world.running.rooms.iter_mut().find(|room| room.who == who)
                        && !room.refused_inspection
                    {
                        room.refused_inspection = true;
                        tracing::warn!(
                            room = who.0,
                            since = who.1,
                            "The guard refused a room's inspection of a protected process"
                        );
                    }
                }
                Hook::StartControlled => {}
                _ => self.has_refused(note, who),
            }
        }
    }

    fn has_refused(self: &Arc<Self>, note: Refusal, who: (i32, u64)) {
        let Some((thing, is_above)) = self.thing_of_number(note.thing) else {
            return;
        };
        let sort = match wanted(note.what) {
            _ if is_above => Sort::Above,
            Wanted::Make => Sort::New,
            _ => Sort::File,
        };
        let now = Instant::now();
        let again = self.world().refusals.again(who, &thing, sort, now);
        if let Some(then) = again {
            self.follow(then);
            return;
        }
        // It could end at any moment, so all of `/proc` is read first.
        let chain = self.guard.reader.of(who.0, who.1);
        // While it ends, its file and its words are gone a moment before its number, and the kernel has written down more than that.
        let chain = chain.filter(|chain| chain.first().file.is_some());
        let mut case = self.case(&note, who, thing, chain.as_ref());
        case.sort = sort;
        match sort {
            Sort::File => {}
            Sort::New => {
                // Programs write beside keys and into the profile of Firefox now and then, and miss nothing without.
                case.is_loud &= Thing::of(&case.refused.thing).is_none();
            }
            Sort::Above => {
                // Nobody who may open it could do that either, so there is nothing to allow.
                case.refused.file = self.place_above(&note.file, &case.refused.thing);
                case.refused.can_allow = false;
                case.for_good = None;
                case.above.clear();
            }
        }
        let is_unclear = case.refused.why == Why::BuiltHere;
        let place = self.slow.clone().try_acquire_owned();
        if is_unclear
            && let Some(folder) = nix::name(case.program.as_ref())
            && let Ok(place) = place
        {
            // It may only have just come. Nix says so in a moment.
            let files = self.clone();
            tokio::spawn(async move {
                let store = files.store.clone();
                let proof = tokio::task::spawn_blocking(move || {
                    let _place = place;
                    // A system that has just been installed can prove a folder that was already in the store.
                    store.are_real(&BTreeSet::from([folder]))
                });
                let mut case = case;
                if proof.await.unwrap_or(false) {
                    case.refused.why = Why::TooNew;
                    case.is_loud = false;
                    files.world().all_anew = true;
                    files.wakes.programs.notify_one();
                }
                let then = files.world().refusals.add(case, Instant::now());
                files.follow(then);
            });
            return;
        }
        let then = self.world().refusals.add(case, now);
        self.follow(then);
    }

    /// Puts together everything that is known.
    fn case(&self, note: &Refusal, who: (i32, u64), thing: String, chain: Option<&Chain>) -> Case {
        // If it has ended, the nearest one above it that hasn't. Nobody waits for the lock below while this looks for it.
        let rest = note.processes.iter().skip(1).filter(|_| chain.is_none());
        let still = rest
            .filter_map(|one| self.guard.reader.of(one.id, one.since))
            .next();
        let world = self.world();
        let room = world.running.rooms.iter().find(|room| {
            let mut all = note.processes.iter();
            all.any(|one| (one.id, one.since) == room.who)
        });
        let mut case = Case {
            who,
            is_loud: true,
            ..Case::default()
        };
        let mut refused = Refused {
            file: self.place(&note.file, &thing),
            thing,
            wanted: wanted(note.what),
            ..Refused::default()
        };
        if let Some(chain) = chain {
            case.by = self.guard.by(chain);
            let folder = chain.first().folder.as_deref();
            case.folder = folder
                .map(|folder| clean(&self.guard.short(folder), 200))
                .unwrap_or_default();
        }
        if let Some(room) = room {
            // What is in a room is the app, also where `doma-room` opens the file for it.
            refused.who = clean(&room.room.name, 60);
            case.program = format!("app {}", room.room.app);
            let listed = room.room.listed();
            case.for_good = (room.is_real || matches!(listed, doma_guard::files::Program::App(_)))
                .then_some(listed)
                .filter(|listed| !listed.does_what_others_say());
            case.above = vec![(room.who, refused.who.clone())];
            refused.can_allow = true;
            case.refused = refused;
            return case;
        }
        match chain {
            Some(chain) => {
                let first = chain.first();
                (refused.who, refused.starter, refused.started) = people(chain);
                case.program = first.file.as_deref().map_or_else(
                    || first.name.clone(),
                    |file| file.to_string_lossy().into_owned(),
                );
                case.above = above(chain);
                if is_quiet(chain) {
                    case.is_loud = false;
                }
            }
            None => {
                // Only what the kernel has written down.
                let name = clean(&note.processes[0].name, 20);
                let file = Some(note.program.as_path()).filter(|file| file.is_absolute());
                (refused.who, refused.starter, refused.started) =
                    people_without(&name, file, still.as_ref());
                if let Some(chain) = &still {
                    case.above = above(chain);
                    case.by = self.guard.by(chain);
                }
            }
        }
        // Many programs have ended by now, and then only the kernel knows what they were.
        let file = chain.and_then(|chain| chain.first().file.clone());
        let file = file.or_else(|| Some(note.program.clone()).filter(|file| file.is_absolute()));
        case.program = match &file {
            Some(file) => file.to_string_lossy().into_owned(),
            None => note.processes[0].name.clone(),
        };
        if let Some(file) = &file {
            self.look_closer(&world, note, file, &mut case, &mut refused);
        }
        refused.can_allow = case.for_good.is_some() || !case.above.is_empty();
        case.refused = refused;
        case
    }

    /// Whether it could be on the list, and why it was refused if it is.
    fn look_closer(
        &self,
        world: &World,
        note: &Refusal,
        file: &Path,
        case: &mut Case,
        refused: &mut Refused,
    ) {
        let Some(found) = InStore::of(file) else {
            refused.why = why_of(note.doubt, false);
            return;
        };
        let is_named = world
            .with_helpers(&refused.thing)
            .any(|line| line.fits(&found));
        let is_real = world
            .found
            .programs
            .values()
            .any(|files| files.contains(file))
            || nix::name(file).is_some_and(|name| self.store.is_proven(&name));
        refused.why = why_of(note.doubt, is_named);
        if refused.why == Why::ForeignCode {
            let from = world.foreign.get(&case.who).and_then(|all| all.first());
            refused.from = from
                .and_then(|file| file.parent())
                .map(|folder| clean(&self.guard.short(folder), 200))
                .unwrap_or_default();
        }
        if is_named && refused.why == Why::NotListed {
            // The kernel doesn't know this one.
            refused.why = if is_real { Why::TooNew } else { Why::BuiltHere };
            if is_real {
                case.is_loud = false;
                self.wakes.programs.notify_one();
            }
        }
        if is_real && Program::from(SENDS_REPORTS).fits(&found) {
            case.is_loud = false;
        }
        let program = found.program();
        if refused.why == Why::NotListed
            && note.doubt != Doubt::Room
            && is_real
            && !program.does_what_others_say()
        {
            case.for_good = Some(program);
        }
    }

    /// `~/.ssh/id_ed25519`. For some hooks the kernel knows only the name of the file.
    pub(super) fn place(&self, file: &Path, thing: &str) -> String {
        if file.is_absolute() {
            return clean(&self.guard.short(file), 200);
        }
        let place = Thing::of(thing).map_or(thing, |thing| thing.place);
        // A single file can be on the list by itself.
        let is_itself = Path::new(place).file_name() == Some(file.as_os_str());
        match file.as_os_str().is_empty() || is_itself {
            true => clean(place, 200),
            // Which folder it is in, if there are more of them, isn't known.
            false => clean(&format!("{} in {place}", file.display()), 200),
        }
    }

    /// `~/.config`, which something on the list is in. The kernel says only its name.
    fn place_above(&self, name: &Path, thing: &str) -> String {
        let places: Vec<PathBuf> = {
            let world = self.world();
            let names = super::places_of(thing);
            let links = names.iter().filter_map(|name| world.kept.led_to.get(name));
            let places = names.iter().map(|name| self.home.whole(name));
            places.chain(links.flatten().cloned()).collect()
        };
        let mut above = places.iter().flat_map(|place| place.ancestors().skip(1));
        let known = above.find(|folder| folder.file_name() == Some(name.as_os_str()));
        clean(&self.guard.short(known.unwrap_or(name)), 200)
    }

    /// Does what comes of it: the log, the balloon, and a look once it is over.
    fn follow(self: &Arc<Self>, then: Then) {
        if then.is_new {
            let case = self.world().refusals.get(then.id).cloned();
            if let Some(case) = case {
                self.write(&case, 1);
            }
        }
        if then.is_second {
            let files = self.clone();
            tokio::spawn(async move { files.write_when_quiet(then.id).await });
        }
        if then.balloon {
            self.wakes.refused.notify_one();
        }
    }

    async fn write_when_quiet(self: Arc<Self>, id: u64) {
        let mut wait = QUIET;
        loop {
            tokio::time::sleep(wait).await;
            let left = self.world().refusals.quiet(id, Instant::now());
            match left {
                Err(left) => wait = left,
                Ok(Some((case, times))) => return self.write(&case, times),
                Ok(None) => return,
            }
        }
    }

    fn write(&self, case: &Case, times: u32) {
        let refused = &case.refused;
        let short = case.program.rsplit('/').next().unwrap_or(&case.program);
        self.guard.write(Entry {
            kind: Kind::File,
            program: match refused.who.as_str() {
                "" => clean(short, 60),
                who => who.into(),
            },
            what: refused.file.clone(),
            folder: case.folder.clone(),
            by: case.by.clone(),
            answer: Answer::NotAllowed,
            item: refused.thing.clone(),
            // Why it was refused although it seems to be on the list.
            used: refused.because(),
            times,
            ..Entry::default()
        });
    }

    /// A program on the list has loaded something that nobody knows. If that turns out to be real, it is as if nothing had been.
    fn has_foreign_code(self: &Arc<Self>, who: (i32, u64), file: PathBuf) {
        let folder = nix::name(&file);
        {
            let mut world = self.world();
            if world.foreign.len() >= MOST {
                let reader = &self.guard.reader;
                world.foreign.retain(|who, _| reader.is_there(*who));
            }
            if world.foreign.len() >= MOST {
                return;
            }
            let all = world.foreign.entry(who).or_default();
            if all.len() < MOST {
                all.push(file.clone());
            }
        }
        let Some(folder) = folder else {
            return;
        };
        let files = self.clone();
        tokio::task::spawn_blocking(move || {
            if files
                .store
                .prove(&BTreeSet::from([folder.clone()]))
                .real
                .is_empty()
            {
                return;
            }
            let place = Path::new("/nix/store").join(folder);
            let mut side = super::locked(&files.side);
            let mut world = files.world();
            world.found.code.insert(place.clone());
            let is_over = world.foreign.get_mut(&who).is_none_or(|all| {
                all.retain(|one| *one != file);
                all.is_empty()
            });
            if is_over {
                world.foreign.remove(&who);
            }
            drop(world);
            if let Some(kernel) = &mut side.kernel {
                let known = kernel.know_code(&place);
                let done = if is_over {
                    known.and_then(|()| kernel.trust_again(who))
                } else {
                    known
                };
                if let Err(error) = done {
                    tracing::error!("{} isn't known: {error}", place.display());
                }
            }
        });
    }

    /// The thing on the list that a number of the kernel belongs to, also for what was picked or is in the Trash, and whether it is about a
    /// folder above it.
    fn thing_of_number(&self, number: u32) -> Option<(String, bool)> {
        let side = super::locked(&self.side);
        let (thing, is_above) = side.told.thing_of(number)?;
        Some((thing.to_owned(), is_above))
    }
}

fn why_of(doubt: Doubt, is_named: bool) -> Why {
    match doubt {
        Doubt::Code => Why::ForeignCode,
        Doubt::Controlled => Why::Watched,
        Doubt::Room if is_named => Why::InContainer,
        Doubt::Room | Doubt::None => Why::NotListed,
    }
}

/// Whether a part of Doma has done it by itself.
fn is_quiet(chain: &Chain) -> bool {
    let first = chain.first();
    if chain
        .program_of_doma()
        .is_some_and(|name| HOOKS.contains(&name))
    {
        return true;
    }
    QUIET_PARTS.contains(&first.name.as_str())
        && (chain.part_of_doma().is_some()
            || chain.service_of_doma().is_some()
            || first.name == "doma-room")
}
