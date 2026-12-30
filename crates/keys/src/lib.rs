//! Doma Keys, as its programs talk about it. What it does and why is in `docs/DOMA_KEYS.md`.
//!
//! | File | What it has |
//! | --- | --- |
//! | `entry.rs` | Kinds of entries, the names of their fields, and which fields are secret |
//! | `rights.rs` | **Who may ask for what.** The table is there |
//! | `request.rs` | What travels over the socket of the owner |
//! | `door.rs` | Both ends of that socket: [`Client`] for programs, [`serve`](door::serve) for the service |
//! | `core.rs` | [`Core`]: the middle of the service, for the parts around it |
//! | `uses.rs` | What somebody does with an entry, in the words of the question and of the log |
//! | `firefox.rs` | What travels between the add-on, the service and the list on the desktop |
//! | `code.rs`, `generate.rs` | One-time codes, and new passwords |
//! | `status.rs` | Open or locked, both computers, and what the owner should look at |
//! | `fake/` | With the feature `fake`: a whole Doma Keys in memory, with the content of the approved pictures |
//!
//! ```no_run
//! use doma_keys::{Client, Find, Reply, Request, Wants};
//! let mut keys = Client::connect()?;
//! let shop = Request::Give {
//!     find: Find::Folder("/home/sam/Projects/shop".into()),
//!     fields: Vec::new(),
//!     wants: Wants::Start { command: "cargo run".into() },
//! };
//! // Waits for the owner's click.
//! if let Reply::Values(values) = keys.ask(&shop)? { /* … */ }
//! # Ok::<(), doma_keys::Refusal>(())
//! ```

mod code;
pub mod core;
pub mod door;
mod entry;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod firefox;
mod generate;
mod request;
mod rights;
mod secret;
mod status;
mod uses;

pub use code::{Code, Digits};
pub use core::{Core, Feed, Values};
pub use door::{Client, Events, GITHUB};
pub use entry::{
    Details, Earlier, Field, Id, KINDS, Kind, NewEntry, Passkey, Row, Used, field, is_secret, label,
};
pub use generate::{Recipe, generate};
pub use request::{
    Bytes, Compared, Event, Exported, Files, Find, How, Kept, Name, Reason, Refusal, Reply,
    Request, Wants,
};
pub use rights::{Asker, May, ROLES, Role, is_typed, may};
pub use secret::Secret;
pub use status::{About, Asking, Computer, Hint, State, Status, Travel, Why};
pub use uses::{MINUTES, SERVER_WAITS, Server, Use, entry_of};
