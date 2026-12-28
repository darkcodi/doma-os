//! Letters that are typed right after a tap on `Super`. The main menu opens a moment later, the first letter closes it again,
//! and Search opens with that one. Until then the others would go to the taskbar or to the window that is active, which may do
//! something else with them. So they wait, once for the menu and once for Search.
//!
//! The same goes for a password that somebody types while the lock screen is on its way. Those letters wait until it shows, and
//! never go anywhere else.

use std::time::Duration;

use doma_desktop::Topic;
use smithay::{
    backend::{input::InputTime, renderer::utils::with_renderer_surface_state},
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
    utils::IsAlive,
};

use crate::{seat::May, state::State};

/// Longer than the menu takes, and shorter than anyone waits for a letter if it doesn't come at all.
const PATIENCE: Duration = Duration::from_millis(400);

/// A lock screen that takes longer than this doesn't come, and the keys that switch to another console have to work.
const LOCK_PATIENCE: Duration = Duration::from_secs(10);

/// The power button, as in `linux/input-event-codes.h`. It turns the computer off if there is no lock screen that could ask.
const POWER: u32 = 116;

/// Keys in the order they were pressed and released.
#[derive(Debug, Default)]
pub(super) struct Early {
    /// While keys are held back.
    timer: Option<RegistrationToken>,
    /// They are for the lock screen, and for nobody else.
    for_lock: bool,
    keys: Vec<(u32, bool, InputTime)>,
}

impl State {
    /// `Super` was tapped just now, and the next key may be meant for what opens.
    pub(crate) fn expect_menu(&mut self) {
        if !self.desktop.lines.is_watched(Topic::Super) || self.desktop.early.timer.is_some() {
            return;
        }
        let timer = Timer::from_duration(PATIENCE);
        let armed = self.loop_handle.insert_source(timer, |_, _, state| {
            state.desktop.early.timer = None;
            state.type_early_keys();
            TimeoutAction::Drop
        });
        // Without a timer, keys go where they always go.
        self.desktop.early.timer = armed.ok();
    }

    /// Whether this key waits.
    pub(crate) fn is_early(&mut self, key: u32, pressed: bool, time: InputTime) -> bool {
        let early = &mut self.desktop.early;
        // One that no app may have isn't for anybody later either.
        if early.for_lock && key == POWER || self.seat.may != May::Anything {
            return false;
        }
        if early.timer.is_some() {
            early.keys.push((key, pressed, time));
        }
        early.timer.is_some()
    }

    /// The menu or Search has opened or closed.
    pub(crate) fn menu_is_ready(&mut self) {
        if self.desktop.early.for_lock {
            return;
        }
        if let Some(timer) = self.desktop.early.timer.take() {
            self.loop_handle.remove(timer);
            self.type_early_keys();
        }
    }

    /// The session is locked, and the lock screen isn't there yet. What is typed from now on waits for it.
    pub(super) fn expect_lock_screen(&mut self) {
        if self.is_lock_screen_ready() {
            // It shows its picture already, and takes letters behind that.
            return;
        }
        if let Some(timer) = self.desktop.early.timer.take() {
            self.loop_handle.remove(timer);
        }
        let timer = Timer::from_duration(LOCK_PATIENCE);
        let armed = self.loop_handle.insert_source(timer, |_, _, state| {
            state.desktop.early.timer = None;
            state.stop_waiting_for_lock_screen(true);
            TimeoutAction::Drop
        });
        self.desktop.early.for_lock = armed.is_ok();
        self.desktop.early.timer = armed.ok();
    }

    /// Whether the lock screen shows and has the keyboard.
    fn is_lock_screen_ready(&self) -> bool {
        let focus = self.seat.keyboard().current_focus();
        self.is_covered()
            && focus.is_some_and(|surface| {
                let shows = with_renderer_surface_state(&surface, |state| state.buffer().is_some());
                surface.alive() && shows.unwrap_or(false)
            })
    }

    /// Part of the end of every turn.
    pub(super) fn look_for_lock_screen(&mut self) {
        if self.desktop.early.for_lock && self.is_lock_screen_ready() {
            self.stop_waiting_for_lock_screen(false);
        }
    }

    /// `forget`: nobody gets the letters. That a key was let go still counts.
    pub(super) fn stop_waiting_for_lock_screen(&mut self, forget: bool) {
        if !std::mem::take(&mut self.desktop.early.for_lock) {
            return;
        }
        if let Some(timer) = self.desktop.early.timer.take() {
            self.loop_handle.remove(timer);
        }
        if forget {
            self.desktop.early.keys.retain(|(_, pressed, _)| !pressed);
        }
        self.type_early_keys();
    }

    fn type_early_keys(&mut self) {
        // Among them can be the next tap on `Super`, and then the rest waits once more.
        for (key, pressed, time) in std::mem::take(&mut self.desktop.early.keys) {
            self.key(key, pressed, time);
        }
    }
}
