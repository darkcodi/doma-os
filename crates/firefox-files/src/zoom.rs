//! The default zoom: one row of `content-prefs.sqlite`, `user_version` 6. **The rows of single websites say where somebody has been,** so nobody
//! gets to see them, and they stay as they are.
//!
//! What this has to do:
//!
//! - **Read:** `value` in `prefs` where `groupID` is NULL and the setting is `browser.content.full-zoom`, from the file and its `-wal`. 1.25 is
//!   [125](doma_firefox::Key::Zoom), and no row is 100.
//! - **Write:** the file anew, and only if its `-wal` is empty. A `-wal` that stays behind wins over the new file.
//!
//! Recipe: `9-prove-small-files.md`, "The two databases" and "Normalization" 9.

use crate::{Trouble, Wish};
use doma_firefox::{Known, Part};

pub fn read(_file: Option<&[u8]>, _log: Option<&[u8]>) -> Known {
    Known::unknown(Part::Zoom)
}

pub fn write(_file: Option<&[u8]>, _log: Option<&[u8]>, _wish: &Wish) -> Result<Vec<u8>, Trouble> {
    Err(Trouble::UnknownForm)
}
