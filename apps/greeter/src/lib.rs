//! The greeter, in parts that can be tested without a compositor.
//!
//! | Module | What it does |
//! | --- | --- |
//! | [`greeter`] | Everything between the first key and the session that starts |
//! | [`greetd`] | Talks to the login service, which checks the password and starts the session |
//! | [`app`] | Carries out what [`greeter`] decides, and shows it |
//! | [`power`] | Restart and shut down |
//!
//! The card with the password and everything around it are those of the lock screen, [`doma_lock::card`] and
//! [`doma_lock::cover`].

pub mod app;
pub mod greetd;
pub mod greeter;
pub mod light;
pub mod power;
