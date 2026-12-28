//! What is different from last time.
//!
//! Nothing keeps a list of what it changed. Instead, two states are compared: the one that was taken last and the present one.
//! So nothing can be forgotten, and what cancels itself out never shows up.

use std::collections::{BTreeMap, BTreeSet};

use super::Wm;
use super::display::Display;
use super::frame::{Drawn, pieces};
use super::geometry::{Insets, Rect};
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
    /// What to tell the apps.
    pub asks: Vec<(WindowId, Ask)>,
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
    drawn: Vec<Drawn>,
    displays: Vec<Display>,
    active: Option<WindowId>,
    outline: Option<Rect>,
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
            displays: match self.layout.dark {
                true => Vec::new(),
                false => self.layout.all().to_vec(),
            },
            drawn,
            active: self.active,
            outline: self.outline(),
        };
        let before = std::mem::replace(&mut self.seen, now);
        let now = &self.seen;

        let mut changes = Changes {
            active: (before.active != now.active).then_some((before.active, now.active)),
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
        changes.damage = damage(&before, now, self.frames.normal.border);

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

/// Everything the frame shows, apart from its size.
fn face(info: &Info) -> impl PartialEq {
    (
        (
            info.title.clone(),
            info.app.clone(),
            info.attention,
            info.silent,
        ),
        (info.active, info.maximized),
        (info.can_minimize, info.can_maximize, info.can_resize),
    )
}

/// `line` is how wide the outline is on each side.
fn damage(before: &Seen, now: &Seen, line: Insets) -> Vec<Rect> {
    let mut damage = Vec::new();
    if before.outline != now.outline {
        let both = [before.outline, now.outline].into_iter().flatten();
        let wide = line.left.max(line.bottom);
        let line = Insets::new(wide, wide, wide, wide);
        damage.extend(both.flat_map(|outline| pieces(outline, outline.shrunk(line))));
    }
    for display in &now.displays {
        if !before.displays.contains(display) {
            damage.push(display.area());
        }
    }

    let old = by_window(&before.drawn);
    let new = by_window(&now.drawn);
    for (id, (_, old)) in &old {
        if !new.contains_key(id) {
            damage.push(old.whole());
        }
    }
    for (id, (_, new)) in &new {
        let Some((_, old)) = old.get(id) else {
            damage.push(new.whole());
            continue;
        };
        let same_shape = (old.content, old.outer, old.title, old.fullscreen)
            == (new.content, new.outer, new.title, new.fullscreen);
        if !same_shape {
            damage.push(old.whole());
            damage.push(new.whole());
        } else if before.windows.get(id).map(face) != now.windows.get(id).map(face) {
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

fn by_window(drawn: &[Drawn]) -> BTreeMap<WindowId, (usize, &Drawn)> {
    drawn
        .iter()
        .enumerate()
        .map(|(at, drawn)| (drawn.window, (at, drawn)))
        .collect()
}

/// Where one window has gone in front of another one, what they have in common looks different.
fn damage_by_order(
    before: &[Drawn],
    now: &[Drawn],
    new: &BTreeMap<WindowId, (usize, &Drawn)>,
    damage: &mut Vec<Rect>,
) {
    let stayed: Vec<(usize, &Drawn)> = before
        .iter()
        .filter_map(|old| new.get(&old.window).copied())
        .collect();
    if stayed.is_sorted_by_key(|(at, _)| *at) {
        return;
    }
    if stayed.len() > MANY {
        damage.extend(now.iter().map(Drawn::whole));
        return;
    }
    let mut seen = BTreeSet::new();
    for (index, (at, below)) in stayed.iter().enumerate() {
        for (other_at, above) in &stayed[index + 1..] {
            if other_at > at || !seen.insert((*at, *other_at)) {
                continue;
            }
            damage.extend(above.whole().common(below.whole()));
        }
    }
}
