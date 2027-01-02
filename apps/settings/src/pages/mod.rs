//! The pages, in the order of the list.

pub mod app;
pub mod appearance;
pub mod default_apps;
pub mod devices;
pub mod display;
pub mod git;
pub mod keyboard;
pub mod locales;
pub mod mouse;
pub mod permissions;
pub mod power;
pub mod protected;
pub mod region;
pub mod saver;
pub mod security;
pub mod shortcuts;
pub mod sound;
pub mod starts;
pub mod storage;
mod switches;
pub mod tailscale;
pub mod time;
pub mod tray_icons;
pub mod users;

use crate::folders::Folders;
use crate::page::AnyPage;
use std::sync::Arc;

/// The pages below Display Properties, which show the profile and what is on the disk.
pub fn of_the_profile(
    folders: &Folders,
    guard: Arc<dyn security::Allowed>,
) -> Vec<Box<dyn AnyPage>> {
    vec![
        Box::new(shortcuts::Shortcuts::new()),
        Box::new(storage::Storage::new(folders.clone())),
        Box::new(git::Git::new(folders.clone())),
        Box::new(region::Region),
        Box::new(security::Security::new(guard)),
    ]
}
