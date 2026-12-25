//! `doma dev`: from a failing case to a verified commit (docs/DEVELOPMENT.md).
//!
//! | Step | Method |
//! | --- | --- |
//! | Open a task in a worktree of its own | [`Engine::start`] |
//! | Find the source, profile key and case of a control | [`Engine::inspect`] |
//! | Run the case again after every edit | [`Engine::watch`] |
//! | Test exactly the selected changes | [`Engine::check`] |
//! | Commit exactly what passed | [`Engine::commit`] |
//! | Test several branches together before they are merged | [`Engine::combine`] |
//! | Run a failure from somebody else again | [`Engine::replay`] |
//!
//! Two sides never mix. Everything that comes from a task, such as its code, its tests and its build, runs in a
//! sandbox. Git's own files are only touched from the outside, by this crate.

mod changes;
mod check;
mod combine;
mod commit;
mod desk;
mod engine;
mod error;
mod git;
mod inspect;
mod map;
mod packages;
mod places;
mod plan;
mod process;
mod replay;
mod result;
mod sandbox;
mod shell;
mod slots;
mod surroundings;
mod task;
mod watch;

pub use changes::Selection;
pub use check::{CheckOptions, Identity};
pub use combine::{Combined, Merged};
pub use commit::Committed;
pub use engine::{Engine, Programs, Progress, Report};
pub use error::{Error, Result};
pub use inspect::{Control, Inspected, NewCase};
pub use map::{MAP, Map};
pub use packages::{Package, Packages};
pub use places::Places;
pub use plan::Plan;
pub use process::Cancel;
pub use replay::Replayed;
pub use result::{CaseResult, Failure, RunResult, Tests, Times};
pub use shell::{Client, Request, ShellOptions, connect};
pub use slots::{Slots, slot_program};
pub use task::{Prerequisite, StartOptions, Started, Status, Task};
pub use watch::{Frame, Inside, Runner, Shown, State, WatchEvent, Work};

use sha2::{Digest, Sha256};

/// Of several parts, with their lengths, so that nothing can move from one to the next.
pub(crate) fn hash(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hex::encode(hasher.finalize())
}
