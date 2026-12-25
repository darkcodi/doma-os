//! Moving and resizing with the pointer.

use super::Wm;
use super::display::Spot;
use super::geometry::{Edges, Insets, Point, Rect, Size};
use super::stack::{Drop, StackId, Zoom};
use super::window::{Part, WindowId};

/// Nobody can make a window smaller than this by hand, or there would be nothing left to grab.
const SMALLEST: Size = Size::new(32, 16);

/// A tab has left its row when the pointer is this far outside of it.
const PULL: i32 = 16;

/// What a drag at a tab takes along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Take {
    /// All windows of the stack.
    Stack,
    /// Only this one. Inside the row of tabs it changes places with the others. Outside, it leaves the stack.
    Tab,
    /// No window at all. The row of tabs slides along the top of its window.
    Row,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Move,
    /// One tab among others, still in its row.
    Tab,
    Slide,
    Resize(Edges),
}

/// What a drag changes, and how it was before.
#[derive(Debug, Clone)]
struct Before {
    stack: StackId,
    index: usize,
    workspace: u32,
    spot: Spot,
    zoom: Option<Zoom>,
    centered: bool,
    hold_right: bool,
    hold_bottom: bool,
    slide: i32,
}

#[derive(Debug, Clone)]
pub(super) struct Drag {
    pub window: WindowId,
    kind: Kind,
    /// Where the pointer was at the start, and the content.
    from: Point,
    content: Rect,
    /// How far the tabs really were from the left edge then. There may not be as much room as they were moved once.
    slid: i32,
    /// The window it would be stacked with, if it were let go now.
    drop: Option<Drop>,
    before: Before,
}

impl Drag {
    pub fn resizes(&self) -> bool {
        matches!(self.kind, Kind::Resize(_))
    }
}

impl Wm {
    /// Starts to move a window. False if it can't be moved: it is gone, not visible, or fills the display.
    ///
    /// Let go on the tab of another window, it is stacked there. [`Wm::drop_target`] says so beforehand.
    pub fn begin_move(&mut self, id: WindowId, pointer: Point, take: Take) -> bool {
        let among_others = self
            .stack_of(id)
            .is_some_and(|stack| stack.windows.len() > 1);
        let kind = match take {
            Take::Tab if among_others => Kind::Tab,
            Take::Row => Kind::Slide,
            _ => Kind::Move,
        };
        self.begin(id, pointer, kind)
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
        let Some(stack) = self
            .stack_of(id)
            .filter(|stack| self.is_shown(self.front_of(stack)) && !self.fills(stack))
        else {
            return false;
        };
        // What the app has drawn is what the person sees and drags. A move keeps the size it was asked for, or a terminal would
        // shrink by the rest of a line each time.
        let drawn = self.content(stack, self.front_of(stack));
        let content = match kind {
            Kind::Resize(_) | Kind::Slide => drawn,
            _ => Rect::at(drawn.origin(), self.target(stack).size()),
        };
        self.drag = Some(Drag {
            window: id,
            kind,
            from: pointer.limited(),
            content,
            slid: stack.frame.slides(drawn.width).0,
            drop: None,
            before: Before {
                stack: stack.id,
                index: stack
                    .windows
                    .iter()
                    .position(|other| *other == id)
                    .unwrap_or(0),
                workspace: self.root_stack(id).map_or(self.workspace, |s| s.workspace),
                spot: stack.spot.clone(),
                zoom: stack.zoom.clone(),
                centered: stack.centered,
                hold_right: stack.hold_right,
                hold_bottom: stack.hold_bottom,
                slide: stack.slide,
            },
        });
        self.settle();
        true
    }

    /// The pointer moved during a drag.
    pub fn drag_to(&mut self, pointer: Point) {
        let pointer = pointer.limited();
        let Some(drag) = self.drag.clone() else {
            return;
        };
        let way = pointer.minus(drag.from);
        match drag.kind {
            Kind::Move => self.move_by(&drag, way, pointer),
            Kind::Resize(edges) => self.resize_by(&drag, way, edges),
            Kind::Tab => self.drag_tab(&drag, pointer),
            Kind::Slide => self.slide_by(&drag, way.x),
        }
        self.settle();
    }

