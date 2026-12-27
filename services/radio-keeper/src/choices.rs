//! Which change of a switch somebody has chosen, and what follows from it.

use doma_switches::{Event, Sort, What};
use std::collections::{BTreeMap, BTreeSet};

/// What was chosen last for each sort of radio, `true` for on, and the switches that are there.
#[derive(Debug, Default)]
pub struct Choices {
    chosen: BTreeMap<Sort, bool>,
    there: BTreeSet<u32>,
}

/// What to do about an event, for all radios of its sort.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// It isn't as it was chosen.
    Turn(bool),
    /// Nobody has chosen anything yet, so it counts as it is.
    Keep(bool),
    /// Somebody has just turned it.
    Chosen(bool),
}

impl Choices {
    pub fn new(chosen: BTreeMap<Sort, bool>) -> Choices {
        Choices {
            chosen,
            there: BTreeSet::new(),
        }
    }

    /// What to turn at the start, in this order.
    pub fn at_the_start(&self) -> Vec<(Sort, bool)> {
        let mut turns = Vec::new();
        // The key for all radios turns around what the kernel did last for all, and the kernel has forgotten that. Without
        // this, somebody would have to press it twice.
        if !self.chosen.is_empty() && self.chosen.values().all(|on| !on) {
            turns.push((Sort::All, false));
        }
        turns.extend(self.chosen.iter().map(|(sort, on)| (*sort, *on)));
        turns
    }

    /// `somebody_new` finds out whether the kernel has a switch of this sort for which this isn't true.
    pub fn event(
        &mut self,
        event: Event,
        somebody_new: impl FnOnce(&dyn Fn(u32) -> bool) -> bool,
    ) -> Step {
        let on = !event.switch.soft;
        let chosen = self.chosen.get(&event.sort).copied();
        match event.what {
            What::Gone => {
                self.there.remove(&event.number);
                Step::Nothing
            }
            What::Added => {
                self.there.insert(event.number);
                match chosen {
                    None => {
                        self.chosen.insert(event.sort, on);
                        Step::Keep(on)
                    }
                    Some(chosen) if chosen != on => Step::Turn(chosen),
                    Some(_) => Step::Nothing,
                }
            }
            What::Changed if chosen == Some(on) => Step::Nothing,
            // A new switch with a memory of its own, as in a ThinkPad: the kernel turns all others of its sort like that one,
            // and says so before it says that there is a new one. Nobody has chosen that.
            What::Changed if somebody_new(&|number| self.there.contains(&number)) => Step::Nothing,
            What::Changed => {
                self.chosen.insert(event.sort, on);
                Step::Chosen(on)
            }
        }
    }
}
