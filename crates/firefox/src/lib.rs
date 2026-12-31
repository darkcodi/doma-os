//! What somebody has chosen in Firefox, as Doma's profile has it. No files, no clock and no Firefox: `crates/firefox-files` reads and writes what
//! Firefox has, and `services/profile-service/src/firefox` brings the two together.
//!
//! Everything is a flat [set](Settings) of a [`Key`] and a [`Value`]. **A key that isn't there means: as Firefox comes with Doma.** There are four
//! sets: what `firefox.toml` says, what the owner has agreed to, what Firefox had at the last look, and what it has now. Only what the owner
//! has agreed to ever gets into Firefox. Bookmarks are a [`Tree`] and have a file of their own.
//!
//! | Question | Who answers it |
//! | --- | --- |
//! | What is it called? | [`Key`], [`Part`] |
//! | What can it be? | [`Value`], [`check()`] |
//! | Which preferences does Doma take along, and what goes with them? | [`list`] |
//! | Are two sets the same? | [`changes()`], and [`steps`] for bookmarks. Never `==` |
//! | What does the file say, and what will it say? | [`read`], [`write()`], [`read_bookmarks`], [`write_bookmarks`] |
//! | Does the owner want this at all? | [`Switch`], [`turn`] |
//! | Has the owner to be asked? | [`opens()`], [`openings`] |
//! | What does a person read? | [`words`] |
//! | What does Doma remember, and what does one look decide? | [`look`] |
//! | How much is too much? | [`limits`] |

pub mod bookmarks;
mod bookmarks_file;
mod check;
mod file;
mod key;
pub mod limits;
pub mod list;
pub mod look;
mod merge;
mod opens;
mod value;
pub mod words;

pub use bookmarks::{Folder, Item, Keyword, Mark, Root, Steps, Tree, steps};
pub use bookmarks_file::{
    BOOKMARKS, ReadBookmarks, read as read_bookmarks, write as write_bookmarks,
};
pub use check::{COLORS, ICONS, Why, address, check, extension_id, is_uuid, no_key, origin};
pub use file::{
    Broken, Note, Read, SETTINGS, Switch, is_blank, is_silent, key_of, read, take, turn, write,
};
pub use key::{DOMA_KEYS, DOMA_KEYS_BUTTON, Key, NoKey, Part, Permission, Row};
pub use merge::{merge as merge_bookmarks, with_dates};
pub use opens::{Opening, many_bookmarks_are_gone, much_is_gone, openings, opens};
pub use value::{
    Changes, Container, DEFAULT_THEME, Does, Engine, Extension, ExtensionKind, Handler, Known,
    OPENED_BY_FIREFOX, OwnEngine, Rule, Settings, USUAL_CONTAINERS, Unknown, Value, apply, changes,
    containers_in_order, tidy,
};
