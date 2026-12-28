//! What always has to be true. Debug builds check it after every change, and the tests after every step of long random sequences.

use std::collections::BTreeSet;

use super::display::Display;
use super::{Wm, place};

impl Wm {
    /// Checks all rules, and names the first one that is broken.
    pub fn check(&self) -> Result<(), String> {
        self.check_windows()?;
        self.check_order()?;
        self.check_focus()?;
        self.check_places()
    }

    fn check_windows(&self) -> Result<(), String> {
        for (id, window) in &self.windows {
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
            is(window.parent.is_none() || !window.maximized, || {
                format!("window {id} is a dialog and maximized")
            })?;
            is(window.parent.is_none() || window.half.is_none(), || {
                format!("window {id} is a dialog on a half")
            })?;
            is(!window.maximized || window.half.is_none(), || {
                format!("window {id} is maximized on a half")
            })?;
        }
        Ok(())
    }

    fn check_order(&self) -> Result<(), String> {
        let order: BTreeSet<_> = self.order.iter().copied().collect();
        is(
            order.len() == self.order.len() && order.iter().eq(self.windows.keys()),
            || "the order doesn't list every window once".into(),
        )?;
        let mut families = BTreeSet::new();
        let mut last = None;
        for id in &self.order {
            let family = self.root(*id);
            if family != last {
                is(families.insert(family), || {
                    format!("the family of window {id} is torn apart")
                })?;
                is(family == Some(*id), || {
                    format!("window {id} isn't in front of its parent")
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
        for (id, window) in &self.windows {
            if !window.here || window.fullscreen.is_some() || self.is_carried(*id) {
                continue;
            }
            let content = self.content(window);
            let handle = self.frame(window).handle(content);
            let rooms = self.layout.all().iter().map(Display::usable);
            is(place::within_reach(handle, rooms), || {
                format!("window {id} is out of reach at {content:?}")
            })?;
            let target = self.target(window);
            let limits = self.limits(window);
            is(
                target.is_empty() || limits.clamp(target.size()) == target.size(),
                || format!("window {id} should be {target:?}, against {limits:?}"),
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
