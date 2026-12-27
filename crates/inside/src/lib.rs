//! What tests have inside of their virtual machines (`nix/tests`): a folder with one of everything, and a way to compare
//! folders. `crates/machines` is the other half and stays outside.

mod fill;
mod look;

pub use fill::fill;
pub use look::{Entry, Look, look, short};
