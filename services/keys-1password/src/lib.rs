//! Between Doma Keys and 1Password, as a system user of its own. Beside `doma-keys-github` the only part of Doma Keys with a network.
//!
//! **It decides nothing.** The service connects to its socket (`doma_keys::one_password::SOCKET`) while Doma Keys is open, sends one
//! [`Job`](doma_keys::one_password::Job) after the other, and hangs up when it closes. `doma_one_password::serve` is the talk. The sign-in
//! says which way it is: the app of 1Password on this computer (`doma_one_password::app`), or [`Op`], which does the jobs with `op`, the
//! program of 1Password. **Nothing is fetched before somebody has chosen that one.**
//!
//! It knows everything that is at 1Password, and nothing else that is in Doma Keys. What it could do, if somebody took it over: read and
//! change that account. No program of the owner can look at it or at its folder, and it keeps nothing when it ends but `op` itself.
//!
//! systemd starts it with the first connection. When the service hangs up, it ends, and with it everything that `op` has left: its daemon, the
//! session, and the folder with the Secret Key in `/run`.
//!
//! | File | What it does |
//! | --- | --- |
//! | [`op`] | Every command of `op` |
//! | `run.rs` | One start of it: the pipes, the terminal for the sign-in, its time, and what its errors mean |
//! | `json.rs` | How its JSON becomes an [`Item`](doma_keys::one_password::Item), and a new login JSON |
//! | [`program`] | Fetches `op` from 1Password and checks it |
//! | [`network`] | Waits for a network |
//! | [`link`] | `doma-keys-link`, another program: it runs as the owner and makes the connections to the app of 1Password |

mod json;
pub mod link;
pub mod network;
pub mod op;
pub mod program;
mod run;

pub use op::Op;
pub use program::Program;
