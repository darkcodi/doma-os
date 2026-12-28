//! **Services**: what runs in the background, as in Windows 2000, with a plain sentence about each.
//!
//! | File | What it does |
//! | --- | --- |
//! | [`rows`] | Which services the list has, and what is known about each. The words are in `crates/units/services.toml` |
//! | [`app`], [`view`], [`sheet`] | What the window knows and does, how it looks, and the properties of a service |
//! | [`outside`] | systemd, the profile, the journal and other apps |

pub mod app;
pub mod outside;
pub mod rows;
pub mod sheet;
pub mod view;
