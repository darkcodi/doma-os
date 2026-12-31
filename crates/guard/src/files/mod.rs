//! Protected files: what only some programs may open. docs/PROTECTED_FILES.md says what it does for the owner and how it works.
//!
//! | Module | What it has |
//! | --- | --- |
//! | `list.rs` | What is protected without being asked, and who may open it |
//! | `rules.rs` | What the owner has changed about that, and every step that can change it |
//! | `program.rs` | How a list names a program |
//! | `types.rs` | What travels between the guard and the windows |
//! | `client.rs` | Asking the guard over the system bus |
//! | `closed.rs` | Whether a file is protected, by where it really is |
//! | `included.rs` | What the guard remembers about protected files in the owner's repository |
//! | `fake.rs` | A made-up guard for the tests of the windows, and for virtual screens |

#[cfg(feature = "bus")]
mod client;
mod closed;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod included;
mod list;
mod program;
mod rules;
mod types;

#[cfg(feature = "bus")]
pub use client::{Files, closed};
pub use closed::{Closed, Elsewhere, Place};
pub use included::{Include, Included};
pub use list::{FOR_FOLDERS, Thing, USUAL, room_home};
pub use program::{InStore, Program};
pub use rules::{
    Change, InProfile, MOST_FOLDERS, MOST_PROGRAMS, Rules, Step, Wishes, can_be_protected,
    folder_id, in_words, is_folder, name_of,
};
pub use types::{Allowed, InRoom, Refused, RoomSaid, Row, Seen, Settled, State, Wanted, Why, rows};

/// How long **Allow** lets a program and everything that it starts open something, if it can't be for good.
pub const MINUTES: u32 = 240;

/// So many files that were picked go into one call. The rest goes into the next one.
pub const PICKED_AT_ONCE: usize = 200;
