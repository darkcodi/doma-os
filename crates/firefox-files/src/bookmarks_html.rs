//! Bookmarks into Firefox: the file for its own import, the two lines in `prefs.js`, and whether it has got to the end.
//!
//! What this has to do:
//!
//! - **The file:** the toolbar first, because everybody sees it. The last piece of one folder comes at the very end, in a second part of that
//!   folder: once it is there, everything else is.
//! - **The lines:** `browser.bookmarks.file` and `browser.places.importBookmarksHTML`. Firefox reads the first one byte by byte, so with a path that
//!   isn't ASCII it has to be the name `bookmarks.html` in the folder of the profile, without that line, and only if no such file is there.
//! - **The end:** by the date of "Mobile Bookmarks" and by the last piece. Nothing that is missing counts as deleted before that.
//!
//! Recipe: `9-prove-bookmarks.md`, "The import" and "The rule that holds". What a title looks like afterwards is in `doma_firefox::bookmarks`.

use crate::{Lines, Place};
use doma_firefox::Tree;
use doma_firefox::look::{BookmarksNow, Import};

/// The whole file.
pub fn write(_tree: &Tree) -> Vec<u8> {
    Vec::new()
}

/// The lines that make Firefox read it at its next start. Without `is_wanted`, those that take them out again.
pub fn lines(_place: &Place, _is_wanted: bool) -> Lines {
    Lines::new()
}

/// How far Firefox has come with an import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// It has erased nothing. Compare as if there had been no import.
    NotBegun,
    /// It was closed in the middle. **Nothing that is missing was deleted by a person.** It has to be written again, with what is new in Firefox.
    Unfinished,
    /// All of it is there. What differs from [`Import::tree`] now is a click.
    Whole,
}

pub fn progress(_now: &BookmarksNow, _import: &Import) -> Progress {
    Progress::NotBegun
}