    /// Whether a window is being moved or resized.
    pub fn dragging(&self) -> Option<WindowId> {
        self.drag.as_ref().map(|drag| drag.window)
    }

    /// Where the dragged windows would go if they were let go now. The frame of that stack can show it.
    pub fn drop_target(&self) -> Option<Drop> {
        self.drag.as_ref()?.drop
    }

    /// The button is released.
    pub fn end_drag(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if let Some(drop) = drag.drop
            && let Some(stack) = self.stack_of(drag.window)
            && self.can_join(drag.window, drop.onto)
        {
            let windows = stack.windows.clone();
            self.join(&windows, drop.onto, drop.index);
            self.bring(drag.window);
        }
        if let Some(stack) = self.stack_of(drag.window)
            && drag.resizes()
        {
            let (stack, front) = (stack.id, self.front_of(stack));
            let asked = self.ask(front).and_then(|ask| ask.size);
            if self
                .here(front)
                .is_some_and(|window| !window.unanswered && window.told.size == asked)
            {
                // The app has drawn the last size already, and won't draw again.
                self.let_go(stack);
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
        let Some(stack) = self.stack_of(window).map(|stack| stack.id) else {
            return;
        };
        if stack != before.stack && self.can_join(window, before.stack) {
            self.join(&[window], before.stack, before.index);
            self.bring(window);
        } else {
            if let Some(stack) = self.stacks.get_mut(&stack) {
                stack.spot = before.spot;
                stack.zoom = before.zoom;
                stack.centered = before.centered;
                stack.hold_right = before.hold_right;
                stack.hold_bottom = before.hold_bottom;
                stack.slide = before.slide;
            }
            self.move_tab(window, before.index);
        }
        let workspace = before.workspace.min(self.workspaces - 1);
        if let Some(root) = self.root_stack_mut(window) {
            root.workspace = workspace;
        }
        self.settle();
    }

    /// Whether this window can go into that stack now. An app can turn a window into a dialog while it is being dragged.
    fn can_join(&self, window: WindowId, onto: StackId) -> bool {
        let ordinary = |id: WindowId| {
            self.windows
                .get(&id)
                .is_some_and(|window| window.parent.is_none())
        };
        ordinary(window)
            && self
                .stacks
                .get(&onto)
                .is_some_and(|stack| ordinary(stack.front) && !stack.windows.contains(&window))
    }

    /// Ends a resize of this window or of one stacked with it, because something else sets its size now.
    pub(super) fn end_resize(&mut self, id: WindowId) {
        let same_stack = |drag: &Drag| {
            self.here(id).map(|window| window.stack)
                == self.here(drag.window).map(|window| window.stack)
        };
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.resizes() && same_stack(drag))
        {
            self.drag = None;
        }
    }

    /// Forgets a drag whose window has gone out of sight.
    pub(super) fn settle_drag(&mut self) {
        let Some(drag) = &self.drag else {
            return;
        };
        let goes_on = self
            .stack_of(drag.window)
            .is_some_and(|stack| self.is_shown(self.front_of(stack)) && !self.fills(stack));
        if !goes_on {
            self.drag = None;
        } else if let Some(drop) = drag.drop
            && !self.stacks.contains_key(&drop.onto)
            && let Some(drag) = &mut self.drag
        {
            drag.drop = None;
        }
    }

    fn move_by(&mut self, drag: &Drag, way: Point, pointer: Point) {
        if let Some(stack) = self.stack_of(drag.window)
            && (way != Point::default() || !self.untouched(drag))
        {
            self.put(stack.id, drag.content.moved(way));
        }
        let drop = self.drop_at(drag.window, pointer);
        if let Some(drag) = &mut self.drag {
            drag.drop = drop;
        }
    }

    /// The pointer hasn't moved yet, so a window that is zoomed stays so.
    fn untouched(&self, drag: &Drag) -> bool {
        self.stack_of(drag.window)
            .is_some_and(|stack| stack.spot == drag.before.spot && stack.zoom == drag.before.zoom)
    }

    /// The row of tabs under the pointer, unless it belongs to what is being dragged. What lies on top counts.
    fn drop_at(&self, dragged: WindowId, pointer: Point) -> Option<Drop> {
        let own = self.here(dragged)?;
        if own.parent.is_some() {
            return None;
        }
        let root = self.root_stack(dragged)?.id;
        let hit = self
            .hits(pointer)
            .find(|hit| self.root_stack(hit.window).is_some_and(|r| r.id != root))?;
        if hit.part != Part::Tab || self.here(hit.window)?.parent.is_some() {
            return None;
        }
        let onto = self.stack_of(hit.window)?;
        let tab = onto.frame.tab(hit.window)?.moved(hit.content);
        let index = onto.windows.iter().position(|id| *id == hit.window)?;
        let behind_middle = pointer.x >= tab.x + tab.width / 2;
        Some(Drop {
            onto: onto.id,
            index: index + usize::from(behind_middle),
        })
    }

    fn resize_by(&mut self, drag: &Drag, way: Point, edges: Edges) {
        let Some(stack) = self.stack_of(drag.window) else {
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
        let limits = self.limits(stack);
        let hints = self
            .windows
            .get(&self.front_of(stack))
            .map(|window| window.hints)
            .unwrap_or_default();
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
        let id = stack.id;
        if let Some(stack) = self.stacks.get_mut(&id) {
            stack.zoom = None;
        }
        self.put(id, Rect::at(corner, size));
        if let Some(stack) = self.stacks.get_mut(&id) {
            // The app takes a moment to follow. Meanwhile the opposite edge must not move.
            stack.hold_right = edges.left;
            stack.hold_bottom = edges.top;
        }
    }

    /// The size of the window doesn't change meanwhile, so the row of tabs is as wide as at the start.
    fn slide_by(&mut self, drag: &Drag, way: i32) {
        let Some(stack) = self.stack_of(drag.window) else {
            return;
        };
        let (_, most) = stack.frame.slides(drag.content.width);
        let (id, slide) = (stack.id, (drag.slid + way).clamp(0, most));
        if let Some(stack) = self.stacks.get_mut(&id) {
            stack.slide = slide;
        }
    }

    fn drag_tab(&mut self, drag: &Drag, pointer: Point) {
        let id = drag.window;
        let Some(stack) = self.stack_of(id) else {
            return;
        };
        let content = self.content(stack, self.front_of(stack));
        let tabs: Vec<(WindowId, Rect)> = stack
            .frame
            .tabs
            .iter()
            .filter(|(_, tab)| !tab.is_empty())
            .map(|(id, tab)| (*id, tab.moved(content.origin())))
            .collect();
        let in_row = tabs.iter().any(|(_, tab)| {
            tab.grown(Insets::new(PULL, PULL, PULL, PULL))
                .contains(pointer)
        });
        if in_row {
            let index = tabs
                .iter()
                .filter(|(other, tab)| *other != id && tab.x + tab.width / 2 <= pointer.x)
                .count();
            self.move_tab(id, index);
            return;
        }

        // Out of the row: from here on it is a window of its own, and the pointer holds it where it held the tab.
        let own = tabs
            .iter()
            .find(|(other, _)| *other == id)
            .map(|(_, tab)| *tab);
        let from = stack.id;
        let size = self.target(stack).size();
        let zoomed = stack.zoom.is_some();
        let hold = match own {
            Some(tab) => Point::new(
                (drag.from.x - tab.x).clamp(0, tab.width - 1),
                (drag.from.y - tab.y).clamp(0, tab.height - 1),
            )
            .plus(self.usual_tab.origin()),
            None => drag.from.minus(drag.content.origin()),
        };
        let new = self.split(id, from);
        if zoomed && let Some(stack) = self.stacks.get_mut(&new) {
            stack.zoom = None;
        }
        let content = Rect::at(pointer.minus(hold), size);
        self.put(new, content);
        self.waking = None;
        self.bring(id);
        if let Some(drag) = &mut self.drag {
            drag.kind = Kind::Move;
            drag.from = pointer;
            drag.content = content;
        }
    }
}
