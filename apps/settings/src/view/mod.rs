//! What the pages look like, after `design/`. Reads the models and decides nothing.

pub mod appearance;
pub mod chooser;
pub mod computers;
pub mod git;
pub mod keyboard;
#[cfg(test)]
mod keyboard_tests;
mod monitor;
pub mod mouse;
pub mod panel;
#[cfg(test)]
mod panel_tests;
pub mod parts;
pub mod power;
#[cfg(test)]
mod power_tests;
pub mod region;
pub mod saver;
pub mod services;
pub mod shortcuts;
pub mod sound;
pub mod sound_events;
#[cfg(test)]
mod sound_tests;
pub mod storage;
pub mod tailscale;
#[cfg(test)]
pub(crate) mod tests;
pub mod time;
pub mod users;
pub mod users_photo;
#[cfg(test)]
mod users_tests;
