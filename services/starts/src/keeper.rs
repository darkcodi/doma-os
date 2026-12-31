//! Decides what may start and what goes.
//!
//! **The first time, nothing goes.** Whatever is there when this computer looks for the first time is allowed: after an update the
//! owner's agents, hooks and shell files go on as they were. A single file says that this has happened, written whole, so a crash
//! before it changes nothing (`services/permissions/src/before.rs` does the same for rooms).
//!
//! **Later, everything that is new or has changed goes** at the start of the computer, before anybody can sign in. If there was an
//! allowed version before, that one takes its place, so that the owner has their aliases also on the morning after somebody has
//! touched `~/.bashrc`.
//!
//! The order is the same as for kept folders: the copy is on the disk, then the note about it, and only then something goes. If the
//! power fails in between, the next start finds it again and does the same once more, under the same name.

use crate::acts::{Bring, Save, Take};
use crate::hand::{Hand, Order};
use crate::kept::{Away, By, State, Store, Vouched};
use crate::look::{Below, Form, Thing, print};
use crate::places::{What, stays};
use crate::settings::Name;
use jiff::Timestamp;
use std::collections::BTreeSet;
use std::io;

/// Where a crash could happen. Tests stop at each of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Looked,
    TextsKept,
    Saved,
    Noted,
    Taken,
    Brought,
    Written,
}

impl Step {
    pub const ALL: [Step; 7] = [
        Step::Looked,
        Step::TextsKept,
        Step::Saved,
        Step::Noted,
        Step::Taken,
        Step::Brought,
        Step::Written,
    ];
}

#[derive(Debug)]
pub struct Keeper {
    pub store: Store,
    pub hand: Hand,
    /// For tests.
    pub stop_at: Option<Step>,
}

type Result<T> = io::Result<T>;

/// Something of the owner, by where it is.
pub type Key = (Below, Option<Name>);

impl Keeper {
    pub fn new(store: Store, hand: Hand) -> Keeper {
        Keeper {
            store,
            hand,
            stop_at: None,
        }
    }

    fn step(&self, step: Step) -> Result<()> {
        match self.stop_at == Some(step) {
            true => Err(io::Error::other(format!("Stopped at {step:?}."))),
            false => Ok(()),
        }
    }

    /// Before anybody can sign in. Returns how many things went.
    pub fn boot(&self) -> Result<usize> {
        let result = self.boot_from(self.store.read()?);
        // The owner should know that nobody has looked. If even that fails, the journal has it. The list may have changed since.
        if let Err(error) = &result
            && let Ok(Some(mut state)) = self.store.read()
        {
            state.trouble = Some(error.to_string());
            let _ = self.store.write(&state);
        }
        result
    }

    fn boot_from(&self, state: Option<State>) -> Result<usize> {
        let things = self.hand.look(self.store.known())?;
        self.step(Step::Looked)?;
        self.keep_texts(&things)?;
        let Some(mut state) = state else {
            let mut state = State::default();
            for thing in &things {
                state.allow(thing, By::Before);
            }
            self.store.write(&state)?;
            self.step(Step::Written)?;
            tracing::info!(
                "From now on, nothing new starts by itself. {} things were there before and may go on.",
                things.len()
            );
            return Ok(0);
        };
        let before = state.clone();
        state.trouble = None;
        let mut strangers = Vec::new();
        for thing in things {
            match state.allows(&thing) {
                // The rest of the file may have changed, and the newest version is the one to go back to.
                true => state.allow(&thing, By::Before),
                // The guard asks about it.
                false if stays(thing.path.as_str()) => {}
                false => strangers.push(thing),
            }
        }
        // Somebody else may have taken it away meanwhile. A failed one that is gone needs no attention any more.
        state.away.retain(|one| one.failed.is_none());
        if strangers.is_empty() {
            if state != before {
                self.store.write(&state)?;
            }
            self.store.tidy(&state);
            return Ok(0);
        }
        let count = strangers.len();
        self.put_away(&mut state, strangers, true)?;
        self.store.tidy(&state);
        Ok(count)
    }

