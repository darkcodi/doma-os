//! What somebody has opened, and what the desktop runs by itself. The groups of the kernel say that, and no list of names, which
//! would miss the next new program. See "Groups of apps" in `docs/ARCHITECTURE.md`.

use crate::{Look, Process, me};
use std::sync::Arc;

/// What starts everything in a session.
const SESSION_MANAGER: &str = "doma-session-manager";
/// Whoever ranks as low as this is a helper for one moment, such as Doma's reader of pictures.
const HELPER: i32 = 1000;

/// The desktop, as its session manager is.
#[derive(Debug, Clone, Default)]
pub struct Desktop {
    group: Arc<str>,
    rank: i32,
}

impl Desktop {
    pub fn of(session_manager: &Process) -> Desktop {
        Desktop {
            group: session_manager.group.clone(),
            rank: session_manager.rank,
        }
    }

    /// Whether it is in the group of the desktop, where its parts are and also most of Doma's own apps.
    pub fn is_in(&self, process: &Process) -> bool {
        process.group == self.group
    }

    /// Whether it is an app or a program in Terminal, or was started by one. What can't be told belongs to the system.
    pub fn has_opened(&self, process: &Process) -> bool {
        if self.is_in(process) {
            // The session manager gives apps another rank than itself, and the parts of the desktop have its own.
            return process.rank != self.rank && process.rank < HELPER;
        }
        // The groups of systemd's user manager are beside that of the session.
        let person = self.group.rsplit_once('/').map_or("", |(person, _)| person);
        let below = process.group.strip_prefix(person);
        let Some(units) = below.and_then(|below| below.strip_prefix("/user@")) else {
            return false;
        };
        // An app can have more groups in its own. systemd makes a service for what it starts by itself, and a scope for a program
        // that somebody else has started. The only other scope is its own.
        let mut units = units.split('/').skip(1);
        let unit = units.find(|name| name.ends_with(".scope") || name.ends_with(".service"));
        unit.is_some_and(|unit| unit.ends_with(".scope") && unit != "init.scope")
    }
}

impl Look {
    /// The desktop that this program runs on. There can be more of them: every virtual screen has one.
    pub fn desktop(&self) -> Desktop {
        let is_it = |process: &&Process| &*process.name == SESSION_MANAGER;
        let above = |process: &&Process| self.get(process.parent);
        let own = std::iter::successors(self.get(std::process::id() as i32), above).take(64);
        let mut all = self.processes.iter().filter(|process| process.user == me());
        let found = own.into_iter().find(is_it).or_else(|| all.find(is_it));
        found.map(Desktop::of).unwrap_or_default()
    }
}
