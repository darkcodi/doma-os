//! The installer's window: seven steps from a drive to a computer that starts Doma (docs/INSTALLER.md).
//!
//! | Part | What it does |
//! | --- | --- |
//! | [`engine`] | What the window asks of the system. `crates/installer` does the work behind it |
//! | [`model`] | Every rule and every state, with no drawing, no threads and no disk |
//! | [`view`] | Draws the model, and passes on what the owner does |
//! | [`words`] | The sentences on screen |
//! | [`ids`] | The name of every control |
//! | [`remote`], [`real`] | The engine in a process with all rights, and the way to `crates/installer` |
//! | [`run`] | Runs the requests beside the window |
//! | [`fake`] | A computer that exists only in memory, for tests and virtual screens |
//!
//! The model never waits. It hands out work as [`model::Do`] and hears back through [`model::Model::hear`], whenever that
//! may be. An answer to a question that is no longer open is ignored.
//!
//! **Until step 5, no disk has changed.** The one request that writes is [`engine::Order`], and nothing outside
//! [`model`] can make one. The model makes it in one place: when the owner has answered **Erase and install** for a disk
//! that was named in the question.

pub mod drive;
pub mod engine;
pub mod fake;
pub mod ids;
pub mod model;
pub mod networks;
pub mod real;
pub mod remote;
pub mod run;
pub mod typing;
pub mod view;
pub mod words;
