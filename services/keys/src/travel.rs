//! The set of files for the repository, the other computers, and the 24 words, on top of `doma-vault`. Package 7.

use crate::core::Open;
use doma_keys::{Hint, Refusal, Reply, Request, Travel, Why};
use doma_vault::Access;

/// Answers `Exchange`, `Sent`, `Stays`, `Computers`, `Words`, `AskToEnter`, `LetIn`, `SendAway`, `RemoveComputer`, `GitKey`, `OnlyIReadIt` and
/// `BringCopy`. `core.rs` tells everybody afterwards what has changed. **Nobody has written it yet.**
pub fn more(_open: &mut Open, _request: Request) -> Result<Reply, Refusal> {
    Err(Refusal::NotKnown)
}

/// How far the entries of this computer have come. Package 7 finds out more.
pub fn status(open: &Open) -> Travel {
    match open.vault.access() {
        Ok(Access::Allowed { .. }) => Travel::OnlyHere {
            why: Why::NoRepository,
        },
        _ => Travel::NoWords,
    }
}

/// It is about to be locked.
pub fn closing(_open: &mut Open) {}

/// For **To look at**.
pub fn hints(_open: &Open) -> Vec<Hint> {
    Vec::new()
}
