//! Moving and resizing with the pointer.

use super::Wm;
use super::display::Spot;
use super::geometry::{Edges, Point, Rect, Size};
use super::half::{Goal, Half};
use super::window::WindowId;

/// Nobody can make a window smaller than this by hand, or there would be nothing left to grab.
const SMALLEST: Size = Size::new(32, 16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Move,
    Resize(Edges),
}

#[derive(Debug, Clone)]
pub(super) struct Drag {
    pub window: WindowId,
    kind: Kind,
    /// Where the pointer was at the start, and the content.
    from: Point,
    /// Where the pointer came from on its way to a shared edge.
    pub(super) last_x: i32,
    content: Rect,
    /// How it was before.
    pub(super) before: Before,
    /// What it gets if it is let go here, at an edge of the screen.
    pub(super) goal: Option<Goal>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Before {
    spot: Spot,
    centered: bool,
    maximized: bool,
    half: Option<Half>,
    hold_right: bool,
    hold_bottom: bool,
}

impl Drag {
    pub fn resizes(&self) -> bool {
        matches!(self.kind, Kind::Resize(_))
    }

    /// The app has given its window this size by itself.
    pub fn has_size(&mut self, size: Size) {
        self.content = Rect::at(self.content.origin(), size);
    }
}

impl Wm {
    /// Starts to move a window. One that is maximized or on a half gets its own size back, below the pointer. False if it can't
    /// be moved: it is gone, not visible or fills the display.
    pub fn begin_move(&mut self, id: WindowId, pointer: Point) -> bool {
        self.begin(id, pointer, Kind::Move)
    }

    /// Starts to resize a window by these edges. False if that isn't possible. Without an edge, it is the bottom right corner.
    pub fn begin_resize(&mut self, id: WindowId, pointer: Point, edges: Edges) -> bool {
        let edges = match edges.sensible() {
            edges if edges.any() => edges,
            _ => Edges {
                right: true,
                bottom: true,
                ..Edges::default()
            },
        };
        self.begin(id, pointer, Kind::Resize(edges))
    }

    fn begin(&mut self, id: WindowId, pointer: Point, kind: Kind) -> bool {
        self.end_drag();
        let Some(window) = self.here(id).filter(|_| self.is_shown(id)) else {
            return false;
        };
        let before = Before {
            spot: window.spot.clone(),
            centered: window.centered,
            maximized: window.maximized,
            half: window.half,
            hold_right: window.hold_right,
            hold_bottom: window.hold_bottom,
        };
        if kind == Kind::Move && window.is_placed() && window.fullscreen.is_none() {
            self.pull_off(id, pointer.limited());
        }
        let Some(window) = self.here(id).filter(|window| !window.fills()) else {
            return false;
        };
        // What the app has drawn is what the person sees and drags. A move keeps the size it was asked for, or a terminal would
        // shrink by the rest of a line each time.
        let drawn = self.content(window);
        let content = match kind {
            Kind::Resize(_) if self.limits(window).fixed() => return false,
            Kind::Resize(_) => drawn,
            Kind::Move => Rect::at(drawn.origin(), self.target(window).size()),
        };
        self.drag = Some(Drag {
            window: id,
            kind,
            from: pointer.limited(),
            last_x: pointer.limited().x,
            content,
            before,
            goal: None,
        });
        self.settle();
        true
    }

    /// Gives a window that is maximized or on a half its own size back. The pointer stays as far along the title as it was, and
    /// as high on it, so that it doesn't lose the window, however narrow that is.
    fn pull_off(&mut self, id: WindowId, pointer: Point) {
        let Some(window) = self.here(id) else { return };
        let filled = self.target(window);
        if let Some(window) = self.windows.get_mut(&id) {
            window.maximized = false;
            window.half = None;
            window.hold_right = false;
            window.hold_bottom = false;
        }
        let Some(window) = self.here(id) else { return };
        let size = self.target(window).size();
        let part = |way: i32, of: i32, now: i32| {
            let way = i64::from(way) * i64::from(now) / i64::from(of.max(1));
            i32::try_from(way).unwrap_or(0).clamp(0, now)
        };
        let way = pointer.minus(filled.origin());
        let across = part(way.x, filled.width, size.width);
        // The title is above the content. With `Super`, a window can also be taken in the middle.
        let down = match way.y {
            ..0 => way.y,
            _ => part(way.y, filled.height, size.height),
        };
        let corner = Point::new(pointer.x - across, pointer.y - down);
        self.put(id, Rect::at(corner, size));
    }

    /// The pointer moved during a drag.
    pub fn drag_to(&mut self, pointer: Point) {
        let pointer = pointer.limited();
        let Some(drag) = self.drag.clone() else {
            return;
        };
        let way = pointer.minus(drag.from);
        match drag.kind {
            Kind::Move if way != Point::default() || !self.untouched(&drag) => {
                self.put(drag.window, drag.content.moved(way));
            }
            Kind::Move => {}
            Kind::Resize(edges) => self.resize_by(&drag, way, edges),
        }
        let goal = match drag.kind {
            Kind::Move => self.goal_at(&drag, pointer),
            Kind::Resize(_) => None,
        };
        if let Some(drag) = &mut self.drag {
            drag.last_x = pointer.x;
            drag.goal = goal;
        }
        self.settle();
    }

