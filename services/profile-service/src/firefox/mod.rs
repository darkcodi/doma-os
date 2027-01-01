//! What the owner sets in Firefox is in the Doma profile, and the other way round: `firefox.toml` and `firefox-bookmarks.toml` in the folder of this
//! computer.
//!
//! `crates/firefox` decides what counts, and has no files and no clock. `crates/firefox-files` reads and writes the files of Firefox, in a process
//! without any rights. **Here is what is between them:** which Firefox it is, when somebody looks, Firefox's lock, and an order in which each step can
//! be done again after a crash.
//!
//! | Module | Job |
//! | --- | --- |
//! | `state` | What the rest of this service calls, and what it gets to know: [`State`], [`look()`], [`clicked`], [`goes_to`] |
//! | `question` | Asks the owner before something in the profile opens something in Firefox |
//! | `store` | Gets extensions from addons.mozilla.org |
//! | `look` | One look from beginning to end: [`Firefox::look`], and [`Firefox::answer`] after a question |
//! | `step` | Writing into Firefox while it is closed, going on after a crash, and the profile for a new Firefox |
//! | `who` | Which Firefox takes part, and which of its profiles |
//! | `watch` | [`follow`]: when to look |
//! | `lock` | Firefox's own lock, and whether it has really ended |
//! | `files` | Opening its files and having them read |
//! | `memory` | What Doma remembers |
//! | `folder` | Folders and files without links |
//!
//! ```text
//! begin, stay ─▶ follow ── Why ──▶ Firefox::look ─▶ Looked ─┬─ a question ─▶ question ─▶ Firefox::answer
//!                                        ▲                  ├─ extensions to get ─▶ store, and look once more
//!        Your changes, the profile ──────┘                  └─ sentences for Your changes
//! ```
//!
//! **Doma writes into Firefox only what the owner has agreed to, and only while Firefox is closed.** Whatever can't be read is unknown: it moves in no
//! direction. The caller holds [the writer](crate::service::Writer), and says which folder of the profile it is.

mod files;
mod folder;
mod lock;
mod look;
mod memory;
mod question;
mod state;
mod step;
mod store;
mod watch;
mod who;

pub use look::{About, Fetched, Firefox, Looked, Why};
pub use state::{State, begin, clicked, goes_to, is_about, look, openings, stay};
pub use watch::follow;
pub use who::{Theirs, of_the_owner};

#[cfg(test)]
mod tests;
