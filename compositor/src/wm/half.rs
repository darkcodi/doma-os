//! Windows on half of a display, and the edges of the screen where a window that is dragged gets one.

use serde::{Deserialize, Serialize};

use super::display::{Layout, Side};
use super::drag::Drag;
use super::geometry::{Point, Rect};
use super::window::{Window, WindowId};
use super::{Wm, replace};

/// The part of a display that a window has for itself, beside the taskbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Half {
    Left,
    Right,
}

impl Half {
    pub fn other(self) -> Half {
        match self {
            Half::Left => Half::Right,
            Half::Right => Half::Left,
        }
    }

    pub fn side(self) -> Side {
        match self {
            Half::Left => Side::Left,
            Half::Right => Side::Right,
        }
    }

    /// Both halves together are the whole room, also if that has an odd number of pixels.
    pub(super) fn of(self, room: Rect) -> Rect {
        let left = room.width / 2;
        match self {
            Half::Left => Rect::new(room.x, room.y, left, room.height),
            Half::Right => Rect::new(room.x + left, room.y, room.width - left, room.height),
        }
    }
}

/// What a window gets if it is let go where the pointer is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Goal {
    display: String,
    /// `None` is all of it.
    half: Option<Half>,
}

impl Layout {
    /// The goal at this spot. Only an outer edge has one: where another display begins, the pointer goes across. In a corner, the
    /// side counts.
    fn goal(&self, at: Point) -> Option<Goal> {
        let shows = |at: Point| {
            self.all()
                .iter()
                .find(|display| display.area().contains(at))
        };
        // Rounded sizes can leave a gap of a pixel.
        let ends = |x: i32, y: i32| {
            (1..=2).all(|by| shows(Point::new(at.x + x * by, at.y + y * by)).is_none())
        };
        let display = shows(at)?;
        let area = display.area();
        let half = if at.x == area.x && ends(-1, 0) {
            Some(Half::Left)
        } else if at.x == area.right() - 1 && ends(1, 0) {
            Some(Half::Right)
        } else if at.y == area.y && ends(0, -1) {
            None
        } else {
            return None;
        };
        Some(Goal {
            display: display.name.clone(),
            half,
        })
    }
}

impl Wm {
    /// `Super` with an arrow. The window gets this half of its display. If it has that already, it goes on to the display on that
    /// side, onto the half that is nearer. If it has the other half, it goes back to its place. In full screen, nothing happens.
    pub fn to_half(&mut self, id: WindowId, half: Half) {
        let Some(window) = self.here(id).filter(|window| window.fullscreen.is_none()) else {
            return;
        };
        match window.half {
            None => self.set_half(id, Some(half)),
            Some(now) if now != half => self.set_half(id, None),
            Some(_) => {
                let next = self.display_beside(id, half.side());
                if let Some(next) = next.map(|display| display.name.clone())
                    && self.send_to_display(id, &next).is_ok()
                {
                    self.set_half(id, Some(half.other()));
                }
            }
        }
    }

    /// Puts a window onto half of its display, or takes it back to its place. A dialog and a window of a fixed size stay as they
    /// are.
    pub fn set_half(&mut self, id: WindowId, half: Option<Half>) {
        if half.is_some() && !self.can_halve(id) {
            return;
        }
        let Some(window) = self.windows.get_mut(&id).filter(|window| window.here) else {
            return;
        };
        let mut other = replace(&mut window.half, half);
        if half.is_some() {
            other |= replace(&mut window.maximized, false);
        }
        if other {
            window.hold_right = false;
            window.hold_bottom = false;
            self.end_resize(id);
            self.remember(id);
        }
        self.settle();
    }

    /// Where the window that somebody drags goes if it is let go now, with its frame. Until then, only a line shows it.
    pub fn outline(&self) -> Option<Rect> {
        let drag = self.drag.as_ref()?;
        let goal = drag.goal.as_ref()?;
        let window = self.here(drag.window)?;
        let room = self.layout.named(&goal.display)?.usable();
        Some(match goal.half {
            Some(half) => self.outer_half(window, half, room),
            None => room,
        })
    }

