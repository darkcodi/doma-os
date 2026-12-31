//! Doma's own notifications.
//!
//! Apps send them through the [standard interface](https://specifications.freedesktop.org/notification-spec/latest/). They show
//! beside the taskbar for a few seconds. What nobody answers waits in a list, which the taskbar shows.
//!
//! [`model`] decides, and nothing in it draws, waits or talks to anyone. [`service`] talks to the bus, and [`desk`]
//! puts the two together. [`app`] has the windows.

pub mod app;
pub mod desk;
pub mod markup;
pub mod model;
pub mod picture;
pub mod refused;
pub mod service;
pub mod starts;
mod view;
