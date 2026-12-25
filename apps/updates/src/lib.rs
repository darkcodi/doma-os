//! Updates: security fixes and tested new versions.
//!
//! [`model`] decides everything and draws nothing. [`UpdatesApp`] puts it on the screen.

mod app;
pub mod model;
mod view;

pub use app::{APP, Desktop, Msg, Outside, UpdatesApp};
