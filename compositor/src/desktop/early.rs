//! Letters that are typed right after a tap on `Super`. The main menu opens a moment later, the first letter closes it again,
//! and Search opens with that one. Until then the others would go to the taskbar or to the window that is active, which may do
//! something else with them. So they wait, once for the menu and once for Search.

use std::time::Duration;

use doma_desktop::Topic;
use smithay::{
    backend::input::InputTime,
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
};

use crate::state::State;

/// Longer than the menu takes, and shorter than anyone waits for a letter if it doesn't come at all.
const PATIENCE: Duration = Duration::from_millis(400);

/// Keys in the order they were pressed and released.
#[derive(Debug, Default)]
pub(super) struct Early {
    /// While keys are held back.
    timer: Option<RegistrationToken>,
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
        if early.timer.is_some() {
            early.keys.push((key, pressed, time));
        }
        early.timer.is_some()
    }

    /// The menu or Search has opened or closed.
    pub(crate) fn menu_is_ready(&mut self) {
        if let Some(timer) = self.desktop.early.timer.take() {
            self.loop_handle.remove(timer);
            self.type_early_keys();
        }
    }

    fn type_early_keys(&mut self) {
        // Among them can be the next tap on `Super`, and then the rest waits once more.
        for (key, pressed, time) in std::mem::take(&mut self.desktop.early.keys) {
            self.key(key, pressed, time);
        }
    }
}
