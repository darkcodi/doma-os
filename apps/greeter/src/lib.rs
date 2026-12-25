//! What the greeter knows and decides, without a window.
//!
//! | Module | What it does |
//! | --- | --- |
//! | [`greeter`] | Everything between the first key and the session that starts |
//! | [`greetd`] | Talks to the login service, which checks the password and starts the session |
//!
//! The card with the password is the one of the lock screen, [`doma_lock::card`].

pub mod greetd;
pub mod greeter;
