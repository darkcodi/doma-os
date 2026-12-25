//! Software: find, try, install and remove apps.
//!
//! [`model`] decides everything and draws nothing. It says what it wants as [`model::Effect`]s, and hears back through
//! [`model::Model::told`] and [`model::Model::found`], in whatever order the answers arrive. [`service`] carries out what
//! concerns Doma's services, over D-Bus, and [`work`] follows a change until it is part of the running system. Updates
//! uses both, too. [`shelf`] is what the model needs of the catalog.

#[doc(hidden)]
pub mod fake;
pub mod model;
pub mod service;
pub mod shelf;
pub mod words;
pub mod work;
