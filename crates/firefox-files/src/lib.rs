//! The files of a Firefox profile: bytes to what somebody has chosen, and back. `crates/firefox` says what that is, and the profile service opens
//! the files, holds Firefox's lock and puts new ones in their place.
//!
//! **A stranger can have written each byte in them:** a website, an extension, or the owner of another repository. So only [`reader`] looks into
//! them, a program that has given up everything else. Nothing here opens a file by its name or asks for the time.
//!
//! Each format is a module of its own. All of them keep to this:
//!
//! - A file that can't be read, or whose form nobody knows, is [unknown](doma_firefox::Unknown) and never empty.
//! - A reader ends with [`Known::of`], so that there is one form for everything.
//! - A writer changes only what has to change in the file that is there. Fields that nobody here knows stay.
//! - What belongs into `prefs.js` as well comes back as [`Lines`]. Only [`prefs`] writes that file, and it is [put in place
//!   first](Prepared::contents).
//!
//! | Module | Files | Part |
//! | --- | --- | --- |
//! | [`prefs`] | `prefs.js`, `user.js` | the settings page |
//! | [`extensions`] | `extensions.json`, `extension-preferences.json`, `extension-settings.json`, and what addons.mozilla.org says | extensions, theme |
//! | [`search`] | `search.json.mozlz4` | search engines |
//! | [`containers`] | `containers.json` | containers |
//! | [`handlers`] | `handlers.json` | kinds of files and links |
//! | [`toolbar`] | lines of `prefs.js` | the rows of buttons |
//! | [`menu_bar`] | `xulstore.json` | the menu bar |
//! | [`sqlite`] | the form of the three databases | |
//! | [`sites`] | `permissions.sqlite` | what websites may do |
//! | [`zoom`] | `content-prefs.sqlite` | the default zoom |
//! | [`places`] | `places.sqlite` | bookmarks, only reading |
//! | [`downloads`] | `places.sqlite` | where a downloaded file came from, only reading |
//! | [`bookmarks_html`] | the file for Firefox's own import | bookmarks, writing |
//! | [`new_profile`] | everything, for a Firefox that was never open | |
//! | [`profiles_ini`] | `profiles.ini` | which profile it is |
//! | [`whole`] | all of them together | |

pub mod bookmarks_html;
pub mod containers;
mod controls;
pub mod downloads;
pub mod extensions;
pub mod handlers;
mod json;
pub mod menu_bar;
pub mod new_profile;
pub mod places;
mod post;
pub mod prefs;
pub mod profiles_ini;
pub mod reader;
pub mod search;
pub mod sites;
pub mod sqlite;
mod store;
pub mod toolbar;
pub mod whole;
pub mod zoom;

use doma_firefox::look::Plan;
use doma_firefox::{Key, Known, Value, limits};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// A file that belongs to a Firefox profile. In the order in which new ones are put in their place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum File {
    /// First, because it has the marks without which Firefox takes only half of the others.
    Prefs,
    Extensions,
    ExtensionPreferences,
    ExtensionSettings,
    Search,
    Containers,
    Handlers,
    MenuBar,
    Sites,
    Zoom,
    /// What Doma writes for an import of bookmarks.
    Import,
    /// In the folder above, and last of all: Firefox doesn't start if it names a folder that isn't there.
    Profiles,

    // Only for reading.
    /// `user.js`, which wins over each click at each start.
    User,
    /// If it is there and not empty, the database beside it is half a change.
    SitesJournal,
    ZoomLog,
    Bookmarks,
    BookmarksLog,
    /// Which Firefox was open last.
    Compatibility,
    /// Whether it has ended in order.
    Checkpoints,

    // Not from a profile.
    /// What addons.mozilla.org says about an extension.
    Offer,
    /// The extension itself.
    Download,
}

impl File {
    /// What can be in the folder of a profile and is read whole. The bookmarks aren't, because nobody reads all of their file.
    pub const SETTINGS: [File; 14] = [
        File::Prefs,
        File::Extensions,
        File::ExtensionPreferences,
        File::ExtensionSettings,
        File::Search,
        File::Containers,
        File::Handlers,
        File::MenuBar,
        File::Sites,
        File::Zoom,
        File::User,
        File::SitesJournal,
        File::ZoomLog,
        File::Compatibility,
    ];

