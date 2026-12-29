//! What an app may do: the answers of the owner, and the rules for them. See `docs/APP_ISOLATION.md`.
//!
//! Three programs share this. `doma-permission-service` keeps the answers and is the only one that writes them. `doma-room` runs an
//! app and looks here before it lets anything through. `doma-ask` and the windows with the answers show them.
//!
//! Everything that travels between them is JSON of the types in here. Whoever reads it ignores what it doesn't know, so that an older
//! and a newer program understand each other: only add fields, with a default, and never rename one.

mod gate;
mod questions;
mod site;
mod types;

pub use gate::{Asking, Gate};
pub use questions::{Answer, FirstStart, Question, Request, Start, Started, Verdict};
pub use site::site;
pub use types::{
    Address, App, Change, Everywhere, FileRule, From, Kind, Level, May, Program, Source,
};
