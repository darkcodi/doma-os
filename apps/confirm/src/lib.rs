//! Asks for a click when a program from outside Doma wants to change the system (docs/SECURITY.md, "No passwords after
//! sign-in"). It keeps the owner informed. It isn't a barrier.

pub mod app;
pub mod bus;
pub mod prompts;
