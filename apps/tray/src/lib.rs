//! **Your changes**: what is new, not active, not committed and not pushed, and what to do about each.
//!
//! The logic is in models that know nothing about windows, here and in History. They share
//! how to talk to the profile service ([`service`]), short questions ([`alert`]), diffs and words.

pub mod alert;
pub mod diff;
pub mod service;
pub mod words;
