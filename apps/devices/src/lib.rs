//! **Device Manager**: what is built into this computer and plugged into it, which drivers it has, and what is wrong.
//!
//! `doma_hardware::devices` finds all of that out. Here are the sentences about it ([`words`]), when to look again
//! ([`outside`]), and the windows.

pub mod app;
pub mod outside;
mod sheet;
mod view;
pub mod words;
