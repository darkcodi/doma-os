//! What the pages look like, after `design/`. Reads the models and decides nothing.

pub mod answers;
pub mod app;
pub mod appearance;
pub mod chooser;
pub mod default_apps;
#[cfg(test)]
mod default_apps_tests;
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
pub mod permissions;
#[cfg(test)]
mod permissions_tests;
pub mod power;
#[cfg(test)]
mod power_tests;
pub mod program;
#[cfg(test)]
mod program_tests;
pub mod protected;
#[cfg(test)]
mod protected_tests;
pub mod recovery;
pub mod region;
pub mod saver;
pub mod security;
#[cfg(test)]
mod security_tests;
pub mod shortcuts;
pub mod sound;
pub mod sound_events;
#[cfg(test)]
mod sound_tests;
pub mod starts;
#[cfg(test)]
mod starts_tests;
pub mod storage;
pub mod tailscale;
#[cfg(test)]
pub(crate) mod tests;
pub mod time;
pub mod tray_icons;
#[cfg(test)]
mod tray_icons_tests;
pub mod users;
pub mod users_photo;
#[cfg(test)]
mod users_tests;
