//! 1Password's own program `op`, as Doma uses it to keep [Doma Keys](../../../docs/DOMA_KEYS.md) the same as 1Password.
//!
//! | File | What it has |
//! | --- | --- |
//! | `hidden.rs` | Starts a program with arguments that nobody can read in `/proc`. **Every change of an entry goes through it** |
//! | `fake/` | With the feature `fake`: a made-up `op` with an account in a folder, and what a phone does to that account |
//! | `tests/recordings/` | What the real program did, step by step. The made-up one has to do the same |
//!
//! What was found out about the real one, version 2.42.0, without an account:
//!
//! - **An entry with a passkey may never be changed with JSON.** `op` puts the entry together anew from what the JSON says, and the JSON says
//!   nothing of the passkey: it is gone on the phone, too. Whoever only reads can't even tell that there is one. A change by argument
//!   (`password=…`) leaves everything as it was that `op` doesn't know. But every program of this computer can read arguments, so they go
//!   through [`hidden::Hidden`].
//! - **Its input is `/dev/null` or something to read.** With an empty pipe, a change by argument fails. A list of entries is only taken from a pipe
//!   and not from a file.
//! - **It never gives up by itself.** If the server says nothing, it waits for more than a minute. Whoever starts it needs a deadline.
//! - **A new entry gets its number from `op`.** If it is killed before it could say the number, the entry is there all the same. So a new one needs a
//!   mark by which it is found again.

#[cfg(feature = "fake")]
pub mod fake;
pub mod hidden;
