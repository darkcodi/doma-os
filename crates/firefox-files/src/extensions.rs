//! Extensions, themes, dictionaries and language packs: `extensions.json` (`schemaVersion` 37), `extension-preferences.json` for private windows
//! and `extension-settings.json` for shortcuts and for what an extension controls.
//!
//! What this has to do:
//!
//! - **Read:** only `location` `app-profile`, and never [`DOMA_KEYS`](doma_firefox::DOMA_KEYS). `userDisabled` is what a person has done, and
//!   `active` isn't. An entry with version `"0"` or `visible: false` hasn't arrived, and one with `pendingUninstall` is on its way out: both go
//!   into [`FoundExtensions::arriving`]. The theme is the one with `userDisabled: false`. What an extension controls is unknown, and an enabled
//!   entry in `precedenceList` says so.
//! - **Write:** a new entry with exactly the fields of the recipe, because one bad entry stops all. Off, on and parked by `userDisabled` **and**
//!   `extensions.pendingOperations`. A new one also takes the line `extensions.lastAppBuildId` out. When a theme comes on, all others go off.
//!   What a parked one controls goes back to its next value. Never `signedState`, never `active`, never `path`.
//!
//! Recipe: `9-prove-addons.md`. The fields: `6-extensions-search.md`, "Reading". What an extension controls: `2-security.md` (d).

use crate::prefs::Prefs;
use crate::{Trouble, Wish, Written};
use doma_firefox::{ExtensionKind, Key, Known, Part};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The three files, if they are there.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stored<'a> {
    pub list: Option<&'a [u8]>,
    pub preferences: Option<&'a [u8]>,
    pub settings: Option<&'a [u8]>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundExtensions {
    /// Extensions and the theme.
    pub known: Known,
    pub arriving: BTreeSet<String>,
    /// Keys of other parts that an extension controls, and which one. [`whole::read`](crate::whole::read) makes them unknown.
    pub controlled: BTreeMap<Key, String>,
}

pub fn read(_stored: Stored<'_>, _prefs: &Prefs) -> FoundExtensions {
    let mut known = Known::unknown(Part::Extensions);
    known.add(Known::unknown(Part::Theme));
    FoundExtensions {
        known,
        ..FoundExtensions::default()
    }
}

/// For [`Part::Extensions`] and [`Part::Theme`], and for [`Plan::park`](doma_firefox::look::Plan::park). An extension that isn't there gets its
/// entry. The profile service puts its file there before.
pub fn write(_stored: Stored<'_>, _prefs: &Prefs, _wish: &Wish) -> Result<Written, Trouble> {
    Err(Trouble::UnknownForm)
}

/// What addons.mozilla.org says about an extension: `api/v5/addons/addon/<ID>/`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Offer {
    pub id: String,
    /// The only name of an extension that a question may show.
    pub name: String,
    pub kind: ExtensionKind,
    /// Only at addons.mozilla.org.
    pub address: String,
    pub size: u64,
    /// In hex.
    pub sha256: String,
    /// The first and the last Firefox that it fits.
    pub from: String,
    pub to: String,
}

pub fn offer(_answer: &[u8]) -> Result<Offer, Trouble> {
    Err(Trouble::UnknownForm)
}

/// What `manifest.json` in the file says. The ID has to be the one that was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Manifest {
    /// `None`: there is none in it.
    pub id: Option<String>,
    pub version: String,
    /// It wants to be the default search engine. Then its entry says `"visible": true`, or Firefox asks at its next start.
    pub wants_searches: bool,
}

pub fn manifest(_file: &[u8]) -> Result<Manifest, Trouble> {
    Err(Trouble::UnknownForm)
}
