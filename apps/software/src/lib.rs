//! Software: find, try, install and remove apps.
//!
//! [`model`] decides everything and draws nothing. It says what it wants as [`model::Effect`]s, and hears back through
//! [`model::Model::told`] and [`model::Model::found`], in whatever order the answers arrive. [`service`] carries out what
//! concerns Doma's services, over D-Bus, and [`work`] follows a change until it is part of the running system. Updates
//! uses both, too. [`shelf`] is what the model needs of the catalog. [`Software`] puts it on the screen.

mod app;
#[doc(hidden)]
pub mod fake;
pub mod model;
#[doc(hidden)]
pub mod parts;
mod pictures;
pub mod service;
mod settings;
pub mod shelf;
mod view;
pub mod words;
pub mod work;

pub use app::{APP, Desktop, Msg, Outside, Software};
