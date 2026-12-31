//! Keeps Doma Keys and 1Password the same: when it looks, and what the window sees of it. How two sides become one is in
//! `crates/one-password`, and what goes over the network does `doma-keys-1password`. Package 10. **Nobody has written it yet.**
//!
//! One thread, for as long as the service runs. It sleeps for `doma_one_password::When::next`, or until there is a reason:
//!
//! | Reason | From |
//! | --- | --- |
//! | It has opened, or it closes | `service.rs`, where it opens and at `Event::Closing`. **Closing hangs up at once,** and the look stops where it is |
//! | Somebody is at a field | `Core::looks_elsewhere` and `Core::offer` |
//! | An entry is another one | `Service::tell_change`, unless the change came from here |
//! | Nobody is there any more, or somebody is again | `IdleHint` of the session, from logind |
//! | The network is back | `Line::wait_for_network` |
//! | Something from the window | [`more`] |
//!
//! **No lock of the service is held while something goes over the network.** `doma_one_password::Here` takes it for each step.
//!
//! On the disk is one file beside `here.sealed`, sealed like it: `one-password.sealed` with the sign-in and
//! `doma_one_password::Known`. Neither ever gets into the set for the repository.

use crate::service::Service;
use doma_keys::Refusal;
use doma_keys::one_password::{OnePassword, Wish};

/// What the window asks for. [`crate::core`] has asked the guard already if it had to.
pub fn more(_: &Service, wish: Wish) -> Result<OnePassword, Refusal> {
    match wish {
        Wish::State => Ok(OnePassword::default()),
        _ => Err(Refusal::NotKnown),
    }
}
