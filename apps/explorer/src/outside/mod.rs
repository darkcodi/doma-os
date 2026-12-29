//! Carries out what the model asks for: on the disk ([`Hands`]) and by asking other programs ([`bus`]).

pub mod apps;
pub mod bus;
mod downloads;
mod hands;
pub mod send;
mod versions;

pub use hands::{Hands, Work};
