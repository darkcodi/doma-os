//! A step that writes into Firefox: what is remembered before the first file is touched, what comes of it, and what happens to one that a crash has
//! interrupted.

use super::settings::put;
use super::{Failed, FirefoxNow, Memory, Plan, Seen, Step, checksum, is_same_order, marks};
use crate::key::{Key, Part};
use crate::value::{Settings, Value, is_like};
use std::collections::{BTreeMap, BTreeSet};

impl Plan {
    /// Without these extensions, because nobody could get them. The service writes this one into Firefox, and [`begin`]s with the whole one, so that
    /// they are remembered as [failed](super::Seen::failed).
    pub fn without(&self, extensions: &BTreeSet<String>) -> Plan {
        let mut plan = self.clone();
        let is_out = |key: &Key, value: Option<&Value>| match (key, value) {
            (Key::Extension(id), _) => extensions.contains(id),
            (Key::Theme, Some(Value::Text(id))) => extensions.contains(id),
            _ => false,
        };
        plan.changes
            .retain(|key, value| !is_out(key, value.as_ref()));
        plan.whole.retain(|key, value| !is_out(key, Some(value)));
        plan.get.retain(|id| !extensions.contains(id));
        plan
    }
}

/// For [`Seen::done`].
pub(super) fn mark(plan: &Plan, start: Option<u64>) -> String {
    checksum(format!("{start:?} {plan:?}"))
}

/// Goes into the memory once all new files are `ready` beside the old ones, and before the first one is in its place. If the computer stops then,
/// [`resume`] knows what this was about.
pub fn begin(
    memory: &Memory,
    now: &FirefoxNow,
    plan: &Plan,
    ready: BTreeMap<String, String>,
) -> Memory {
    let mut memory = memory.clone();
    let seen = memory.seen.entry(now.folder.clone()).or_default();
    seen.step = Some(Step {
        plan: plan.clone(),
        start: now.start,
        ready,
        import: seen.import.clone(),
    });
    if let Some(tree) = &plan.bookmarks {
        marks::begin(seen, now.bookmarks.as_ref(), tree);
    }
    memory
}

/// How a step ends that a crash has interrupted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resume {
    /// These files are still ready and have to get to their place. Then it is [`written`].
    Finish(BTreeSet<String>),
    /// All files that are ready have to go. Then it is [`taken_back`].
    TakeBack,
}

/// `start` is the [last start](FirefoxNow::start) of this Firefox, and `there` has the checksum of each file that is in its place now.
pub fn resume(step: &Step, start: Option<u64>, there: &BTreeMap<String, String>) -> Resume {
    let is_there = |(name, checksum): &(&String, &String)| there.get(*name) == Some(*checksum);
    // Firefox has written its files since, and whatever is ready was made from the old ones.
    if start != step.start || !step.ready.iter().any(|file| is_there(&file)) {
        return Resume::TakeBack;
    }
    let left = step.ready.iter().filter(|file| !is_there(file));
    Resume::Finish(left.map(|(name, _)| name.clone()).collect())
}

/// Every file is in its place, and Firefox was read once more. What isn't there now didn't work, and is tried again after the next start.
pub fn written(memory: &Memory, now: &FirefoxNow) -> Memory {
    end(memory, now, true)
}

/// Nothing is ready any more. What is there nevertheless was written by Doma and not by a person.
pub fn taken_back(memory: &Memory, now: &FirefoxNow) -> Memory {
    end(memory, now, false)
}

fn end(memory: &Memory, now: &FirefoxNow, is_done: bool) -> Memory {
    let mut memory = memory.clone();
    let Some(seen) = memory.seen.get_mut(&now.folder) else {
        return memory;
    };
    let Some(Step {
        plan,
        start,
        import,
        ..
    }) = seen.step.take()
    else {
        return memory;
    };
    if is_done {
        seen.done = Some(mark(&plan, now.start));
    }
    let mut have = seen.settings.take().unwrap_or_default();
    for (key, wish) in &plan.changes {
        one(seen, &mut have, now, &plan, (key, wish.as_ref()), is_done);
    }
    for (number, here) in plan.numbers {
        if have.contains_key(&Key::Container(here)) {
            seen.numbers.insert(number, here);
        }
    }
    seen.settings = Some(have);
    if is_done {
        if plan.ends_import {
            // What an import has erased and never brought back was deleted by nobody, and a part of it is only in this tree.
            seen.import = seen.import.take().filter(|import| import.has_erased());
        }
        // Doma has given out numbers of containers, and new extensions are on their way.
        seen.facts.last_container = now.facts.last_container.or(seen.facts.last_container);
        seen.facts.arriving = now.facts.arriving.clone();
        seen.files.extend(now.files.clone());
    } else if start == now.start {
        // None of the files got to its place, so this is still the one that Firefox takes.
        seen.import = import;
    } else if plan.bookmarks.is_some()
        && let Some(import) = &mut seen.import
    {
        import.is_unsure = true;
    }
    memory
}

/// `C` moves for each key that was written and is there now. A click since then keeps its old one, and the next look finds it.
fn one(
    seen: &mut Seen,
    have: &mut Settings,
    now: &FirefoxNow,
    plan: &Plan,
    (key, wish): (&Key, Option<&Value>),
    is_done: bool,
) {
    let there = now.known.settings.get(key);
    let is_wish = match (key, there, wish) {
        // Behind those of the wish can be others.
        (Key::ContainerOrder, Some(Value::Numbers(has)), Some(Value::Numbers(wish))) => {
            is_same_order(wish, has)
        }
        (Key::EngineOrder, Some(Value::List(has)), Some(Value::List(wish))) => {
            is_same_order(wish, has)
        }
        _ => is_like(there, wish),
    };
    let mut is_there = is_wish && !now.known.unknown.has(key);
    if let Key::Extension(id) = key {
        if plan.park.contains(id) {
            is_there = matches!(there, Some(Value::Extension(one)) if !one.enabled);
            if is_there {
                seen.parked.insert(id.clone());
            }
        } else {
            match wish {
                Some(Value::Extension(one)) if now.facts.arriving.contains(id) => {
                    seen.arriving.insert(id.clone(), one.clone());
                    return;
                }
                None if now.facts.arriving.contains(id) => is_there = false,
                _ if is_there => {
                    seen.parked.remove(id);
                    seen.arriving.remove(id);
                }
                _ => {}
            }
        }
    }
    if let (Key::Theme, Some(Value::Text(id))) = (key, wish)
        && now.facts.arriving.contains(id)
    {
        // It comes on together with its extension.
        return;
    }
    if is_there {
        put(have, key, there);
        if key.part() == Part::Containers {
            // A new one has its place now, and nobody has chosen that.
            let order = &Key::ContainerOrder;
            put(have, order, now.known.settings.get(order));
        }
        // Firefox takes a line out that is its default anyway, and it knows its own engines and themes. It never throws anything else away, so what is
        // missing there was removed by a person.
        let can_refuse = matches!(key.part(), Part::Preferences | Part::Search | Part::Theme);
        if wish.is_some() && can_refuse {
            seen.unstarted.insert(key.clone(), now.start);
        }
    } else if is_done && !key.is_aside() {
        let failed = Failed {
            wish: wish.cloned(),
            start: now.start,
        };
        seen.failed.insert(key.clone(), failed);
    }
}
