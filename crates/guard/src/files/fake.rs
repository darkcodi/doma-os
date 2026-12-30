//! A made-up guard for protected files. [`crate::fake::Fake`] has one and serves it: `fake.files.refuse(…)`.
//!
//! It keeps the list as the real one does. It never protects anything, and everybody may change it.

use super::{InRoom, InStore, Program, Refused, RoomSaid, Rules, Seen, Settled, State, Step, rows};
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
    /// What the profile said the last time.
    last: Rules,
    trouble: String,
    refused: Vec<Refused>,
    seen: BTreeMap<String, Seen>,
    using: Vec<Seen>,
    answers: VecDeque<Answer>,
    steps: Vec<Step>,
    rooms: Vec<InRoom>,
    room_says: RoomSaid,
    here: u32,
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

    /// Something was refused before, or a moment ago: see [`FakeFiles::tell_refused`]. Returns its number.
    pub fn refuse(&self, refused: Refused) -> u64 {
        let mut world = self.world();
        let id = world.refused.len() as u64 + 1;
        let now = Timestamp::now();
        world.refused.push(Refused {
            id,
            first: now,
            last: now,
            times: refused.times.max(1),
            ..refused
        });
        id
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

    /// The answer to the next **Allow** or to the next list of a profile that opens more. Without one, it is **From now on**.
    pub fn will_say(&self, answer: Answer) {
        self.world().answers.push_back(answer);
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
}

#[zbus::interface(name = "os.doma.GuardFiles1")]
impl FakeFiles {
    fn state(&self) -> Result<String, Error> {
        let world = self.world();
        json(&State {
            on: world.rules.on,
            trouble: world.trouble.clone(),
            rows: rows(&world.rules),
        })
    }

    async fn change(
        &self,
        step: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let step: Step = read(step)?;
        {
            let mut world = self.world();
            if !world.rules.apply(&step) {
                return Err(Error::Refused("This changes nothing.".into()));
            }
            world.steps.push(step);
        }
        let _ = FakeFiles::files_changed(&emitter).await;
        Ok(())
    }

    fn look(&self, program: &str) -> Result<String, Error> {
        if let Some(seen) = self.world().seen.get(program) {
            return json(seen);
        }
        let Some(found) = InStore::of(Path::new(program)) else {
            return json(&Seen {
                name: program.rsplit('/').next().unwrap_or(program).into(),
                why_not:
                    "Other programs can change this one, so it can only be allowed for a while."
                        .into(),
                ..Seen::default()
            });
        };
        let program = found.program();
        let why_not = match program.does_what_others_say() {
            true => "Every program can use this one, so it can only be allowed for a while.",
            false => "",
        };
        json(&Seen {
            name: program.short().into(),
            program: why_not.is_empty().then_some(program),
            why_not: why_not.into(),
            ..Seen::default()
        })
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

    async fn settle(
        &self,
        rules: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<String, Error> {
        let wanted: Rules = read(rules)?;
        let settled = {
            let mut world = self.world();
            let steps = world.rules.wishes_of(&world.last, &wanted);
            let answer = match steps.iter().any(Step::opens) {
                true => world.answers.pop_front().unwrap_or(Answer::Always),
                false => Answer::Always,
            };
            for step in steps.iter().filter(|step| answer.is_yes() || !step.opens()) {
                world.rules.apply(step);
            }
            let waits = answer == Answer::Nobody;
            if !waits {
                world.last = wanted;
            }
            Settled {
                rules: world.rules.clone(),
                waits,
            }
        };
        let _ = FakeFiles::files_changed(&emitter).await;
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

    #[zbus(signal)]
    async fn files_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn refused_something(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}
