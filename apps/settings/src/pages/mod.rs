//! The pages, in the order of the list.

pub mod appearance;
pub mod computers;
pub mod devices;
pub mod git;
pub mod scope;
pub mod services;
pub mod shortcuts;
pub mod storage;
pub mod tailscale;
pub mod time;

use crate::folders::Folders;
use crate::page::AnyPage;
use std::sync::Arc;

/// The pages below Displays, which show the profile and what is on the disk.
pub fn of_the_profile(
    folders: &Folders,
    gallery: Arc<dyn appearance::Gallery>,
) -> Vec<Box<dyn AnyPage>> {
    vec![
        Box::new(appearance::Appearance::new(folders.clone(), gallery)),
        Box::new(shortcuts::Shortcuts::new()),
        Box::new(services::Services::new()),
        Box::new(storage::Storage::new(folders.clone())),
        Box::new(computers::Computers::new()),
        Box::new(git::Git::new(folders.clone())),
    ]
}
