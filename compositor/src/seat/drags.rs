//! Moving and resizing windows. [`crate::wm`] works out where they go, this file knows who is holding them.

use smithay::utils::{Logical, Point, SERIAL_COUNTER, Serial};

use crate::{
    decor::edge_cursor,
    state::State,
    wm::{self, Edges, Take, WindowId},
};

/// What holds the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    Pointer,
    Finger(u32),
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Move(Take),
    Resize(Edges),
}

/// A window that is held, or will be once the pointer has moved far enough.
#[derive(Debug)]
pub(super) struct Drag {
    window: WindowId,
    kind: Kind,
    holder: Holder,
    button: u32,
    from: Point<f64, Logical>,
    begun: bool,
}

/// A click with a shaky hand is still a click.
const THRESHOLD: f64 = 4.0;

impl State {
    /// Moves the window as soon as the pointer goes somewhere.
    pub(super) fn start_move(
        &mut self,
        window: WindowId,
        take: Take,
        holder: Holder,
        button: u32,
        at: Point<f64, Logical>,
    ) {
        self.start_drag(window, Kind::Move(take), holder, button, at);
    }

    pub(super) fn start_resize(
        &mut self,
        window: WindowId,
        edges: Edges,
        holder: Holder,
        button: u32,
        at: Point<f64, Logical>,
    ) {
        self.start_drag(window, Kind::Resize(edges), holder, button, at);
    }

    fn start_drag(
        &mut self,
        window: WindowId,
        kind: Kind,
        holder: Holder,
        button: u32,
        from: Point<f64, Logical>,
    ) {
        self.cancel_drag();
        self.seat.drag = Some(Drag {
            window,
            kind,
            holder,
            button,
            from,
            begun: false,
        });
    }

    /// An app asks for its window to be moved or resized, because somebody drags something in it that looks like a title bar or
    /// a corner. Only the press it got last gives it the right to.
    pub(crate) fn drag_for_app(&mut self, window: WindowId, edges: Option<Edges>, serial: Serial) {
        let kind = match edges {
            Some(edges) => Kind::Resize(edges),
            None => Kind::Move(Take::Stack),
        };
        let time = self.now();
        let touch = self.seat.touch().clone();
        if touch.has_grab(serial)
            && let Some(start) = touch.grab_start_data()
            && self.belongs_to(start.focus.as_ref().map(|(surface, _)| surface), window)
        {
            touch.unset_grab(self);
            let finger = i32::from(start.slot).max(0) as u32;
            self.start_drag(window, kind, Holder::Finger(finger), 0, start.location);
            return;
        }
        let pointer = self.seat.pointer().clone();
        if pointer.has_grab(serial)
            && let Some(start) = pointer.grab_start_data()
            && self.belongs_to(start.focus.as_ref().map(|(surface, _)| surface), window)
        {
            pointer.unset_grab(self, serial, time);
            self.start_drag(window, kind, Holder::Pointer, start.button, start.location);
            let at = self.seat.pointer_location();
            self.pointer_moved_to_again(at);
        }
    }

    /// Lets a drag that has just started see where the pointer is by now.
    fn pointer_moved_to_again(&mut self, at: Point<f64, Logical>) {
        self.drag_moved(Holder::Pointer, at);
        let serial = SERIAL_COUNTER.next_serial();
        let time = self.now();
        let pointer = self.seat.pointer().clone();
        let event = smithay::input::pointer::MotionEvent {
            location: at,
            serial,
            time,
        };
        pointer.motion(self, None, &event);
        pointer.frame(self);
    }

    /// The pointer or a finger moved. Returns whether it holds a window, so that nothing else gets the event.
    pub(super) fn drag_moved(&mut self, holder: Holder, at: Point<f64, Logical>) -> bool {
        let Some(drag) = self.seat.drag.as_mut().filter(|drag| drag.holder == holder) else {
            return false;
        };
        if !drag.begun {
            let way = at - drag.from;
            if way.x.abs().max(way.y.abs()) < THRESHOLD {
                return true;
            }
            drag.begun = true;
            let (window, kind) = (drag.window, drag.kind);
            let from = wm::Point::floor(drag.from.x, drag.from.y);
            let possible = match kind {
                Kind::Move(take) => self.windows.wm.begin_move(window, from, take),
                Kind::Resize(edges) => {
                    self.force_cursor(Some(edge_cursor(edges)));
                    self.windows.wm.begin_resize(window, from, edges)
                }
            };
            if !possible {
                self.seat.drag = None;
                self.force_cursor(None);
                return false;
            }
        }
        self.windows.wm.drag_to(wm::Point::floor(at.x, at.y));
        self.windows_changed();
        true
    }

    /// The button or the finger is up. Returns whether that let a window go.
    pub(super) fn drag_released(&mut self, holder: Holder, button: u32) -> bool {
        let ours = self
            .seat
            .drag
            .as_ref()
            .is_some_and(|drag| drag.holder == holder && drag.button == button);
        if !ours {
            return false;
        }
        let begun = self.seat.drag.take().is_some_and(|drag| drag.begun);
        if begun {
            self.windows.wm.end_drag();
            self.force_cursor(None);
            self.windows_changed();
        }
        true
    }

    /// Puts a window back that is being moved or resized. Returns whether there was one.
    pub(super) fn cancel_drag(&mut self) -> bool {
        let Some(drag) = self.seat.drag.take() else {
            return false;
        };
        if drag.begun {
            self.windows.wm.cancel_drag();
            self.force_cursor(None);
            self.windows_changed();
        }
        drag.begun
    }

    /// The window that is held went away. Part of [`State::settle`].
    pub(crate) fn forget_lost_drag(&mut self) {
        let lost = self
            .seat
            .drag
            .as_ref()
            .is_some_and(|drag| drag.begun && self.windows.wm.dragging().is_none());
        if lost {
            self.seat.drag = None;
            self.force_cursor(None);
            self.layout_changed();
        }
    }

    pub(super) fn holder_location(&self, holder: Holder) -> Point<f64, Logical> {
        match holder {
            Holder::Pointer => self.seat.pointer_location(),
            Holder::Finger(_) => self.seat.finger,
        }
    }
}
