//! Settings, page by page.
//!
//! [`frame`] is the window: the list of pages, and the one that is open. Each page is a [`page::Page`] in [`pages`],
//! and all of them share the profile through the [`desk::Desk`]. [`app`] shows them with Doma's toolkit, and [`view`]
//! has what the pages look like.

pub mod app;
pub mod bus;
pub mod chooser;
pub mod desk;
pub mod disk;
pub mod folders;
pub mod frame;
pub mod gallery;
pub mod keys;
pub mod page;
pub mod pages;
pub mod places;
pub mod service;
#[cfg(test)]
pub mod testing;
pub mod view;
pub mod words;