    fn keep_texts(&self, things: &[Thing]) -> Result<()> {
        for thing in things {
            if let (Some(text), Some(content)) = (&thing.text, &thing.content) {
                self.store.keep(text, content)?;
            }
        }
        self.step(Step::TextsKept)
    }

    /// `go_back` puts the last allowed version in its place.
    fn put_away(&self, state: &mut State, things: Vec<Thing>, go_back: bool) -> Result<()> {
        let mut all: Vec<Away> = things.into_iter().map(|thing| away(state, thing)).collect();

        // First the copies.
        let mut saves = Vec::new();
        let mut names: Vec<Option<usize>> = Vec::new();
        for one in &all {
            let to = format!("{}-{}", &one.id[..8], short(one.path.name()));
            // Several settings of one file share a copy.
            let known = |save: &Save| matches!(one.form, Form::Setting(_)) && save.path == one.path;
            names.push(match one.form {
                Form::Odd => None,
                _ => Some(saves.iter().position(known).unwrap_or_else(|| {
                    let path = one.path.clone();
                    saves.push(Save { path, to });
                    saves.len() - 1
                })),
            });
        }
        let saved = self.hand.act(Order::Save(saves))?;
        self.step(Step::Saved)?;
        for (one, name) in all.iter_mut().zip(names) {
            match name.and_then(|name| saved.get(name)) {
                Some(Ok(file)) => one.file = file.clone(),
                Some(Err(error)) => {
                    tracing::warn!("There is no copy of ~/{}: {error}", one.path.as_str());
                    // The setting itself is in the list, so only the file around it has no copy.
                    if !matches!(one.form, Form::Setting(_)) {
                        one.form = Form::Odd;
                    }
                }
                None => {}
            }
        }

        // Then the note, and only now they go.
        for one in &all {
            state.put_away(one.clone());
        }
        self.store.write(state)?;
        self.step(Step::Noted)?;
        let mut takes: Vec<Take> = Vec::new();
        let mut whose: Vec<usize> = Vec::new();
        for one in &all {
            let allowed = state.allowed(&one.path, one.setting.as_ref());
            let allowed = allowed.filter(|_| go_back);
            match &one.form {
                Form::Odd => takes.push(Take::Rename {
                    path: one.path.clone(),
                }),
                Form::File | Form::Link(_) => {
                    let instead = allowed.and_then(|one| {
                        let text = self.store.text(one.text.as_deref()?)?;
                        Some((text, one.mode))
                    });
                    let path = one.path.clone();
                    let text = one.text.clone();
                    takes.push(Take::File {
                        path,
                        text,
                        instead,
                    });
                }
                Form::Setting(format) => {
                    let value = allowed.and_then(|one| one.value.clone());
                    let change = (one.setting.clone().unwrap_or_default(), value);
                    let same = |take: &Take| matches!(take, Take::Settings { path, .. } if *path == one.path);
                    match takes.iter().position(same) {
                        Some(at) => {
                            if let Take::Settings { changes, .. } = &mut takes[at] {
                                changes.push(change);
                            }
                            whose.push(at);
                            continue;
                        }
                        None => takes.push(Take::Settings {
                            path: one.path.clone(),
                            format: *format,
                            changes: vec![change],
                        }),
                    }
                }
            }
            whose.push(takes.len() - 1);
        }
        let taken = self.hand.act(Order::Take(takes))?;
        self.step(Step::Taken)?;
        for (one, at) in all.iter_mut().zip(whose) {
            match taken.get(at) {
                Some(Ok(Some(file))) => one.file = Some(file.clone()),
                Some(Ok(None)) => {}
                Some(Err(error)) => one.failed = Some(error.clone()),
                None => one.failed = Some("Nobody knows whether it went.".into()),
            }
            match &one.failed {
                None => tracing::warn!("Put away: {}", describe(one)),
                Some(error) => tracing::error!("Still there: {}: {error}", describe(one)),
            }
            state.put_away(one.clone());
        }
        self.store.write(state)?;
        self.step(Step::Written)
    }

