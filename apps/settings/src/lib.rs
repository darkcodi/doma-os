//! Settings, page by page.
//!
//! [`frame`] is the window: the list of pages, and the one that is open. Each page is a [`page::Page`] in [`pages`],
//! and all of them share the profile through the [`desk::Desk`]. None of that draws anything.

pub mod chooser;
pub mod desk;
pub mod disk;
pub mod folders;
pub mod frame;
pub mod keys;
pub mod page;
pub mod pages;
pub mod places;
pub mod service;
#[cfg(test)]
pub mod testing;
pub mod words;
