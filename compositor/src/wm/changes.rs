//! What is different from last time.
//!
//! Nothing keeps a list of what it changed. Instead, two states are compared: the one that was taken last and the present one.
//! So nothing can be forgotten, and what cancels itself out never shows up.

use std::collections::{BTreeMap, BTreeSet};

use super::Wm;
use super::display::Display;
use super::geometry::Rect;
use super::stack::{Drawn, StackId, StackInfo};
use super::window::{Ask, Info, WindowId};

/// With more windows than this on the screen, a new order draws all of them again. Comparing every pair would take longer.
const MANY: usize = 64;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Changes {
    pub opened: Vec<WindowId>,
    pub closed: Vec<WindowId>,
    /// These can be seen now. A window that has just opened is among them.
    pub shown: Vec<WindowId>,
    /// These can't be seen any more. A window that was closed is among them.
    pub hidden: Vec<WindowId>,
    /// Visible before and after, but in another place or size.
    pub moved: Vec<WindowId>,
    /// [`Info`] says something else about them, whatever it is.
    pub changed: Vec<WindowId>,
    /// Which window was active, and which one is now.
    pub active: Option<(Option<WindowId>, Option<WindowId>)>,
    /// Which workspace was shown, and which one is now.
    pub workspace: Option<(u32, u32)>,
    /// What to tell the apps.
    pub asks: Vec<(WindowId, Ask)>,
    /// Lay out the frames of these again. All of them can be seen.
    pub frames: Vec<StackId>,
    /// The parts of the screen that look different, clipped to the displays. What an app draws in its own window isn't part of it.
    pub damage: Vec<Rect>,
    /// Something is different about the remembered places. [`Wm::save_places`] has them all.
    pub places: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Changes::default()
    }
}

/// The state that was taken last.
#[derive(Debug, Clone, Default)]
pub(super) struct Seen {
    windows: BTreeMap<WindowId, Info>,
    frames: BTreeMap<StackId, StackInfo>,
    drawn: Vec<Drawn>,
    displays: Vec<Display>,
    active: Option<WindowId>,
    workspace: u32,
}

impl Wm {
    /// What is different since the last call. Without a change it does nothing.
    pub fn take_changes(&mut self) -> Changes {
        if !std::mem::take(&mut self.touched) {
            return Changes::default();
        }
        let drawn = self.drawn();
        let now = Seen {
            windows: self.windows().map(|info| (info.id, info)).collect(),
            frames: drawn
                .iter()
                .filter_map(|drawn| self.stack_info(drawn.stack))
                .map(|info| (info.id, info))
                .collect(),
            displays: match self.layout.dark {
                true => Vec::new(),
                false => self.layout.all().to_vec(),
            },
            drawn,
            active: self.active,
            workspace: self.workspace,
        };
        let before = std::mem::replace(&mut self.seen, now);
        let now = &self.seen;

        let mut changes = Changes {
            active: (before.active != now.active).then_some((before.active, now.active)),
            workspace: (before.workspace != now.workspace)
                .then_some((before.workspace, now.workspace)),
            frames: now
                .frames
                .iter()
                .filter(|(id, info)| before.frames.get(id) != Some(info))
                .map(|(id, _)| *id)
                .collect(),
            places: std::mem::take(&mut self.places.changed),
            ..Changes::default()
        };
        for (id, info) in &now.windows {
            let old = before.windows.get(id);
            let was_visible = old.is_some_and(|old| old.visible);
            if old.is_none() {
                changes.opened.push(*id);
            }
            match (was_visible, info.visible) {
                (false, true) => changes.shown.push(*id),
                (true, false) => changes.hidden.push(*id),
                (true, true) if old.is_some_and(|old| old.content != info.content) => {
                    changes.moved.push(*id);
                }
                _ => {}
            }
            if old != Some(info) {
                changes.changed.push(*id);
            }
        }
        for (id, old) in &before.windows {
            if !now.windows.contains_key(id) {
                changes.closed.push(*id);
                if old.visible {
                    changes.hidden.push(*id);
                }
            }
        }
        changes.damage = damage(&before, now, &changes.frames);

        let asks: Vec<(WindowId, Ask)> = self
            .windows
            .values()
            .filter_map(|window| Some((window.id, self.ask(window.id)?)))
            .filter(|(id, ask)| self.windows[id].told != *ask)
            .collect();
        for (id, ask) in &asks {
            if let Some(window) = self.windows.get_mut(id) {
                window.unanswered |= window.told.size != ask.size;
                window.told = *ask;
            }
        }
        changes.asks = asks;
        changes
    }
}

