//! Bookmarks out of `places.sqlite`, `user_version` 86 and 89, at any time. Doma never writes into it: the history is in there, too.
//!
//! What this has to do:
//!
//! - The tree below the three folders, with tags, keywords and the second in which each was added, [tidy](doma_firefox::Tree::tidy). Not deeper
//!   than [`DEPTH`](doma_firefox::limits::DEPTH) and not more than [`BOOKMARKS`](doma_firefox::limits::BOOKMARKS).
//! - When the database was made, when "Mobile Bookmarks" has changed, and whether there is anything in it.
//! - Whether an import can carry all of it.
//!
//! Recipe: `9-prove-bookmarks.md`, "Reading while Firefox writes", "The comparison" and "What the file can't carry".

use crate::Trouble;
use crate::prefs::Prefs;
use doma_firefox::look::BookmarksNow;
use std::fs::File;

/// `log`: the `-wal`, if there is one.
pub fn read(_file: &File, _log: Option<&File>, _prefs: &Prefs) -> Result<BookmarksNow, Trouble> {
    Err(Trouble::UnknownForm)
}
