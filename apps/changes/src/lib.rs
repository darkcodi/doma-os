//! **Your changes**: what is new, not active, not committed and not pushed, and what to do about each.
//!
//! The logic is in models that know nothing about windows: [`changes`] here, and History's in its own crate. They share
//! how to talk to the profile service ([`service`]), short questions ([`alert`]), diffs and words.

pub mod alert;
pub mod app;
pub mod author;
pub mod changes;
pub mod desk;
pub mod diff;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
#[cfg(any(test, feature = "fake"))]
pub mod fake_bus;
pub mod link;
pub mod parts;
pub mod service;
pub mod words;