fn damage(before: &Seen, now: &Seen, frames: &[StackId]) -> Vec<Rect> {
    let mut damage = Vec::new();
    for display in &now.displays {
        if !before.displays.contains(display) {
            damage.push(display.area());
        }
    }

    let old: BTreeMap<StackId, (usize, &Drawn)> = by_stack(&before.drawn);
    let new: BTreeMap<StackId, (usize, &Drawn)> = by_stack(&now.drawn);
    for (id, (_, old)) in &old {
        if !new.contains_key(id) {
            damage.extend(old.pieces());
        }
    }
    for (id, (_, new)) in &new {
        let Some((_, old)) = old.get(id) else {
            damage.extend(new.pieces());
            continue;
        };
        let same_shape = (old.content, old.outer, old.fullscreen, &old.tabs)
            == (new.content, new.outer, new.fullscreen, &new.tabs);
        if !same_shape || old.window != new.window {
            damage.extend(old.pieces());
            damage.extend(new.pieces());
        } else if old.active != new.active || frames.contains(id) {
            damage.extend(new.frame());
        }
    }
    damage_by_order(&before.drawn, &now.drawn, &new, &mut damage);

    let areas: Vec<Rect> = now.displays.iter().map(Display::area).collect();
    let mut clipped: Vec<Rect> = damage
        .iter()
        .flat_map(|rect| areas.iter().filter_map(|area| area.common(*rect)))
        .collect();
    // The large ones first, so that each one only has to be compared with those that could cover it.
    clipped.sort_by_key(|rect| {
        let size = i64::from(rect.width) * i64::from(rect.height);
        (std::cmp::Reverse(size), rect.x, rect.y, rect.width)
    });
    let mut kept: Vec<Rect> = Vec::with_capacity(clipped.len());
    for rect in clipped {
        if !kept.iter().any(|other| other.covers(rect)) {
            kept.push(rect);
        }
    }
    kept
}

fn by_stack(drawn: &[Drawn]) -> BTreeMap<StackId, (usize, &Drawn)> {
    drawn
        .iter()
        .enumerate()
        .map(|(at, drawn)| (drawn.stack, (at, drawn)))
        .collect()
}

/// Where one stack has gone in front of another one, what they have in common looks different.
fn damage_by_order(
    before: &[Drawn],
    now: &[Drawn],
    new: &BTreeMap<StackId, (usize, &Drawn)>,
    damage: &mut Vec<Rect>,
) {
    let stayed: Vec<(usize, &Drawn)> = before
        .iter()
        .filter_map(|old| new.get(&old.stack).copied())
        .collect();
    if stayed.is_sorted_by_key(|(at, _)| *at) {
        return;
    }
    if stayed.len() > MANY {
        damage.extend(now.iter().flat_map(Drawn::pieces));
        return;
    }
    let mut seen = BTreeSet::new();
    for (index, (at, below)) in stayed.iter().enumerate() {
        for (other_at, above) in &stayed[index + 1..] {
            if other_at > at || !seen.insert((*at, *other_at)) {
                continue;
            }
            for piece in below.pieces() {
                damage.extend(above.pieces().filter_map(|other| other.common(piece)));
            }
        }
    }
}
