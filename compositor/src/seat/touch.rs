//! Fingers. On a frame, the first one acts like the left button. In an app, all of them go to the app.

use smithay::{
    backend::input::{InputTime, TouchSlot},
    input::touch::{DownEvent, MotionEvent, UpEvent},
    utils::{Logical, Point, SERIAL_COUNTER},
};

use super::{LEFT, drags::Holder, pointer::Under};
use crate::{decor::Pointer, state::State};

impl State {
    pub(super) fn finger_down(&mut self, finger: u32, at: Point<f64, Logical>, time: InputTime) {
        if !(at.x.is_finite() && at.y.is_finite()) {
            return;
        }
        self.seat.nothing_was_tapped();
        // There is no pointer while a finger is used.
        self.redraw_pointer();
        self.cursor.visible = false;
        self.leave_decor();

        let at = self.displays.confine(at);
        self.seat.finger = at;
        if self.click_sharing(at, true) || self.click_windows(at) {
            return;
        }
        let touch = self.seat.touch.clone();
        let under = self.under(at);
        if self.popup_grab.is_some() && !self.belongs_to_menu(&under) {
            self.dismiss_popups();
        }
        let focus = match &under {
            Under::Decor(spot) if self.seat.decor_finger.is_none() => {
                self.seat.decor_finger = Some((finger, *spot));
                self.press_decor(*spot, Holder::Finger(finger), LEFT, time);
                return;
            }
            Under::Surface {
                surface, corner, ..
            } => {
                self.seat.touched = Some(surface.clone());
                Some((surface.clone(), *corner))
            }
            _ => None,
        };
        if !touch.is_grabbed() {
            self.click(&under);
            self.focus_before_press();
        }
        touch.down(
            self,
            focus,
            &DownEvent {
                slot: slot(finger),
                location: at,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
    }

    pub(super) fn finger_moved(&mut self, finger: u32, at: Point<f64, Logical>, time: InputTime) {
        if !(at.x.is_finite() && at.y.is_finite()) {
            return;
        }
        let at = self.displays.confine(at);
        self.seat.finger = at;
        if self.drag_moved(Holder::Finger(finger), at) || self.is_decor_finger(finger) {
            return;
        }
        let focus = match self.under(at) {
            Under::Surface {
                surface, corner, ..
            } => Some((surface, corner)),
            _ => None,
        };
        let touch = self.seat.touch.clone();
        touch.motion(
            self,
            focus,
            &MotionEvent {
                slot: slot(finger),
                location: at,
                time,
            },
        );
        if self.dragged.is_some() {
            self.redraw_all();
        }
    }

    pub(super) fn finger_up(&mut self, finger: u32, time: InputTime) {
        let dragged = self.drag_released(Holder::Finger(finger), LEFT)
            || self.drag_released(Holder::Finger(finger), 0);
        if let Some((_, spot)) = self
            .seat
            .decor_finger
            .take_if(|(other, ..)| *other == finger)
        {
            let answer = self.tell_decor(spot, Pointer::Release { button: LEFT });
            self.act(answer.acts, Holder::Finger(finger), LEFT);
            self.leave_decor();
            return;
        }
        if dragged {
            return;
        }
        let touch = self.seat.touch.clone();
        touch.up(
            self,
            &UpEvent {
                slot: slot(finger),
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
    }

    pub(super) fn finger_frame(&mut self) {
        let touch = self.seat.touch.clone();
        touch.frame(self);
    }

    pub(super) fn finger_cancel(&mut self) {
        if self.seat.decor_finger.take().is_some() {
            self.leave_decor();
        }
        self.seat.touched = None;
        let touch = self.seat.touch.clone();
        touch.cancel(self);
    }

    fn is_decor_finger(&self, finger: u32) -> bool {
        self.seat
            .decor_finger
            .is_some_and(|(other, ..)| other == finger)
    }

    /// Whether this belongs to the app whose menu is open.
    fn belongs_to_menu(&self, under: &Under) -> bool {
        use smithay::reexports::wayland_server::Resource;
        let menu = self
            .popup_grab
            .as_ref()
            .and_then(|grab| grab.current_grab());
        match (under, menu) {
            (Under::Surface { surface, .. }, Some(menu)) => surface.id().same_client_as(&menu.id()),
            _ => false,
        }
    }
}

fn slot(finger: u32) -> TouchSlot {
    Some(finger).into()
}
