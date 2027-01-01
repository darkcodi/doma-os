//! A made-up guard for protected files. [`crate::fake::Fake`] has one and serves it: `fake.files.refuse(…)`.
//!
//! It keeps the list as the real one does. It never protects anything, and everybody may change it.

use super::{
    Elsewhere, InProfile, InRoom, InStore, Include, Included, Program, Refused, RoomSaid, Rules,
    Seen, Settled, State, Step, Thing, Wanted, Why, rows,
};
use crate::client::{json, read};
use crate::{Answer, Verdict};
use doma_bus::{Error, GUARD};
use jiff::Timestamp;
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use zbus::object_server::SignalEmitter;

#[derive(Debug, Default)]
struct World {
    rules: Rules,
    /// What the profile said the last time, if it ever did.
    last: Option<Rules>,
    /// What the profile service heard the last time.
    told: Option<Rules>,
    /// What the profile said when nobody answered.
    open: Option<Rules>,
    began_with: Vec<String>,
    trouble: String,
    refused: Vec<Refused>,
    seen: BTreeMap<String, Seen>,
    using: Vec<Seen>,
    answers: VecDeque<Answer>,
    steps: Vec<Step>,
    rooms: Vec<InRoom>,
    room_says: RoomSaid,
    here: u32,
    picked: Vec<String>,
    trashed: Vec<(String, String)>,
    included: Included,
    elsewhere: Vec<Elsewhere>,
}

#[derive(Debug, Clone, Default)]
pub struct FakeFiles(Arc<Mutex<World>>);

impl FakeFiles {
    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn rules(&self) -> Rules {
        self.world().rules.clone()
    }

    /// What was there before.
    pub fn has_rules(&self, rules: Rules) {
        self.world().rules = rules;
    }

    /// Nothing is protected, for this reason.
    pub fn has_trouble(&self, sentence: &str) {
        self.world().trouble = sentence.into();
    }

    /// These things were there when it began, so the owner has to hear of it once.
    pub fn began_with(&self, things: &[&str]) {
        self.world().began_with = things.iter().map(|thing| thing.to_string()).collect();
    }

    /// Something was refused before, or a moment ago: see [`FakeFiles::tell_refused`]. Returns its number.
    pub fn refuse(&self, refused: Refused) -> u64 {
        let mut world = self.world();
        let id = world.refused.len() as u64 + 1;
        let now = Timestamp::now();
        // As the real one decides it.
        let is_new_file = refused.wanted == Wanted::Make && Thing::of(&refused.thing).is_some();
        let is_loud = !is_new_file && refused.why != Why::TooNew;
        world.refused.push(Refused {
            id,
            first: now,
            last: now,
            times: refused.times.max(1),
            balloon: refused.balloon.or(is_loud.then_some(now)),
            ..refused
        });
        id
    }

    /// The guard was restarted, and nobody knows any more what was refused.
    pub fn forget_refused(&self) {
        self.world().refused.clear();
    }

    /// The signal for the balloon.
    pub async fn tell_refused(&self, bus: &zbus::Connection) -> zbus::Result<()> {
        FakeFiles::refused_something(&SignalEmitter::new(bus, GUARD.path)?).await
    }

    /// What [`super::Files::look`] says about this one. Without it, everything in the Nix store can be allowed.
    pub fn knows(&self, program: &str, seen: Seen) {
        self.world().seen.insert(program.into(), seen);
    }

    pub fn is_used_by(&self, programs: Vec<Seen>) {
        self.world().using = programs;
    }

    /// The answer to the next **Allow** or to the next list of a profile that opens more. Without one, it is **From now on**. After
    /// [`Answer::Nobody`], the list of the profile waits until it says something else.
    pub fn will_say(&self, answer: Answer) {
        self.world().answers.push_back(answer);
    }

    /// The list, as the bus gets it.
    pub fn has(&self) -> State {
        let world = self.world();
        State {
            on: world.rules.on,
            trouble: world.trouble.clone(),
            rows: rows(&world.rules),
            rules: world.rules.clone(),
            began_with: world.began_with.clone(),
            elsewhere: world.elsewhere.clone(),
        }
    }

    /// A step of the owner. `false` if it changes nothing.
    pub fn does(&self, step: Step) -> bool {
        let mut world = self.world();
        let does = world.rules.apply(&step);
        if does {
            world.steps.push(step);
        }
        does
    }

    /// See [`FakeFiles::knows`].
    pub fn sees(&self, program: &str) -> Seen {
        if let Some(seen) = self.world().seen.get(program) {
            return seen.clone();
        }
        let Some(found) = InStore::of(Path::new(program)) else {
            return Seen {
                name: program.rsplit('/').next().unwrap_or(program).into(),
                why_not:
                    "Other programs can change this one, so it can only be allowed for a while."
                        .into(),
                ..Seen::default()
            };
        };
        let program = found.program();
        Seen {
            name: program.short().into(),
            why_not: program.why_not().into(),
            careful: program.careful().into(),
            program: (!program.does_what_others_say()).then_some(program),
            ..Seen::default()
        }
    }

    pub fn are_using(&self) -> Vec<Seen> {
        self.world().using.clone()
    }

