//! Control Panel. In the code, on the bus and in addresses it is called `settings`, as it was for people before.
//!
//! [`app`] has its windows, with Doma's toolkit. [`panel`] is what is in the first one: the groups of icons, and where
//! one is. Each of the [`pages`] is a [`page::Page`] with a window of its own. [`frame`] holds the pages that are open, and all
//! of them share the profile through the [`desk::Desk`]. What everything looks like is in [`view`].

pub mod app;
pub mod bus;
pub mod chooser;
pub mod desk;
pub mod disk;
pub mod faces;
pub mod folders;
pub mod frame;
pub mod gallery;
pub mod keys;
pub mod page;
pub mod pages;
pub mod panel;
pub mod places;
pub mod program;
pub mod service;
#[cfg(test)]
pub mod testing;
pub mod view;
pub mod words;
