//! Notices apps that are stuck, lets everything else go first, and says so. And lets the apps that somebody sees go before the others.
//!
//! **At rest it sleeps.** The kernel counts how long each app has had a processor, and wakes this program once an app has had one
//! for a whole minute. It also says when a program starts, and when memory runs short. So nobody has to look again and again.
//! What this costs is in [Performance](../../../docs/PERFORMANCE.md).
//!
//! ```text
//! a minute of processor time ──► was that in one go? ──► a closer look every 15 seconds ──► stuck ──► lower, balloon, Problems
//!                                   │ no                    │ it waits, reads, answers …
//!                                   └──────► fine ◄─────────┘
//! ```
//!
//! **It would rather miss something than be wrong.** It looks only at apps that the session manager or systemd have put into a
//! group of their own. That leaves out Doma itself, and everything that was started in a terminal. Builds, sound, and the app
//! that somebody is using are left alone, too. It never ends anything.
//!
//! | Module | Job |
//! | --- | --- |
//! | [`judge`] | What counts as stuck. Only numbers, tested with made-up ones |
//! | [`timers`] | The kernel's timers on processor time, and its news about programs that start and memory that runs short |
//! | [`groups`] | Which processes belong to an app, and its priority |
//! | [`first`] | Which app goes before which other one, by what somebody sees of it. Nothing to do with being stuck |
//! | [`state`] | Local incident history and which priorities need restoring |
//! | [`policy`] | The profile's priority settings and exceptions |
//! | [`words`] | The balloons |
//! | [`watch`] | Puts all of it together |

pub mod first;
pub mod groups;
pub mod judge;
mod policy;
pub mod state;
pub mod timers;
pub mod watch;
pub mod words;
