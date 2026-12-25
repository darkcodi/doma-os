//! What always has to be true. Debug builds check it after every change, and the tests after every step of long random sequences.

use std::collections::BTreeSet;

use super::display::Display;
use super::stack::Drawn;
use super::{Wm, place};

impl Wm {
    /// Checks all rules, and names the first one that is broken.
    pub fn check(&self) -> Result<(), String> {
        self.check_stacks()?;
        self.check_order()?;
        self.check_focus()?;
        self.check_places()
    }

    fn check_stacks(&self) -> Result<(), String> {
        let mut found = BTreeSet::new();
        for (id, stack) in &self.stacks {
            is(!stack.windows.is_empty(), || format!("{id:?} is empty"))?;
            is(stack.windows.contains(&stack.front), || {
                format!("the front of {id:?} isn't in it")
            })?;
            is(stack.workspace < self.workspaces, || {
                format!("{id:?} is on a workspace that doesn't exist")
            })?;
            for window in &stack.windows {
                is(found.insert(*window), || {
                    format!("window {window} is in two stacks")
                })?;
                let known = self.windows.get(window);
                is(known.is_some_and(|known| known.stack == *id), || {
                    format!("window {window} doesn't know that it is in {id:?}")
                })?;
            }
        }
        for (id, window) in &self.windows {
            is(found.contains(id), || format!("window {id} is lost"))?;
            is(id.0 < self.next_window, || {
                format!("window {id} could be given out twice")
            })?;
            let mut at = window.parent;
            for _ in 0..super::DEEPEST {
                let Some(parent) = at else { break };
                is(parent != *id, || format!("window {id} is its own dialog"))?;
                let Some(parent) = self.windows.get(&parent) else {
                    return Err(format!("the parent of window {id} is gone"));
                };
                at = parent.parent;
            }
            is(at.is_none(), || format!("window {id} is nested too deep"))?;
            if window.parent.is_some() {
                let alone = self
                    .stacks
                    .get(&window.stack)
                    .is_some_and(|stack| stack.windows.len() == 1);
                is(alone, || format!("window {id} is a dialog and stacked"))?;
            }
        }
        Ok(())
    }

    fn check_order(&self) -> Result<(), String> {
        let order: BTreeSet<_> = self.order.iter().copied().collect();
        is(
            order.len() == self.order.len() && order.iter().eq(self.stacks.keys()),
            || "the order doesn't list every stack once".into(),
        )?;
        let root = |id| {
            let stack = self.stacks.get(id)?;
            Some(self.root_stack(stack.front)?.id)
        };
        let mut families = BTreeSet::new();
        let mut last = None;
        for id in &self.order {
            let family = root(id);
            if family != last {
                is(families.insert(family), || {
                    format!("the family of {id:?} is torn apart")
                })?;
                is(family == Some(*id), || {
                    format!("{id:?} isn't in front of its parent")
                })?;
                last = family;
            }
        }
        Ok(())
    }

    fn check_focus(&self) -> Result<(), String> {
        let Some(active) = self.active else {
            let visible = self.windows.keys().find(|id| self.is_shown(**id));
            return match visible {
                Some(id) if !self.desk => Err(format!("no window is active, but {id} is visible")),
                _ => Ok(()),
            };
        };
        is(self.is_shown(active), || {
            format!("window {active} is active, but nobody can see it")
        })?;
        let blocked = self
            .windows
            .values()
            .any(|window| window.here && window.modal && window.parent == Some(active));
        is(!blocked, || {
            format!("window {active} is active behind its modal dialog")
        })
    }

    fn check_places(&self) -> Result<(), String> {
        is(self.workspace < self.workspaces, || {
            "the current workspace doesn't exist".into()
        })?;
        for stack in self.stacks.values() {
            let front = self.front_of(stack);
            if self.here(front).is_none() || self.fills(stack) {
                continue;
            }
            let content = self.content(stack, front);
            let handle = Drawn::handle(content, &stack.frame, front);
            let rooms = self.layout.all().iter().map(Display::usable);
            is(place::within_reach(handle, rooms), || {
                format!("window {front} is out of reach at {content:?}")
            })?;
            let target = self.target(stack);
            let limits = self.limits(stack);
            is(
                target.is_empty() || limits.clamp(target.size()) == target.size(),
                || format!("window {front} should be {target:?}, against {limits:?}"),
            )?;
        }
        if let Some(window) = self.dragging() {
            is(self.here(window).is_some(), || {
                format!("window {window} is dragged, but gone")
            })?;
        }
        Ok(())
    }
}

fn is(so: bool, otherwise: impl FnOnce() -> String) -> Result<(), String> {
    if so { Ok(()) } else { Err(otherwise()) }
}
