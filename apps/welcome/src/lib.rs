//! What the welcome window knows and decides, without a window.
//!
//! | Module | What it does |
//! | --- | --- |
//! | [`welcome`] | The two choices, the name of the computer and what comes of them |
//! | [`naming`] | Whether this computer has a name already, and one to suggest |
//! | [`service`] | Asks the profile service and the session manager over the bus |

pub mod naming;
pub mod service;
pub mod welcome;