    pub fn state(&self) -> Result<Option<State>> {
        self.store.read()
    }

    /// The owner says that these may start. They come back, and count as allowed only if that is what was put away.
    pub fn allow(&self, ids: &[String]) -> Result<Vec<std::result::Result<(), String>>> {
        let Some(mut state) = self.store.read()? else {
            return Ok(vec![Err("Nothing is put away.".into()); ids.len()]);
        };
        let mut results = vec![Err("That isn't put away any more.".into()); ids.len()];
        let mut back: Vec<(usize, Away)> = Vec::new();
        for (at, id) in ids.iter().enumerate() {
            back.extend(
                state
                    .away
                    .iter()
                    .find(|one| one.id == *id)
                    .map(|one| (at, one.clone())),
            );
        }
        // A link only leads somewhere again once its file is back.
        back.sort_by_key(|(_, one)| matches!(one.form, Form::Link(_)));
        for (at, one) in &back {
            results[*at] = self.bring_back(one)?;
        }
        self.step(Step::Brought)?;
        let things = self.hand.look(self.store.known())?;
        let mut copies = Vec::new();
        for (at, one) in back {
            if results[at].is_err() {
                continue;
            }
            let is_it = |thing: &&Thing| thing.path == one.path && thing.setting == one.setting;
            let thing = match things.iter().find(is_it) {
                Some(thing) => thing.clone(),
                // Nothing names this script now. Its text was compared on the way back.
                None if one.what == What::Script => thing(&one),
                None => Thing {
                    print: String::new(),
                    ..thing(&one)
                },
            };
            if thing.print != one.print {
                results[at] = Err(format!(
                    "~/{} is back, but it isn't what was put away. Look at it before the next restart.",
                    one.path.as_str()
                ));
                continue;
            }
            self.keep_texts(std::slice::from_ref(&thing))?;
            state.allow(&thing, By::Owner);
            state.away.retain(|other| other.id != one.id);
            // What stayed in its folder has no copy.
            copies.extend(one.file.filter(|_| one.form != Form::Odd));
        }
        self.store.write(&state)?;
        self.step(Step::Written)?;
        // The copies go last, and only if nobody else needs them.
        copies.sort();
        copies.dedup();
        copies.retain(|file| {
            state
                .away
                .iter()
                .all(|other| other.file.as_ref() != Some(file))
        });
        if !copies.is_empty() {
            let _ = self.hand.act(Order::Forget(copies));
        }
        self.store.tidy(&state);
        Ok(results)
    }

    fn bring_back(&self, one: &Away) -> Result<std::result::Result<(), String>> {
        let order = match &one.form {
            // It never went.
            _ if one.failed.is_some() => return Ok(Ok(())),
            Form::Setting(format) => {
                let change = (one.setting.clone().unwrap_or_default(), one.value.clone());
                Order::Settle(vec![(one.path.clone(), *format, vec![change])])
            }
            _ => Order::Bring(vec![Bring {
                path: one.path.clone(),
                form: one.form.clone(),
                from: one.file.clone(),
                text: one.text.clone(),
                mode: one.mode,
                older: one.older.clone(),
            }]),
        };
        let done = self.hand.act(order)?.pop();
        Ok(done
            .unwrap_or_else(|| Err("Nobody knows whether it came back.".into()))
            .map(|_| ()))
    }

    /// The owner has changed these in a window of Doma, so nobody has to ask about them.
    pub fn declare(&self, paths: &BTreeSet<Below>) -> Result<()> {
        let Some(mut state) = self.store.read()? else {
            return Ok(());
        };
        let mut things = self.hand.look(self.store.known())?;
        // Also what is allowed already: it is another file now, and the guard would ask about it.
        things.retain(|thing| paths.contains(&thing.path));
        if things.is_empty() {
            return Ok(());
        }
        self.keep_texts(&things)?;
        for thing in &things {
            state.allow(thing, By::Doma);
        }
        self.store.write(&state)
    }

