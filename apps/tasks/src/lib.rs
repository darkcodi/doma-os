//! **Task Manager**: which windows are open, what runs, and what it uses. It ends what doesn't end by itself.
//!
//! `doma_processes` reads the numbers and ends programs. Here is when to look ([`app`]), what outside of the window it needs
//! ([`outside`]), and the sentences about it ([`words`]). While nobody can see the window, it reads nothing.

pub mod app;
mod history;
pub mod outside;
pub mod problems;
mod sheet;
pub mod startup;
mod view;
pub mod words;
