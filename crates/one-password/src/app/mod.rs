//! 1Password by way of its own app on this computer. **The first way, and the default:** the app has the account open already, so Doma keeps no
//! password, fetches no program and needs no network.
//!
//! | File | What it has |
//! | --- | --- |
//! | `wire.rs` | A message to the app and its answer, in pieces, with a deadline |
//! | `client.rs` | The three things that the app does for a program: let it in, do something, let it go. What its errors mean |
//! | `items.rs` | How the app writes an item, and how a change gets into it |
//! | `account.rs` | [`App`], the [`Account`](crate::Account) on top of it |
//! | `asking.rs` | [`Asking`]: when 1Password may ask the owner. For the service |
//! | `place.rs` | [`Places`]: whether the app is there, and the connection. For `doma-keys-link`, which runs as the owner |
//! | `fake.rs` | With the feature `fake`: [`fake::MadeUp`], an app with an account in memory |
//!
//! # Where this is from
//!
//! 1Password publishes how a program talks to the app: `onepassword-ipc-client` has the pieces, and `onepassword-sdk-go` what is in them. Nothing
//! was taken from there, and nothing of 1Password is loaded into Doma. Both say that these are version 0, so **everything that isn't
//! understood is an error and never a guess.** What was found out, by reading and by letting 1Password's own library (8.12.46) talk to a
//! listener of ours:
//!
//! - **The socket has no file,** so any program can listen there before the app does. 1Password's advice is to look who listens
//!   before anything counts, and [`doma_keys::link`] does it before anything is said.
//! - **The app looks which program has connected.** It asks the owner once for each program and account, and forgets the yes after ten minutes without
//!   a request or when it locks. A new connection for each request is what its own library does.
//! - **Two questions at once: it says no to the second one** without asking anybody. So one after the other.
//! - **A list says when an item has changed and not in which version.** That is in whole seconds, and nobody says by whose clock.
//! - **What is in the archive can't be read,** and one such number in a request for many makes all of them fail.
//! - **It never says that there is a passkey,** as `op` doesn't. See [`doma_keys::one_password::Changes`].
//! - Another main website stays beside the old one, and all websites can't be taken away. So Doma never changes those.

mod account;
mod asking;
mod client;
#[cfg(feature = "fake")]
pub mod fake;
mod items;
mod place;
mod wire;

pub use account::{App, Ways};
pub use asking::{Asked, Asking, OnceADay};
pub use client::Times;
pub use place::{Places, SOCKET, is_1password};
