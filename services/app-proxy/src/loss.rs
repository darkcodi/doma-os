//! The compositor is gone. What ends with it, and how the app hears of that.
//!
//! An app must never wait for something that can't come any more, and must never believe something that no longer
//! holds. Everything else it isn't told, because it comes back.

use std::collections::HashSet;

use rustix::time::{ClockId, clock_gettime};

use crate::app::App;
use crate::model::{Kind, Ref, Up};
use crate::protocol::{Class, op};
use crate::wire::FIRST_SERVER_ID;

/// The clock that compositors put into their events.
fn milliseconds() -> u32 {
    let now = clock_gettime(ClockId::Monotonic);
    (now.tv_sec as u64)
        .wrapping_mul(1000)
        .wrapping_add(now.tv_nsec as u64 / 1_000_000) as u32
}

impl App {
    /// The connection to the compositor has ended.
    pub fn lost(&mut self) {
        let was_live = self.is_live();
        self.link = None;
        if !was_live {
            // Nothing had been rebuilt yet, so nothing is lost.
            return;
        }
        self.waiting.clear();
        let all = self.objects.in_order();
        // What is still on screen, as far as the app knows. The rebuild shows these pictures again.
        let mut on_screen = HashSet::new();
        for one in &all {
            if let Some(surface) = self.objects.surface(*one) {
                on_screen.extend(surface.shown.as_ref().map(|shown| shown.buffer.number));
            }
        }
        // Menus close from the last one opened to the first, as xdg-shell demands.
        for one in all.iter().rev() {
            let object = self.objects.find(*one);
            let is_open = object
                .is_some_and(|object| object.class() == Class::Popup && object.up != Up::Never);
            if is_open && let Some(buffer) = self.dismiss(*one) {
                on_screen.remove(&buffer);
            }
        }
        for one in &all {
            self.end_with_compositor(*one, &on_screen);
        }
    }

    /// Closes a menu, and forgets its picture. A menu belongs to a click that nobody remembers, so it never comes
    /// back. Returns the number of the buffer it showed.
    pub fn dismiss(&mut self, popup: Ref) -> Option<u64> {
        let object = self.objects.find_mut(popup)?;
        let Kind::Popup { xdg } = object.kind else {
            return None;
        };
        object.up = Up::Never;
        self.tell(popup.id, op::POPUP_DONE, &[]);
        let object = self.objects.find_mut(xdg)?;
        // While a compositor is there, it has to hear when the app destroys this one.
        if self.link.is_none() || !matches!(object.up, Up::At(_)) {
            object.up = Up::Never;
        }
        let Kind::XdgSurface { surface, .. } = object.kind else {
            return None;
        };
        let known = self.objects.surface(surface)?;
        known.next = None;
        known.committed = false;
        let shown = known.shown.take();
        self.finish_frames(surface);
        shown.map(|shown| shown.buffer.number)
    }

    /// Nobody will draw this surface again. An app may still wait for the word to go on.
    fn finish_frames(&mut self, surface: Ref) {
        let Some(known) = self.objects.surface(surface) else {
            return;
        };
        let waiting: Vec<Ref> = known
            .frames
            .iter()
            .chain(&known.next_frames)
            .copied()
            .collect();
        let objects = &self.objects;
        // A compositor that is there answers by itself.
        let (there, here): (Vec<Ref>, Vec<Ref>) = waiting.into_iter().partition(|frame| {
            self.link.is_some()
                && objects
                    .find(*frame)
                    .is_some_and(|frame| matches!(frame.up, Up::At(_)))
        });
        if let Some(known) = self.objects.surface(surface) {
            known.frames.retain(|frame| there.contains(frame));
            known.next_frames.retain(|frame| there.contains(frame));
        }
        for frame in here {
            if self.objects.remove(frame.id).is_some() {
                self.tell(frame.id, op::CALLBACK_DONE, &[milliseconds()]);
                self.free_id(frame.id);
            }
        }
    }

