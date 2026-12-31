//! Everything in `look.rs`, `losing.rs` and `stranger.rs` once more, and this time each look goes to a made-up app of 1Password. So both ways are
//! held to the same. `world/through.rs` is what stands in between, and the name of this file turns it on.

// Each of the three has its own copy of `world`, as when it runs alone.
#![allow(clippy::duplicate_mod)]

#[path = "look.rs"]
mod look;

#[path = "losing.rs"]
mod losing;

#[path = "stranger.rs"]
mod stranger;
