//! The set of files for the repository, the other computers, and the 24 words, on top of `doma-vault`. Package 7.

use crate::core::Open;
use doma_keys::{Refusal, Reply, Request};

/// Answers `Exchange`, `Sent`, `Stays`, `Computers`, `Words`, `AskToEnter`, `LetIn`, `SendAway`, `RemoveComputer`, `GitKey`, `OnlyIReadIt` and
/// `BringCopy`. `core.rs` tells everybody afterwards what has changed. **Nobody has written it yet.**
pub fn more(_open: &mut Open, _request: Request) -> Result<Reply, Refusal> {
    Err(Refusal::NotKnown)
}
