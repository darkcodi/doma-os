//! The session and the computer as a whole: lock, idle, lid, sleep, restart and shutdown.
//!
//! [`Logind`] is the real thing, [`FakeLogin`] the one for tests and virtual screens.

mod fake;
pub(crate) mod logind;

pub use fake::FakeLogin;
pub use logind::Logind;

use crate::Result;
use std::os::fd::OwnedFd;
use tokio::sync::{broadcast, watch};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoginState {
    /// False while logind doesn't answer, or doesn't know this session.
    pub available: bool,
    /// The session is the one on screen, and not one behind another console.
    pub active: bool,
    /// What Doma told logind with [`Login::set_locked`]. The compositor decides, not logind.
    pub locked: bool,
    /// Nobody uses the computer, as Doma told logind with [`Login::set_idle`].
    pub idle: bool,
    pub lid_closed: bool,
}

/// Something that happens once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Somebody wants the session locked, for example with `loginctl lock-session`.
    Lock,
    /// Somebody wants it unlocked. Doma doesn't do that: only a sign-in on the lock screen opens a session.
    Unlock,
    /// The computer is about to sleep. It waits for every [`Hold`], but only for a few seconds.
    SleepComing,
    Woke,
    /// The computer is about to restart or shut down.
    ShuttingDown,
}

/// The events from now on.
#[derive(Debug)]
pub struct Events(broadcast::Receiver<Event>);

impl Events {
    /// Waits for the next one. `None` when the adapter is gone.
    pub async fn next(&mut self) -> Option<Event> {
        loop {
            match self.0.recv().await {
                Ok(event) => return Some(event),
                // Whoever is so far behind needs the newest ones most.
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

/// What happens to the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    Sleep,
    Restart,
    ShutDown,
}

impl Leave {
    /// As in "Doma can't …".
    fn verb(self) -> &'static str {
        match self {
            Leave::Sleep => "sleep",
            Leave::Restart => "restart",
            Leave::ShutDown => "shut down",
        }
    }
}

/// What a [`Hold`] is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Before {
    Sleep,
    ShutDown,
}

/// The computer waits with something until this is dropped, for a few seconds at most.
#[derive(Debug)]
pub struct Hold {
    _held: Held,
}

#[derive(Debug)]
#[allow(dead_code, reason = "they only have to be there")]
enum Held {
    Descriptor(OwnedFd),
    Fake(watch::Receiver<()>),
}

/// What Doma does with the session and the computer.
///
/// The state follows by itself, whoever changes something. A request ends when its work is done, and the state shows it then.
#[async_trait::async_trait]
pub trait Login: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<LoginState>;

    /// Listen before you take a [`Hold`], or the first event can be missed.
    fn events(&self) -> Events;

    /// Makes the computer wait a moment, for example until the screen is locked. Drop it when that is done, and take a new
    /// one after [`Event::Woke`].
    async fn hold(&self, before: Before, why: &str) -> Result<Hold>;

    /// Whether the computer can do this now. If not, the error says who or what is in the way.
    async fn may(&self, leave: Leave) -> Result<()>;

    /// Does it. With `anyway`, programs that ask to wait are ignored.
    async fn leave(&self, leave: Leave, anyway: bool) -> Result<()>;

    /// Tells the system that the screen is locked. It locks nothing.
    async fn set_locked(&self, locked: bool) -> Result<()>;

    /// Tells the system that nobody uses the computer.
    async fn set_idle(&self, idle: bool) -> Result<()>;
}

mod words {
    //! Sentences that the fake says, too.

    use super::Leave;
    use crate::Error;

    pub fn missing() -> Error {
        Error::Unavailable("The session isn't available, because logind isn't running.".into())
    }

    pub fn in_the_way(who: &str, why: &str) -> Error {
        Error::Busy(format!(
            "{who} asks to wait: {}.",
            why.trim_end_matches('.')
        ))
    }

    pub fn cannot(leave: Leave) -> Error {
        Error::Refused(format!("This computer can't {}.", leave.verb()))
    }
}
