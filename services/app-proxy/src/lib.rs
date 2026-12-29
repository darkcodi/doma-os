//! The app proxy: third-party apps connect to it, and it connects to the compositor for them. When the compositor is
//! replaced, their connections stay, and [`app::App`] makes their windows again on the next one.
//!
//! It talks to nobody but those apps and the compositor.

pub mod app;
pub mod door;
mod events;
pub mod link;
mod loss;
pub mod model;
pub mod protocol;
pub mod proxy;
mod rebuild;
mod requests;
pub mod wire;
