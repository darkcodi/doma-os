//! Search engines: `search.json.mozlz4`, version 14. It is `mozLz40\0`, the size in four bytes, and one block of LZ4. One with only literals is
//! valid, too, so nothing here has to pack.
//!
//! What this has to do:
//!
//! - **Read:** only engines of Firefox (`_isConfigEngine`) and those that somebody has added by hand (`_loadPath` is `[user]`). The default is
//!   absent if it is missing, empty or like `appDefaultEngineId`. The order counts only with `useSavedOrder`.
//! - **Write:** change what is there. The default only if Firefox brings that engine, and then without a checksum. For one of the person,
//!   `defaultEngineId` and `defaultEngineIdHash` stay as they are, and the wish goes into [`WrittenEngines::left`]. **Doma doesn't write
//!   Mozilla's sentence.** Never an empty list of engines, never one with a name that is there, never all hidden.
//!
//! Recipe: `9-prove-small-files.md`, "search.json.mozlz4" and "Normalization" 8. The fields: `6-extensions-search.md`.

use crate::{Trouble, Wish};
use doma_firefox::{Key, Known, Part};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundEngines {
    pub known: Known,
    /// The IDs of those that this Firefox brings.
    pub engines: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WrittenEngines {
    pub file: Vec<u8>,
    /// Only a click in Firefox can do these, or this Firefox doesn't have the engine.
    pub left: BTreeSet<Key>,
}

pub fn read(_file: Option<&[u8]>) -> FoundEngines {
    FoundEngines {
        known: Known::unknown(Part::Search),
        engines: BTreeSet::new(),
    }
}

pub fn write(_file: Option<&[u8]>, _wish: &Wish) -> Result<WrittenEngines, Trouble> {
    Err(Trouble::UnknownForm)
}

/// What is in a `mozlz4`. It says its own size, and that is looked at first.
pub fn unpack(_file: &[u8]) -> Result<Vec<u8>, Trouble> {
    Err(Trouble::UnknownForm)
}
