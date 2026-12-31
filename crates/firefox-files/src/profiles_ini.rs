//! `profiles.ini`: which profiles there are and which one opens. **Every program can write into this file,** so a path in it is only a name to look
//! for and never a place to go to.
//!
//! What this has to do:
//!
//! - **Read:** each `[ProfileN]` with its folder, `Default` and `StoreID`. A path that isn't one name, such as `../x` or `/x`, isn't one of ours.
//! - **Write:** one for a folder that Doma has prepared.
//!
//! Recipe: `9-prove-small-files.md`, "profiles.ini", and `3-plumbing.md` 4.

use crate::Trouble;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Profile {
    /// The name of the folder, right beside the file. `None`: it is somewhere else, and takes no part.
    pub folder: Option<String>,
    pub is_default: bool,
    /// The same for all profiles of Firefox's own menu.
    pub store: Option<String>,
}

pub fn read(_file: &[u8]) -> Result<Vec<Profile>, Trouble> {
    Err(Trouble::UnknownForm)
}

/// For a new one. `folder` has eight letters and digits, and then `.default`.
pub fn write(_folder: &str) -> Vec<u8> {
    Vec::new()
}
