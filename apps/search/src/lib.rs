//! Search: tap `Super` and type, or choose it in the main menu.
//!
//! [`model`] has everything Search knows and decides, and draws nothing. [`app`] is the window. Around them, [`files`]
//! keeps an index of the home folder, [`installed`] follows the installed apps, [`keys`] asks Doma Keys for names, and
//! [`outside`] talks to Doma's services. [`live`] puts these together, and [`fake`] stands in for them.

pub mod app;
pub mod apps;
mod controls;
pub mod fake;
pub mod files;
pub mod ids;
pub mod installed;
pub mod keys;
pub mod learn;
pub mod live;
pub mod model;
pub mod outside;
pub mod pictures;
pub mod rank;
pub mod sum;
