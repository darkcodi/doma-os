//! What the windows with the answers about apps share: **App Permissions** and the properties of an app in Control Panel, and the tab
//! **Apps** of a folder in Explorer. See `docs/APP_ISOLATION.md`.
//!
//! [`service`] is the way to `doma-permission-service`, which keeps the answers. [`Draft`] is an app with what somebody has changed in
//! a window and not applied yet. [`words`] says all of it in the words of the approved windows, and [`rules`] knows which answer counts
//! for a folder. The windows themselves are in the apps.

mod draft;
#[cfg(feature = "fake")]
pub mod fake;
pub mod rules;
pub mod service;
pub mod words;

pub use draft::{Draft, apply};
pub use service::{Answer, Bus, Permissions, Problem, Tell};
