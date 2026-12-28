//! Everything with the owner's repository, other Doma builds and secrets (docs/PROFILES.md, docs/SECURITY.md).
//!
//! | Module | Job |
//! | --- | --- |
//! | `calls` | One function for each method of the bus, with the same name, and what is remembered between two calls |
//! | [`open`](mod@open) | Read a profile and say how it differs from this computer. Runs nothing |
//! | `nix`, `try_app` | Building what is needed, and **Try** in Software |
//! | [`use_here`](mod@use_here) | Another Doma build for the profile of this computer |
//! | [`updates`](mod@updates) | Newer versions: look for them, try them out, take them |
//! | [`secrets`] | Passwords and encrypted files, letting a computer in, the recovery key |
//! | [`git_host`] | The SSH key for the Git host, and whether strangers can read the repository |
//! | [`file_versions`](mod@file_versions) | **Earlier versions** of an included file |
//!
//! All but `calls` work on folders and the finished libraries, and know nothing about the bus or about jobs. They block,
//! so they run apart from it. Whoever calls one that changes the profile holds the writer.

mod calls;
pub mod file_versions;
pub mod git_host;
pub(crate) mod nix;
pub mod open;
pub mod place;
pub mod secrets;
mod try_app;
pub mod updates;
pub mod use_here;

pub use calls::*;

use doma_profile::{Profile, Setup};
use std::path::{Path, PathBuf};

/// This computer, as far as what is in here needs it.
#[derive(Debug, Clone, Copy)]
pub struct Here<'a> {
    pub places: &'a crate::places::Places,
    /// Its profile, if it has one.
    pub profile: Option<&'a Profile>,
    /// Its setup, everything put together.
    pub setup: &'a Setup,
    /// Its name in the profile.
    pub computer: &'a str,
    /// All computers in the profile. Empty if it has a single one without a folder of its own.
    pub computers: &'a [String],
    /// The SSH key for the Git host. `None`: the usual one.
    pub ssh_key: Option<&'a Path>,
}

/// How slow work says how far it is, and hears that nobody wants it any more.
pub trait Work {
    /// `percent` is `None` while nobody knows.
    fn say(&self, text: &str, percent: Option<u8>);
    fn is_cancelled(&self) -> bool;
}

/// Nobody is watching.
pub struct Quiet;

impl Work for Quiet {
    fn say(&self, _: &str, _: Option<u8>) {}
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// A file or folder that came with this Doma build, in `share/doma/` next to its programs.
pub(crate) fn shipped(places: &crate::places::Places, name: &str) -> PathBuf {
    let build = places.programs.parent().unwrap_or(&places.programs);
    build.join("share/doma").join(name)
}