    /// Whether somebody moves this window and there is more than one display. Then it stays with the pointer, which is always on
    /// one. If its title had to be within reach on the way, it would jump over the taskbar or a corner between two displays.
    /// It is brought within reach when it is let go.
    pub(super) fn is_carried(&self, id: WindowId) -> bool {
        let several = self.layout.all().len() > 1;
        let held = self.drag.as_ref().filter(|drag| drag.window == id);
        several && held.is_some_and(|drag| drag.kind == Kind::Move)
    }

    /// Whether a window is being moved or resized.
    pub fn dragging(&self) -> Option<WindowId> {
        self.drag.as_ref().map(|drag| drag.window)
    }

    /// The button is released. At an edge of the screen, the window gets what the outline shows.
    pub fn end_drag(&mut self) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        let goal = drag.goal.take();
        if let Some(goal) = goal.filter(|_| self.can_halve(drag.window)) {
            return self.land(drag, goal);
        }
        if drag.resizes() {
            let asked = self.ask(drag.window).and_then(|ask| ask.size);
            if self
                .here(drag.window)
                .is_some_and(|window| !window.unanswered && window.told.size == asked)
            {
                // The app has drawn the last size already, and won't draw again.
                self.let_go(drag.window);
            }
        }
        self.remember(drag.window);
        self.settle();
    }

    /// Everything goes back to where it was, as after `Esc`.
    pub fn cancel_drag(&mut self) {
        let Some(Drag { window, before, .. }) = self.drag.take() else {
            return;
        };
        self.put_back(window, before);
        self.settle();
    }

    pub(super) fn put_back(&mut self, id: WindowId, before: Before) {
        // Its app may have made a dialog of it meanwhile, or given it a fixed size.
        let can = self.can_maximize(id);
        if let Some(window) = self.windows.get_mut(&id) {
            window.spot = before.spot;
            window.centered = before.centered;
            window.maximized = before.maximized && can;
            window.half = before.half.filter(|_| can);
            window.hold_right = before.hold_right;
            window.hold_bottom = before.hold_bottom;
        }
    }

    /// The displays are others now, so what was at an edge may be elsewhere. The next movement finds out.
    pub(super) fn forget_goal(&mut self) {
        if let Some(drag) = &mut self.drag {
            drag.goal = None;
        }
    }

    /// Ends a resize of this window, because something else sets its size now.
    pub(super) fn end_resize(&mut self, id: WindowId) {
        self.drag
            .take_if(|drag| drag.resizes() && drag.window == id);
    }

    /// Forgets a drag whose window has gone out of sight.
    pub(super) fn settle_drag(&mut self) {
        let goes_on = self.drag.as_ref().is_some_and(|drag| {
            self.here(drag.window).is_some_and(|window| {
                let is_loose = window.half.is_none() || drag.resizes();
                self.is_shown(drag.window) && !window.fills() && is_loose
            })
        });
        if !goes_on {
            self.drag = None;
        }
    }

    /// The pointer hasn't moved yet, so all stays as it is.
    fn untouched(&self, drag: &Drag) -> bool {
        self.here(drag.window).is_some_and(|window| {
            window.spot == drag.before.spot && window.half == drag.before.half
        })
    }

    fn resize_by(&mut self, drag: &Drag, way: Point, edges: Edges) {
        let Some(window) = self.here(drag.window) else {
            return;
        };
        if way == Point::default() && self.untouched(drag) {
            return;
        }
        let start = drag.content;
        let side = |length: i32, way: i32, first: bool, last: bool| match (first, last) {
            (true, _) => length - way,
            (_, true) => length + way,
            _ => length,
        };
        let wanted = Size::new(
            side(start.width, way.x, edges.left, edges.right),
            side(start.height, way.y, edges.top, edges.bottom),
        );
        let limits = self.limits(window);
        let hints = window.hints;
        // A window that is smaller already can stay so.
        let smallest = SMALLEST.min(start.size());
        let wanted = limits.clamp(wanted.max(smallest));
        let stepped = limits.clamp(hints.stepped(wanted));
        let size = Size::new(
            if edges.left || edges.right {
                stepped.width
            } else {
                start.width
            },
            if edges.top || edges.bottom {
                stepped.height
            } else {
                start.height
            },
        );
        let corner = Point::new(
            if edges.left {
                start.right() - size.width
            } else {
                start.x
            },
            if edges.top {
                start.bottom() - size.height
            } else {
                start.y
            },
        );
        self.put(drag.window, Rect::at(corner, size));
        if let Some(window) = self.windows.get_mut(&drag.window) {
            // From here on, it is a window like any other.
            window.half = None;
            // The app takes a moment to follow. Meanwhile the opposite edge must not move.
            window.hold_right = edges.left;
            window.hold_bottom = edges.top;
        }
    }
}
