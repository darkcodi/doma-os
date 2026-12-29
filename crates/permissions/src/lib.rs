//! What an app may do: the answers of the owner, and the rules for them. See `docs/APP_ISOLATION.md`.
//!
//! Three programs share this. `doma-permission-service` keeps the answers and is the only one that writes them. `doma-room` runs an
//! app and looks here before it lets anything through. `doma-ask` and the windows with the answers show them.
//!
//! Everything that travels between them is JSON of the types in here. Whoever reads it ignores what it doesn't know, so that an older
//! and a newer program understand each other: only add fields, with a default, and never rename one.
//!
//! | Question | Who answers it |
//! | --- | --- |
//! | May it? | [`App::verdict`] |
//! | What comes of a click? | [`App::answered`] |
//! | What comes of a change in a window? | [`App::apply`], and [`App::needs_restart`] |
//! | Is this address at home? | [`place`] |
//! | How is a path written? | [`written`] |
//! | Which copy of the answers counts? | [`files`] |

mod address;
mod answers;
mod changes;
pub mod files;
mod gate;
mod kept;
mod path;
mod patience;
mod questions;
mod refusals;
mod rules;
mod site;
mod types;

pub use address::{Pattern, Place, at_home_by_name, canonical, place};
pub use files::{escaped, is_app};
pub use gate::{Asking, Gate};
pub use kept::{Kept, Lines, is_known, plain};
pub use path::{folder_around, written};
pub use patience::Patience;
pub use questions::{Answer, FirstStart, Question, Request, Start, Started, Verdict};
pub use refusals::Refusal;
pub use site::site;
pub use types::{
    Address, App, Change, Everywhere, FileRule, From, Kind, Level, May, Program, Source,
};
