//! The part of the store that an app gets.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Closure {
    /// What came with the app: its own package and everything that this one needs.
    pub own: Vec<PathBuf>,
    /// What every app gets from the system.
    pub system: Vec<PathBuf>,
}
