//! Solitaire, as in Windows 2000.
//!
//! [`game`] has the rules and [`cards`] the cards. Both draw nothing. `faces` draws the cards, from the drawings in `assets` and
//! the shapes in it, and `places` says where each one lies. `felt` is the table: it hears the mouse and the keyboard, and lets
//! the cards jump after a win, as `party` says. [`Solitaire`] is the app, and `view` says what its windows show.

mod app;
pub mod cards;
mod cursor;
mod faces;
mod felt;
pub mod game;
mod party;
mod places;
mod view;

pub use app::{APP, Msg, Solitaire};
pub use faces::Back;
pub use view::{AGAIN, DECK, MAIN, OPTIONS, TABLE, back_id, card_id, closed_id, ids, pile_id};
