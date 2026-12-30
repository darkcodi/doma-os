//! What the owner should look at: weak passwords, the same one twice, leaked ones, and tokens that end soon. Package 9.

use crate::core::{Here, Open};
use doma_keys::{Hint, Id, Refusal, Reply, Request};
use jiff::Timestamp;

/// For **To look at**, without those that the owner has ignored. `core.rs` adds what it knows itself, such as that the words are missing.
/// **Nobody has written it yet.**
pub fn hints(_open: &Open, _now: Timestamp) -> Vec<Hint> {
    Vec::new()
}

/// Answers `LeakQuestions`, `Leaked`, `Import` and `Export`.
pub fn more(_open: &mut Open, _request: Request) -> Result<Reply, Refusal> {
    Err(Refusal::NotKnown)
}

/// Something about this entry is different, so what the owner has ignored about it counts again.
pub fn is_different(here: &mut Here, id: &Id) {
    here.ignored.retain(|hint| hint.id.as_ref() != Some(id));
}