    fn end_with_compositor(&mut self, one: Ref, on_screen: &HashSet<u64>) {
        let last = self.serials.last();
        let Some(object) = self.objects.find_mut(one) else {
            return;
        };
        let Up::At(_) = object.up else { return };
        if object.dying {
            self.objects.remove(one.id);
            self.free_id(one.id);
            return;
        }
        object.seen = true;
        object.up = Up::Later;
        let from_compositor = one.id >= FIRST_SERVER_ID;
        let class = object.class();
        let ends = object.interface.events.len() as u16;
        // What to say, in order, and whether the object ends here.
        let mut words: Vec<(u16, Vec<u32>)> = Vec::new();
        let mut never = from_compositor;
        match &mut object.kind {
            Kind::Device { focus, touched, .. } => {
                if let Some(surface) = focus.take() {
                    let leave = if class == Class::Pointer {
                        op::POINTER_LEAVE
                    } else {
                        op::KEYBOARD_LEAVE
                    };
                    words.push((leave, vec![last, surface.id]));
                    if class == Class::Pointer && object.version >= 5 {
                        words.push((op::POINTER_FRAME, vec![]));
                    }
                }
                if std::mem::take(touched) {
                    words.push((op::TOUCH_CANCEL, vec![]));
                }
            }
            Kind::TextInput { focus, .. } => {
                words.extend(
                    focus
                        .take()
                        .map(|surface| (op::TEXT_INPUT_LEAVE, vec![surface.id])),
                );
            }
            Kind::InputMethod { on, dones, .. } => {
                if std::mem::take(on) {
                    *dones = dones.wrapping_add(1);
                    words.push((op::INPUT_METHOD_DEACTIVATE, vec![]));
                    words.push((op::INPUT_METHOD_DONE, vec![]));
                }
            }
            Kind::DataDevice {
                primary,
                dragging,
                selection,
                ..
            } => {
                if std::mem::take(dragging) {
                    words.push((op::DATA_DEVICE_LEAVE, vec![]));
                }
                if std::mem::take(&mut selection.offered) {
                    let event = if *primary {
                        op::PRIMARY_SELECTION
                    } else {
                        op::DATA_DEVICE_SELECTION
                    };
                    words.push((event, vec![0]));
                }
                selection.owed = selection.own.is_some();
            }
            Kind::ControlDevice(selections) => {
                for (selection, event) in selections
                    .iter_mut()
                    .zip([op::CONTROL_SELECTION, op::CONTROL_PRIMARY_SELECTION])
                {
                    if std::mem::take(&mut selection.offered) {
                        words.push((event, vec![0]));
                    }
                }
            }
            // A drag ends with the button it hangs on.
            Kind::Source { dragged: true } => {
                self.cancel(one);
                return;
            }
            Kind::Buffer { picture, busy } => {
                never &= picture.is_none();
                if *busy && !on_screen.contains(&one.number) {
                    *busy = false;
                    words.push((op::BUFFER_RELEASE, vec![]));
                }
            }
            Kind::Token { done, .. } => never |= *done,
            Kind::Planes { finished, .. } => never |= *finished,
            Kind::Constraint { once, on, spent } => {
                if std::mem::take(on) {
                    words.push((op::LOCKED_UNLOCKED, vec![]));
                    *spent |= *once;
                }
                never |= *spent;
            }
            Kind::Switch(on) => {
                if std::mem::take(on) {
                    words.push(match class {
                        Class::Gesture => (ends - 1, vec![last, milliseconds(), 1]),
                        Class::IdleNotification => (op::IDLE_RESUMED, vec![]),
                        _ => (op::INHIBITOR_INACTIVE, vec![]),
                    });
                }
            }
            Kind::Seat { capabilities } => *capabilities = 0,
            Kind::XdgSurface { answered, .. } => *answered = None,
            Kind::Surface(surface) => {
                surface.held = false;
                surface
                    .outputs
                    .iter_mut()
                    .for_each(|(_, confirmed)| *confirmed = false);
            }
            Kind::Tool { near, down } => {
                if std::mem::take(down) {
                    words.push((op::TOOL_UP, vec![]));
                }
                if std::mem::take(near) {
                    words.push((op::TOOL_PROXIMITY_OUT, vec![]));
                    words.push((op::TOOL_FRAME, vec![milliseconds()]));
                }
                words.push((op::TOOL_REMOVED, vec![]));
            }
            Kind::Pad { focus } => {
                words.extend(
                    focus
                        .take()
                        .map(|surface| (op::PAD_LEAVE, vec![last, surface.id])),
                );
                words.push((op::PAD_REMOVED, vec![]));
            }
            _ => {}
        }
        match class {
            Class::Feedback => {
                self.give_up(one);
                return;
            }
            Class::Tablet => words.push((op::TABLET_REMOVED, vec![])),
            Class::Passing => {
                never = true;
                if object.interface.name == "zxdg_imported_v2" {
                    words.push((op::IMPORTED_DESTROYED, vec![]));
                }
            }
            _ => {}
        }
        if never {
            object.up = Up::Never;
        }
        for (event, words) in words {
            self.tell(one.id, event, &words);
        }
    }

    /// The object can't be made. Its app is told what the compositor would say if something like that failed.
    pub fn give_up(&mut self, one: Ref) {
        let Some(object) = self.objects.find_mut(one) else {
            return;
        };
        if !matches!(object.up, Up::At(_)) {
            object.up = Up::Never;
        }
        match (object.class(), &object.kind) {
            (Class::Popup, _) => {
                self.dismiss(one);
            }
            (Class::Source, _) => self.cancel(one),
            (Class::Buffer, _) => self.give_back(one),
            (Class::Feedback, _) => {
                self.tell(one.id, op::FEEDBACK_DISCARDED, &[]);
                self.objects.remove(one.id);
                self.free_id(one.id);
            }
            (
                Class::Planes,
                Kind::Planes {
                    wanted: Some(_),
                    finished: false,
                    ..
                },
            ) => {
                self.tell(one.id, op::PARAMS_FAILED, &[]);
            }
            (
                Class::Token,
                Kind::Token {
                    committed: true,
                    done: false,
                },
            ) => {
                let start = self.down.begin(one.id, op::TOKEN_DONE);
                self.down.text("");
                self.down.finish(start);
            }
            (Class::Passing, _) if object.interface.name == "zxdg_imported_v2" => {
                self.tell(one.id, op::IMPORTED_DESTROYED, &[]);
            }
            _ => {}
        }
    }

    /// Nobody will take anything from this source any more.
    pub fn cancel(&mut self, source: Ref) {
        self.forget_source(source);
        let Some(object) = self.objects.find_mut(source) else {
            return;
        };
        if !matches!(object.up, Up::At(_)) {
            object.up = Up::Never;
        }
        let cancelled = match object.interface.name {
            "wl_data_source" => op::DATA_SOURCE_CANCELLED,
            _ => op::PRIMARY_SOURCE_CANCELLED,
        };
        self.tell(source.id, cancelled, &[]);
    }
}
