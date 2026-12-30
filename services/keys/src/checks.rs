//! What the owner should look at: weak passwords, the same one twice, leaked ones, and tokens that end soon. Package 9.

use crate::core::Open;
use doma_keys::{Hint, Refusal, Reply, Request};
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
