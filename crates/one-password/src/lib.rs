//! 1Password and [Doma Keys](../../../docs/DOMA_KEYS.md) as the same: how two sides become one, how the app of 1Password is asked, and how `op`, its
//! program for a terminal, is started.
//!
//! | File | What it has |
//! | --- | --- |
//! | `look.rs` | **Read it first.** One look: what comes, what goes, what waits for the owner. It has no network and no files, only [`Here`] and [`There`] |
//! | `merge.rs` | One entry and one item, field by field, against what both had last |
//! | `names.rs` | Which field of an item is which field of an entry, and when two values are the same |
//! | `when.rs` | When it looks: at a click into a field, after a change, and in between while somebody is there |
//! | `line.rs` | Both ends of the connection between the service and the program with the network |
//! | `app/` | **The first way:** 1Password by way of its own app on this computer, without a password and without `op`. [`app::App`] is the [`Account`] for it |
//! | `hidden.rs` | Starts a program with arguments that nobody can read in `/proc`. **Every change of an item goes through it** |
//! | `fake/` | With the feature `fake`: a made-up `op` with an account in a folder, and what a phone does to that account |
//! | `tests/recordings/` | What the real program did, step by step. The made-up one has to do the same |
//!
//! The service of Doma Keys calls [`look`] and has no network. `services/keys-1password` talks to the app or starts `op`, and only does what it is told.
//!
//! What was found out about the real `op`, version 2.42.0, without an account:
//!
//! - **An entry with a passkey may never be changed with JSON.** `op` puts the entry together anew from what the JSON says, and the JSON says
//!   nothing of the passkey: it is gone on the phone, too. Whoever only reads can't even tell that there is one. A change by argument
//!   (`password=…`) leaves everything as it was that `op` doesn't know. But every program of this computer can read arguments, so they go
//!   through [`hidden::Hidden`].
//! - **Its input is `/dev/null` or something to read.** With an empty pipe, a change by argument fails. A list of entries is only taken from a pipe
//!   and not from a file.
//! - **It never gives up by itself.** If the server says nothing, it waits for more than a minute. Whoever starts it needs a deadline.
//! - **A new entry gets its number from `op`.** If it is killed before it could say the number, the entry is there all the same. So a new one has a
//!   mark by which it is found again, [`doma_keys::one_password::MARK`].

pub mod app;
#[cfg(feature = "fake")]
pub mod fake;
pub mod hidden;
mod line;
mod look;
mod merge;
mod names;
mod when;

pub use line::{Account, Helps, Line, SignedIn, serve};
pub use look::{
    Again, Applied, Here, Instead, Kept, Known, Much, Outcome, Seen, Short, Step, There, id_for,
    look,
};
pub use merge::{Entry, Field};
pub use names::{Common, ITEM, STATE, State, is_shared, kind};
pub use when::{Reason, When};