    /// The guard has asked the owner about these, and they say that it was them. What such a file names comes along: they have written that, too.
    pub fn vouch(&self, all: &[Vouched]) -> Result<()> {
        let Some(mut state) = self.store.read()? else {
            return Ok(());
        };
        let mut things = self.hand.look(self.store.known())?;
        let is_one = |thing: &Thing| {
            let mut all = all.iter();
            thing.setting.is_none()
                && all.any(|one| one.path == thing.path && one.print == thing.print)
        };
        let known: BTreeSet<Below> = things
            .iter()
            .filter(|thing| is_one(thing))
            .map(|thing| thing.path.clone())
            .collect();
        let is_named = |thing: &Thing| {
            thing
                .because
                .as_ref()
                .is_some_and(|because| known.contains(because))
        };
        things
            .retain(|thing| known.contains(&thing.path) || is_named(thing) && !state.allows(thing));
        if things.is_empty() {
            return Ok(());
        }
        self.keep_texts(&things)?;
        for thing in &things {
            state.allow(thing, By::Owner);
        }
        self.store.write(&state)
    }

    /// The owner takes a permission back. It goes at once, and what already runs goes on until the restart.
    pub fn take_back(&self, keys: &[Key]) -> Result<()> {
        let Some(mut state) = self.store.read()? else {
            return Ok(());
        };
        let is_one = |path: &Below, setting: &Option<Name>| {
            keys.iter().any(|key| key.0 == *path && key.1 == *setting)
        };
        state.allowed.retain(|one| !is_one(&one.path, &one.setting));
        let mut things = self.hand.look(self.store.known())?;
        things.retain(|thing| is_one(&thing.path, &thing.setting));
        if things.is_empty() {
            return self.store.write(&state);
        }
        self.put_away(&mut state, things, false)?;
        // Nobody needs a balloon about what they have just done.
        for one in &mut state.away {
            one.told |= is_one(&one.path, &one.setting);
        }
        self.store.write(&state)
    }

    /// The owner has seen a balloon about these.
    pub fn told(&self, ids: &[String]) -> Result<()> {
        let Some(mut state) = self.store.read()? else {
            return Ok(());
        };
        for one in &mut state.away {
            one.told |= ids.contains(&one.id);
        }
        state.trouble = None;
        self.store.write(&state)
    }
}

/// The entry for something that goes. The same thing always gets the same number.
fn away(state: &State, thing: Thing) -> Away {
    let allowed = state.allowed(&thing.path, thing.setting.as_ref());
    let setting = serde_json::to_string(&thing.setting).unwrap_or_default();
    let id = print(&[
        thing.path.as_str().as_bytes(),
        setting.as_bytes(),
        thing.print.as_bytes(),
    ]);
    Away {
        id: id[..16].into(),
        older: allowed.and_then(|one| one.text.clone()),
        changed: allowed.is_some(),
        path: thing.path,
        setting: thing.setting,
        what: thing.what,
        form: thing.form,
        print: thing.print,
        text: thing.text,
        mode: thing.mode,
        value: thing.value,
        because: thing.because,
        file: None,
        when: Timestamp::now(),
        told: false,
        failed: None,
    }
}

/// The other way round.
fn thing(one: &Away) -> Thing {
    Thing {
        path: one.path.clone(),
        setting: one.setting.clone(),
        what: one.what,
        form: one.form.clone(),
        print: one.print.clone(),
        mode: one.mode,
        text: one.text.clone(),
        content: None,
        value: one.value.clone(),
        because: one.because.clone(),
        stamp: String::new(),
    }
}

/// Names of 255 bytes are possible, and one with a number in front has to fit, too.
fn short(name: &str) -> String {
    let start = name.chars().count().saturating_sub(60);
    name.chars().skip(start).collect()
}

fn describe(one: &Away) -> String {
    match &one.setting {
        Some(setting) => format!("{} in ~/{}", setting.join("."), one.path.as_str()),
        None => format!("~/{}", one.path.as_str()),
    }
}
