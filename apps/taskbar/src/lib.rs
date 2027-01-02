//! The menu, running apps, the tray and the clock.
//!
//! [`model`] knows and decides, and nothing in it draws, waits or talks to anyone. [`engine`] talks to everybody outside,
//! [`sni`] to the tray icons of third-party apps. [`app`] puts them together with the window, and [`view`] says how it looks.

pub mod app;
pub mod controls;
mod drawn;
pub mod engine;
pub mod follow;
pub mod installed;
pub mod model;
pub mod open_with;
pub mod pictures;
pub mod program;
pub mod sni;
pub mod tray_icons;
pub mod view;
