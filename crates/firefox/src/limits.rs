//! How much of everything is still read. Somebody else can have written these files: a website, an extension, or the owner of another
//! repository. **What is over a limit is [unknown](crate::Unknown) and never cut off.**

/// `firefox.toml`, in bytes.
pub const SETTINGS_FILE: usize = 1 << 20;
/// `firefox-bookmarks.toml`, in bytes. `crates/snapshot` refuses a larger one.
pub const BOOKMARKS_FILE: usize = 4 << 20;
/// Each JSON file of Firefox, and what a `mozlz4` says that it unpacks to.
pub const JSON: usize = 8 << 20;
/// `permissions.sqlite` and `content-prefs.sqlite`, each with what is beside it.
pub const SMALL_DATABASE: usize = 32 << 20;
/// Entries in one [part](crate::Part).
pub const ENTRIES: usize = 2000;
pub const BOOKMARKS: usize = 23_000;
/// So deep folders can lie in each other.
pub const DEPTH: usize = 100;
/// Of a bookmark or a folder, in units of UTF-16. Firefox cuts it there, too.
pub const TITLE: usize = 4096;
pub const ADDRESS: usize = 2048;
/// Of an extension, an engine, a container, a keyword.
pub const NAME: usize = 200;
/// Of buttons in one row, and of shortcuts of one extension.
pub const LIST: usize = 200;
