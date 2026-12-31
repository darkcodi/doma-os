//! Doma Keys, as its programs talk about it. What it does and why is in `docs/DOMA_KEYS.md`.
//!
//! | File | What it has |
//! | --- | --- |
//! | `entry.rs` | Kinds of entries, the names of their fields, and which fields are secret |
//! | `rights.rs` | **Who may ask for what.** The table is there |
//! | `request.rs` | What travels over the socket of the owner |
//! | `door.rs` | Both ends of that socket: [`Client`] for programs, [`serve`](door::serve) for the service |
//! | `core.rs` | [`Core`]: the middle of the service, for the parts around it |
//! | `github.rs` | What a request to GitHub does, and what a permission covers there |
//! | `apps.rs` | Who an app is, for the passwords that apps save |
//! | `old.rs` | The files of oo7 in the home folder, where those passwords were before |
//! | `window.rs` | How a program opens the window at a certain place |
//! | `uses.rs` | What somebody does with an entry, in the words of the question and of the log |
//! | `firefox.rs` | What travels between the add-on, the service and the list on the desktop |
//! | `one_password.rs` | Doma Keys and 1Password as the same: what the service, the program with the network and the window tell each other |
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

pub mod apps;
pub mod aside;
mod code;
pub mod core;
pub mod door;
mod entry;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod firefox;
mod generate;
pub mod github;
pub mod link;
mod newer;
pub mod old;
pub mod one_password;
mod request;
mod rights;
mod runs;
mod secret;
mod status;
mod uses;
pub mod window;

pub use code::{Code, Digits};
pub use core::{Core, Feed, OldFile, Values};
pub use door::{Client, Events};
pub use entry::{
    Details, Earlier, Field, Id, KINDS, Kind, NewEntry, Passkey, PasskeyRow, Row, Used, field,
    host, is_secret, label,
};
pub use generate::{Recipe, generate};
pub use request::{
    AtHost, Bytes, COPY_START, Compared, Event, Exported, Files, Find, GoneComputer, HostKey, How,
    Inside, Kept, Name, Paper, Reason, Refusal, Reply, Request, Wants, WasIn, is_a_copy,
};
pub use rights::{Asker, Free, May, ROLES, Role, may};
pub use runs::{Run, Runs};
pub use secret::Secret;
pub use status::{About, AddOn, Asking, Computer, Hint, State, Status, Travel, Why};
pub use uses::{MINUTES, SERVER_WAITS, Server, Use, entry_of, sentence, unanswered, what_it_saw};