    /// The place of a window with its frame on half of this room. One that needs more gets it, from the outer edge on.
    pub(super) fn outer_half(&self, window: &Window, half: Half, room: Rect) -> Rect {
        let border = self.frames.normal.border;
        let place = half.of(room);
        let size = self.limits(window).clamp(place.shrunk(border).size());
        let outer = Rect::at(place.origin(), size).grown(border).size();
        let x = match half {
            Half::Left => place.x,
            Half::Right => (place.right() - outer.width).max(room.x),
        };
        Rect::at(Point::new(x, place.y), outer)
    }

    /// Whether it can have a half, or be let go at an edge. A question can't, also if it belongs to no window.
    pub(super) fn can_halve(&self, id: WindowId) -> bool {
        self.can_maximize(id) && self.here(id).is_some_and(|window| !window.modal)
    }

    /// What there would be for this window if it was let go here.
    pub(super) fn goal_at(&self, id: WindowId, pointer: Point) -> Option<Goal> {
        self.layout.goal(pointer).filter(|_| self.can_halve(id))
    }

    /// The window was let go at an edge. The place it goes back to later is the one from before the drag, on this display: the one
    /// at the edge is half out of sight.
    pub(super) fn land(&mut self, drag: Drag, goal: Goal) {
        let id = drag.window;
        self.put_back(id, drag.before);
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        let from = self.layout.find(&window.spot).0.clone();
        // It may belong to a display that is gone. Like after any other drag, it doesn't go back there.
        let belongs = window.spot.display.clone();
        if let Some(to) = self.layout.named(&goal.display).cloned()
            && to.name != belongs
        {
            self.carry(id, &from, &to);
        }
        match goal.half {
            Some(half) => self.set_half(id, Some(half)),
            None => self.set_maximized(id, true),
        }
        self.remember(id);
    }

    /// Whether no other window of this app is on that half of the display. A second one would hide it.
    pub(super) fn is_free(&self, app: &str, half: Half, display: &str) -> bool {
        !self.windows.values().any(|window| {
            window.half == Some(half)
                && &*window.app == app
                && self.is_shown(window.id)
                && self.layout.find(&window.spot).0.name == display
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::display::Display;
    use super::*;

    #[test]
    fn two_halves_make_a_whole() {
        for width in [1280, 911] {
            let room = Rect::new(-7, 30, width, 700);
            let (left, right) = (Half::Left.of(room), Half::Right.of(room));
            assert_eq!(left.right(), right.x);
            assert_eq!(left.around(right), room);
        }
    }

    #[test]
    fn only_outer_edges_have_a_goal() {
        let at = |name: &str, x: i32, y: i32, width: u32, height: u32| Display {
            x,
            y,
            ..Display::new(name, width, height)
        };
        let mut layout = Layout::default();
        layout.set(vec![
            at("panel", 0, 0, 1280, 720),
            // A pixel is missing between them, as after rounding.
            at("dock", 1281, 300, 2560, 1440),
            at("above", 0, -600, 800, 600),
        ]);
        let goal = |x, y| {
            let goal = layout.goal(Point::new(x, y))?;
            Some((goal.display, goal.half))
        };
        let is = |display: &str, half| Some((display.to_owned(), half));
        assert_eq!(goal(0, 400), is("panel", Some(Half::Left)));
        assert_eq!(goal(1, 400), None);
        assert_eq!(goal(1279, 200), is("panel", Some(Half::Right)));
        assert_eq!(goal(1279, 400), None, "the other display begins there");
        assert_eq!(goal(1281, 400), None);
        assert_eq!(goal(1281, 900), is("dock", Some(Half::Left)), "below it");
        assert_eq!(goal(3840, 900), is("dock", Some(Half::Right)));
        assert_eq!(goal(500, 0), None, "a display is above");
        assert_eq!(goal(1000, 0), is("panel", None));
        assert_eq!(goal(500, -600), is("above", None));
        assert_eq!(goal(0, -600), is("above", Some(Half::Left)), "a corner");
        assert_eq!(goal(500, 719), None, "the lower edge has none");
        assert_eq!(goal(1280, 100), None, "nothing is there");
    }
}
