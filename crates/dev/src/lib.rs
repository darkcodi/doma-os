//! `doma dev`: from a failing case to a verified commit (docs/DEVELOPMENT.md).
//!
//! | Step | Method |
//! | --- | --- |
//!
//! Two sides never mix. Everything that comes from a task, such as its code, its tests and its build, runs in a
//! sandbox. Git's own files are only touched from the outside, by this crate.

mod changes;
mod error;
mod git;
mod map;
mod packages;
mod places;
mod plan;
mod process;
mod result;
mod sandbox;
mod slots;

pub use changes::Selection;
pub use error::{Error, Result};
pub use map::{MAP, Map};
pub use packages::{Package, Packages};
pub use places::Places;
pub use plan::Plan;
pub use process::Cancel;
pub use result::{CaseResult, Failure, RunResult, Tests, Times};
pub use slots::{Slots, slot_program};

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
