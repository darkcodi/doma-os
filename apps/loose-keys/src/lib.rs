//! **Keys in your files**: which keys lie around in the owner's files, and what becomes of them.
//!
//! `crates/loose-keys` finds them, keeps the list and moves them. Here are the window ([`view`]), what is chosen in it ([`app`]), and
//! what it asks others to do ([`outside`]).

pub mod app;
pub mod outside;
pub mod view;
