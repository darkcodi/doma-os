//! Minesweeper, as in Windows 2000.
//!
//! [`game`] has the rules and [`levels`] the sizes and the best times. Both draw nothing. [`Minesweeper`] is the app, `view`
//! says what its windows show, `board` draws the fields and hears the mouse and the keyboard, and `panel` has the counters and
//! the face above them.

mod app;
mod board;
pub mod game;
pub mod levels;
mod panel;
mod view;

pub use app::{APP, Minesweeper, Msg};
pub use view::{BEST, BOARD, CUSTOM, FACE, LEFT, MAIN, NAME, SECONDS, field_id};
