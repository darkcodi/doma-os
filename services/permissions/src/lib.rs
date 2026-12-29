//! The permission service, `os.doma.Permissions1`: keeps what each app may do, and has the owner asked. The rules themselves are in
//! `crates/permissions`. See `docs/APP_ISOLATION.md`.
//!
//! | File | What it does |
//! | --- | --- |
//! | `bus.rs` | The methods, and who may call which |
//! | `caller.rs` | Which program of Doma a caller is |
//! | `service.rs` | Runs of apps, first starts, changes |
//! | `line.rs` | The questions, one after the other |
//! | `sight.rs` | Which apps somebody can see |
//! | `store.rs` | The answers on the disk |
//! | `before.rs` | Which apps were there before there was isolation |
//! | `runs.rs` | What the next service has to know if this one ends while apps run |
//! | `balloon.rs` | An app has failed because of an old no |
//!
//! **When it runs.** The bus starts it when somebody asks something. As long as an isolated app runs it stays, because the run hangs on
//! the app's connection. After the last one it ends itself, so on a desktop without isolated apps it takes no memory. While it waits,
//! nothing wakes it up: it looks at the desktop only while a question waits, and its only timer at rest is the one after which it ends.

pub mod balloon;
pub mod before;
pub mod bus;
pub mod caller;
pub mod line;
pub mod places;
pub mod runs;
pub mod service;
pub mod sight;
pub mod store;
