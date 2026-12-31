//! What websites may do: `permissions.sqlite`, `user_version` 13.
//!
//! What this has to do:
//!
//! - **Read:** only the [kinds](doma_firefox::Permission) that Firefox's settings have a list for, only `expireType` 0, only origins without `^`.
//!   Unknown if there is a journal that isn't empty, and while Firefox clears "site settings" at its end: then it deletes them itself, and that
//!   isn't what a person did.
//! - **Write:** the file anew, with all other rows as they are and one row for each site and kind. `modificationTime` is the time of the
//!   [wish](Wish::now).
//!
//! Recipe: `9-prove-small-files.md`, "The two databases" and "Normalization" 9. The journal: `9-prove-running.md`, "permissions.sqlite".

use crate::prefs::Prefs;
use crate::{Trouble, Wish};
use doma_firefox::{Known, Part};

pub fn read(_file: Option<&[u8]>, _journal: Option<&[u8]>, _prefs: &Prefs) -> Known {
    Known::unknown(Part::Sites)
}

pub fn write(
    _file: Option<&[u8]>,
    _journal: Option<&[u8]>,
    _prefs: &Prefs,
    _wish: &Wish,
) -> Result<Vec<u8>, Trouble> {
    Err(Trouble::UnknownForm)
}
