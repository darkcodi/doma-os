//! Between Doma Keys and 1Password, as a system user of its own. Beside `doma-keys-github` the only part of Doma Keys with a network.
//!
//! **It decides nothing.** The service connects to its socket (`doma_keys::one_password::SOCKET`) while Doma Keys is open, sends one
//! [`Job`](doma_keys::one_password::Job) after the other, and hangs up when it closes. `doma_one_password::serve` is the talk. What this
//! program adds is [`Op`], which does the jobs with `op`, the program of 1Password.
//!
//! It knows everything that is at 1Password, and nothing else that is in Doma Keys. What it could do, if somebody took it over: read and
//! change that account. No program of the owner can look at it or at its folder, and it keeps nothing when it ends.
//!
//! systemd starts it with the first connection. When the service hangs up, it ends, and with it everything that `op` has left: its daemon, the
//! session, and the folder with the Secret Key in `/run`.
//!
//! | File | What it does |
//! | --- | --- |
//! | [`op`] | Every command of `op`, how its JSON becomes an [`Item`](doma_keys::one_password::Item), and what its errors mean |
//! | [`link`] | `doma-keys-link`, another program: it runs as the owner and makes the connections to the app of 1Password |
//!
//! `program.rs`, which fetches `op` from 1Password and checks it, and `network.rs`, which waits for a network, are still to be written.

pub mod link;
pub mod op;

pub use op::Op;
