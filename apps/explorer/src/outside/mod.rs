//! Carries out what the model asks for: on the disk ([`Hands`]) and by asking other programs ([`bus`]).

pub mod apps;
pub mod bus;
mod hands;

pub use hands::{Hands, Work};
