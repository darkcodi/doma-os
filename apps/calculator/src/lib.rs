//! Calculator: the one of Windows 2000 in its standard view.
//!
//! [`model`] calculates and draws nothing, [`keys`] says which key of the keyboard is which button, and [`CalculatorApp`] puts
//! it on the screen.

mod app;
pub mod keys;
pub mod model;
mod view;

pub use app::{APP, CalculatorApp, Msg};
pub use view::{MAIN, id_of};