    /// Its name in the folder of the profile. The last two have none there.
    pub fn name(self) -> &'static str {
        match self {
            File::Prefs => "prefs.js",
            File::Extensions => "extensions.json",
            File::ExtensionPreferences => "extension-preferences.json",
            File::ExtensionSettings => "extension-settings.json",
            File::Search => "search.json.mozlz4",
            File::Containers => "containers.json",
            File::Handlers => "handlers.json",
            File::MenuBar => "xulstore.json",
            File::Sites => "permissions.sqlite",
            File::Zoom => "content-prefs.sqlite",
            File::Import => "doma-bookmarks.html",
            File::Profiles => "profiles.ini",
            File::User => "user.js",
            File::SitesJournal => "permissions.sqlite-journal",
            File::ZoomLog => "content-prefs.sqlite-wal",
            File::Bookmarks => "places.sqlite",
            File::BookmarksLog => "places.sqlite-wal",
            File::Compatibility => "compatibility.ini",
            File::Checkpoints => "sessionCheckpoints.json",
            File::Offer => "offer.json",
            File::Download => "extension.xpi",
        }
    }

    /// More bytes than this are never read.
    pub fn most(self) -> usize {
        match self {
            File::Sites | File::SitesJournal | File::Zoom | File::ZoomLog => limits::SMALL_DATABASE,
            // Only some pages of it.
            File::Bookmarks => usize::MAX,
            File::BookmarksLog | File::Import | File::Download => 64 << 20,
            _ => limits::JSON,
        }
    }
}

/// Files with everything in them. One that isn't in here isn't there, which is something else than empty.
pub type Contents = BTreeMap<File, Vec<u8>>;

/// Lines of `prefs.js` by their name, also such as aren't on the closed list. `None`: no line.
pub type Lines = BTreeMap<String, Option<Value>>;

/// What [`whole::read`] finds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Found {
    /// `F`: all parts but the bookmarks.
    pub known: Known,
    pub facts: doma_firefox::look::Facts,
    /// `LastVersion` in `compatibility.ini`, such as `162.0.2_20261218144139/20261218144139`.
    pub last_version: Option<String>,
    /// Firefox still has to do an import of bookmarks, or is doing it.
    pub import_waits: bool,
}

/// What a writer needs to know beside the file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Wish {
    pub plan: Plan,
    pub place: Place,
    /// Milliseconds since 1970, for the fields that need a time.
    pub now: i64,
    /// New extensions that [want to be the default search engine](extensions::Manifest::wants_searches). Without this, Firefox asks about it.
    pub searches: BTreeSet<String>,
}

/// Where it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Place {
    /// The home folder, without a `/` at the end. For the folder with the downloads, which is `~/Files` in the profile.
    pub home: String,
    /// The folder of the profile, as a whole path. For the file of an import, which Firefox finds by a line in `prefs.js`.
    pub folder: String,
}

/// One part, written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Written {
    /// Files that are different now.
    pub contents: Contents,
    pub lines: Lines,
    /// `webext.sc.lz4` in the cache has to go, or Firefox goes on with what is in there.
    pub forgets_extensions: bool,
    /// See [`Prepared::gone`].
    pub gone: BTreeSet<String>,
}

/// All parts, written and read again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prepared {
    /// Every file that is different now. [`File`] has the order in which they are put in their place.
    pub contents: Contents,
    pub forgets_extensions: bool,
    /// Extensions that Firefox hasn't taken in yet and that nobody wants any more. **`extensions/ID.xpi` has to go before the first of the other
    /// files gets to its place,** or Firefox takes it for one that another program has put there.
    pub gone: BTreeSet<String>,
    /// Wishes that can't be written into this Firefox. Everything else is in the files.
    pub left: BTreeSet<Key>,
}

/// Why something can't be read or written. It never says what was in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trouble {
    Damaged,
    /// A newer or an older Firefox has another form, and nobody knows what is in it.
    UnknownForm,
    TooLarge,
    /// Another process writes into it all the time, or it has left something half done. Later.
    Busy,
    /// What was written says something else when it is read again. Nothing of it may get into Firefox.
    NotTheSame,
    /// The program that reads isn't there, or it has ended.
    NoReader,
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Trouble::Damaged => "it is damaged",
            Trouble::UnknownForm => "it has a form that Doma doesn't know",
            Trouble::TooLarge => "it is too large",
            Trouble::Busy => "Firefox writes into it all the time",
            Trouble::NotTheSame => "Doma can't write it",
            Trouble::NoReader => "a part of Doma is missing",
        })
    }
}

impl std::error::Error for Trouble {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_come_first_and_the_list_of_profiles_last() {
        let mut files = [
            File::Profiles,
            File::Zoom,
            File::Prefs,
            File::Search,
            File::Import,
        ];
        files.sort();
        assert_eq!((files[0], files[4]), (File::Prefs, File::Profiles));
    }

    #[test]
    fn a_setting_is_never_read_without_a_limit() {
        assert!(File::SETTINGS.iter().all(|file| file.most() < 64 << 20));
        assert!(!File::SETTINGS.contains(&File::Bookmarks));
    }
}
