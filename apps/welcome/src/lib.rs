//! The welcome window, in parts that can be tested without a compositor.
//!
//! | Module | What it does |
//! | --- | --- |
//! | [`welcome`] | The two choices, the name of the computer and what comes of them |
//! | [`app`] | Carries out what [`welcome`] decides, and shows it |
//! | [`naming`] | Whether this computer has a name already, and one to suggest |
//! | [`service`] | Asks the profile service and the session manager over the bus |

pub mod app;
pub mod naming;
pub mod service;
pub mod welcome;
