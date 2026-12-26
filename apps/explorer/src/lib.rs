//! Explorer: folders in one window, everyday work with files, and what survives a restart (docs/DESIGN.md, "Explorer").
//!
//! Three layers, from the inside out:
//!
//! - [`disk`] does the work on real files: reading, copying, moving, the Trash. It never loses one, and has no opinion on
//!   how that looks.
//! - [`model`] knows every window, what is in it and what every click means. It draws nothing and waits for nothing: what
//!   takes time leaves it as an [`Ask`](model::Ask) and comes back as [`News`](model::News), in any order, or never.
//! - [`view`] draws the model with Doma's toolkit.
//!
//! [`outside`] connects the first two with each other, with the profile service and with the folder helper.

pub mod disk;
pub mod home;
pub mod kinds;
pub mod model;
pub mod outside;
pub mod rules;
pub mod view;
pub mod words;
