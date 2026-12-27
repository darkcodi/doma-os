//! System Properties: what this computer is, which build and which profile are running, and the way to somebody else's desktop: open it, try it, save
//! it, make it your own (docs/SHARING.md).
//!
//! [`model`] holds all the logic and draws nothing. What it asks and how the answers travel is shared with Share, in
//! `doma_share`. Only the questions about versions of Doma itself are here, in [`offers`].

pub mod app;
pub mod keys;
pub mod machine;
pub mod model;
pub mod offers;
pub mod picture;
pub mod screen;
pub mod sheet;
pub mod view;
pub mod viewer;
