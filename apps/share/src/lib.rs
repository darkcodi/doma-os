//! Share: a review of everything that goes along, and then exactly that (docs/SHARING.md, "Share").
//!
//! [`model`] holds all the logic and draws nothing. It asks for what it needs as plain data ([`ask`]), and never waits
//! for an answer. [`service`] carries the questions to Doma's profile service. What System Properties needs as well is here,
//! too: asking, following jobs, choosing files and the words for sizes and names.

pub mod app;
pub mod ask;
pub mod chooser;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod fold;
pub mod link;
pub mod model;
pub mod service;
pub mod single;
pub mod ui;
pub mod view;
pub mod words;
