//! The lid of a laptop. The backend watches it and knows what is plugged in, and the session manager decides what follows.
//!
//! With another display, a closed lid only switches the laptop's own one off, see `backend/drm/layout.rs`. Without one, nobody sees
//! anything, so the displays go off, whether the computer sleeps then or not. Whatever brings them back when nobody was there brings
//! them back here as well: a lid that never says that it is open again leaves nobody in the dark.

use crate::state::State;
use doma_desktop::{ToProgram, Topic};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Lid {
    closed: bool,
    alone: bool,
}

impl State {
    /// `alone`: it is closed, and there is no other display. For the backend, and for tests.
    pub fn lid_is(&mut self, closed: bool, alone: bool) {
        let before = std::mem::replace(&mut self.desktop.lid, Lid { closed, alone });
        if before == self.desktop.lid {
            return;
        }
        match (closed, alone) {
            (true, true) => tracing::info!("The lid is closed, and there is no other display"),
            (true, false) => tracing::info!("The lid is closed, and another display goes on"),
            (false, _) => tracing::info!("The lid is open"),
        }
        let line = self.describe_lid();
        self.desktop.lines.tell(Topic::Lid, &line);
        match alone {
            true => self.switch_displays(false),
            // Somebody has opened it, or has plugged a display in.
            false if before.alone => self.somebody_is_there(),
            false => {}
        }
    }

    pub(super) fn describe_lid(&self) -> ToProgram {
        let Lid { closed, alone } = self.desktop.lid;
        ToProgram::Lid { closed, alone }
    }
}