    /// Everything that was changed.
    pub fn steps(&self) -> Vec<Step> {
        self.world().steps.clone()
    }

    pub fn rooms(&self) -> Vec<InRoom> {
        self.world().rooms.clone()
    }

    pub fn room_will_say(&self, said: RoomSaid) {
        self.world().room_says = said;
    }

    /// How often a part of Doma has said that it is here.
    pub fn were_here(&self) -> u32 {
        self.world().here
    }

    /// Files that the owner has picked in a dialog.
    pub fn were_picked(&self) -> Vec<String> {
        self.world().picked.clone()
    }

    /// Things and what of them is in the Trash.
    pub fn are_trashed(&self) -> Vec<(String, String)> {
        self.world().trashed.clone()
    }

    /// What it remembers about files in the repository.
    pub fn included(&self) -> Included {
        self.world().included.clone()
    }

    /// What it remembered before.
    pub fn has_included(&self, included: Included) {
        self.world().included = included;
    }

    /// This is protected, too, because of a link or in the Trash.
    pub fn has_elsewhere(&self, elsewhere: Elsewhere) {
        self.world().elsewhere.push(elsewhere);
    }
}

#[zbus::interface(name = "os.doma.GuardFiles1")]
impl FakeFiles {
    fn state(&self) -> Result<String, Error> {
        json(&self.has())
    }

    async fn change(
        &self,
        step: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let step: Step = read(step)?;
        if !self.does(step) {
            return Err(Error::Refused("This changes nothing.".into()));
        }
        let _ = FakeFiles::files_changed(&emitter).await;
        Ok(())
    }

    fn look(&self, program: &str) -> Result<String, Error> {
        json(&self.sees(program))
    }

    fn using(&self, _folder: &str) -> Result<String, Error> {
        json(&self.world().using)
    }

    fn refused(&self) -> Result<String, Error> {
        let world = self.world();
        json(&world.refused.iter().rev().collect::<Vec<_>>())
    }

    async fn allow(
        &self,
        refused: u64,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<String, Error> {
        let verdict = {
            let mut world = self.world();
            let gone = || Error::NotFound("Nobody knows any more what this was about.".into());
            let known = world.refused.iter().find(|one| one.id == refused);
            let thing = known.ok_or_else(gone)?.thing.clone();
            let answer = world.answers.pop_front().unwrap_or(Answer::Always);
            if answer == Answer::Always {
                let program = Program::from("made-up:bin/made-up");
                let step = Step::Allow { thing, program };
                world.rules.apply(&step);
                world.steps.push(step);
            }
            let now = Timestamp::now().as_second();
            let until = now + i64::from(super::MINUTES) * 60;
            Verdict {
                answer,
                until: (answer == Answer::Until)
                    .then(|| Timestamp::from_second(until).ok())
                    .flatten(),
            }
        };
        let _ = FakeFiles::files_changed(&emitter).await;
        json(&verdict)
    }

    /// As the real one, it says at first that it waits, also if a test has the answer ready.
    async fn settle(
        &self,
        profile: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<String, Error> {
        let profile: InProfile = read(profile)?;
        let (settled, is_new) = {
            let mut world = self.world();
            let before = world.rules.clone();
            if !profile.was_seen && profile.rules.is_some() && profile.rules == world.told {
                world.last.clone_from(&profile.rules);
            }
            let wishes = world.rules.wishes_of(world.last.as_ref(), &profile);
            for step in &wishes.now {
                world.rules.apply(step);
            }
            let waits = !wishes.asks.is_empty();
            let mut is_answered = false;
            if waits && world.open != profile.rules {
                let answer = world.answers.pop_front().unwrap_or(Answer::Always);
                is_answered = answer != Answer::Nobody;
                for step in wishes.asks.iter().filter(|_| answer.is_yes()) {
                    world.rules.apply(step);
                }
                world.open = profile.rules.clone().filter(|_| !is_answered);
            }
            if profile.rules.is_some() && (is_answered || !waits) {
                world.last = profile.rules;
            }
            let settled = Settled {
                rules: world.rules.clone(),
                waits,
            };
            world.told = Some(settled.rules.clone());
            (settled, is_answered || world.rules != before)
        };
        if is_new {
            let _ = FakeFiles::files_changed(&emitter).await;
        }
        json(&settled)
    }

    fn room(&self, room: &str) -> Result<String, Error> {
        let room = read(room)?;
        let mut world = self.world();
        world.rooms.push(room);
        json(&world.room_says)
    }

    fn here(&self) {
        self.world().here += 1;
    }

    fn picked(&self, files: &str, _who: zbus::OwnedFd) -> Result<(), Error> {
        let files: Vec<String> = read(files)?;
        self.world().picked.extend(files);
        Ok(())
    }

    fn trashed(&self, thing: &str, item: &str) {
        self.world().trashed.push((thing.into(), item.into()));
    }

    fn include(&self, changes: &str) -> Result<String, Error> {
        let changes: Vec<Include> = read(changes)?;
        let mut world = self.world();
        for change in &changes {
            world.included.apply(change);
        }
        json(&world.included)
    }

    #[zbus(signal)]
    async fn files_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn refused_something(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}
