//! Packages with known holes in the owner's projects.
//!
//! [`list`] gets the public list of [RustSec](https://rustsec.org) and keeps it. [`look`] compares it with the lock files that
//! `doma-packages` finds, and [`words`] says what came out. That is plain code with version numbers. It can't tell whether a program
//! ever uses the broken part of a package.
//!
//! The list comes from strangers, as lock files do. Nothing of it is run, an address in it is never opened, and its text is cleaned by
//! whoever shows it.

pub mod list;
mod look;
pub mod words;

pub use list::{Entry, Kind, List};
pub use look::{Hole, Item, Look, Unread, group, look};
