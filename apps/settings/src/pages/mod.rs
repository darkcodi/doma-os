//! The pages, in the order of the list.

pub mod appearance;
pub mod computers;
pub mod devices;
pub mod display;
pub mod git;
pub mod keyboard;
pub mod locales;
pub mod mouse;
pub mod power;
pub mod region;
pub mod saver;
pub mod scope;
pub mod services;
pub mod shortcuts;
pub mod sound;
pub mod storage;
pub mod tailscale;
pub mod time;
pub mod users;

use crate::folders::Folders;
use crate::page::AnyPage;

/// The pages below Display Properties, which show the profile and what is on the disk.
pub fn of_the_profile(folders: &Folders) -> Vec<Box<dyn AnyPage>> {
    vec![
        Box::new(shortcuts::Shortcuts::new()),
        Box::new(services::Services::new()),
        Box::new(storage::Storage::new(folders.clone())),
        Box::new(computers::Computers::new()),
        Box::new(git::Git::new(folders.clone())),
        Box::new(region::Region),
    ]
}
