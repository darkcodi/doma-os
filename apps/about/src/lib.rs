//! About Doma: which build and which profile are running, and the way to somebody else's desktop: open it, try it, save
//! it, make it your own (docs/SHARING.md).
//!
//! [`model`] holds all the logic and draws nothing. What it asks and how the answers travel is shared with Share, in
//! `doma_share`.

pub mod app;
pub mod fold;
pub mod keys;
pub mod machine;
pub mod model;
pub mod picture;
pub mod screen;
pub mod view;
pub mod viewer;
