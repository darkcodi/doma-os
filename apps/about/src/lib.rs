//! System Properties: what this computer is, which build and which profile are running, another Doma build, and the way back to
//! everything from the owner's repository (docs/INSTALLER.md, "On a computer that has Doma already").
//!
//! [`model`] holds all the logic and draws nothing. It asks for what it needs as plain data ([`ask`]), and never waits for an
//! answer. [`service`] carries the questions to Doma's profile service, except for those about versions of Doma itself, which
//! [`offers`] has. Event Viewer uses [`chooser`] and [`ui`] as well.

pub mod app;
pub mod ask;
pub mod chooser;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod fold;
pub mod link;
pub mod machine;
pub mod model;
pub mod offers;
pub mod service;
pub mod sheet;
pub mod single;
pub mod ui;
pub mod view;
pub mod words;
