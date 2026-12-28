//! Whether the lock screen still does something. Only this one program can open a session that is locked, so if it hangs, its
//! owner stands in front of it and can't get in. One that crashes is started again by the session manager, but it can't see
//! that one hangs. So this looks, and says so:
//!
//! | When | What is expected |
//! | --- | --- |
//! | It was started, or its connection is gone | It asks for the lock |
//! | Somebody presses a key or a button while the session is locked | It answers a question on `desktop.sock` |
//!
//! **One question at a time, and no timer without one.** Every time it takes too long, the next one may take twice as long.
//! Otherwise a computer that is only slow would never get as far as a sign-in.

use std::time::Duration;

use doma_desktop::{LockState, ToProgram, Topic};
use smithay::reexports::calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};

use crate::state::State;

const PATIENCE: Duration = Duration::from_secs(10);
const MOST: Duration = Duration::from_secs(160);

#[derive(Debug)]
pub(super) struct Alive {
    /// While something is expected.
    late: Option<RegistrationToken>,
    patience: Duration,
}

impl Default for Alive {
    fn default() -> Self {
        Alive {
            late: None,
            patience: PATIENCE,
        }
    }
}

impl State {
    /// How long a lock screen may take. For tests.
    pub fn wait_for_lock_screen(&mut self, patience: Duration) {
        self.desktop.alive.patience = patience;
    }

    /// The lock screen has to do something from now on.
    pub(super) fn expect_sign_of_life(&mut self) {
        if self.desktop.alive.late.is_some() || !self.is_covered() {
            return;
        }
        let Some(pid) = self.desktop.lock.screen else {
            return;
        };
        let timer = Timer::from_duration(self.desktop.alive.patience);
        let armed = self.loop_handle.insert_source(timer, move |_, _, state| {
            let alive = &mut state.desktop.alive;
            alive.late = None;
            alive.patience = (2 * alive.patience).min(MOST);
            tracing::warn!("The lock screen doesn't answer.");
            let line = ToProgram::LockScreenStuck { pid };
            // Only the session manager watches these.
            state.desktop.lines.tell(Topic::Shortcuts, &line);
            TimeoutAction::Drop
        });
        self.desktop.alive.late = armed.ok();
    }

    /// It has done what was expected, or it is another one.
    pub(super) fn lock_screen_lives(&mut self) {
        if let Some(late) = self.desktop.alive.late.take() {
            self.loop_handle.remove(late);
        }
    }

    /// The session is open.
    pub(super) fn needs_no_lock_screen(&mut self) {
        self.lock_screen_lives();
        self.desktop.alive.patience = PATIENCE;
    }

    /// Somebody has pressed something. If the session is locked, they want to get in.
    pub(super) fn ask_lock_screen(&mut self) {
        let lock = &self.desktop.lock;
        if self.desktop.alive.late.is_some() || lock.state != LockState::Locked {
            return;
        }
        if let Some(pid) = lock.screen
            && self.desktop.lines.ask_lock_screen(pid)
        {
            self.expect_sign_of_life();
        }
    }
}
