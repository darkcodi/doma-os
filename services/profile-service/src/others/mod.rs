//! Everything with other people and other computers (docs/SHARING.md, docs/SECURITY.md).
//!
//! | Module | Job |
//! | --- | --- |
//! | `calls` | One function for each method of the bus, with the same name, and what is remembered between two calls |
//! | [`open`](mod@open) | Read somebody's profile and say how it differs from this computer. Runs nothing |
//! | [`save_as`](mod@save_as) | **Save Profile As…** |
//! | [`copies`] | Profiles that Doma has changed on the way, such as in a preview |
//! | [`previews`] | **Try**: another desktop in a virtual machine |
//! | `nix`, `try_app` | Building what is needed, and **Try** in Software |
//! | [`use_here`](mod@use_here) | **Use on This Machine**: the author's setup, the owner's own things |
//! | [`share`](mod@share) | Review what goes along, and hand over exactly that |
//! | `image` | Bootable images, as a file or on a drive |
//! | `unfree` | What on an image is unfree software, for the review |
//! | [`drives`](mod@drives) | USB drives for an image |
//! | [`updates`](mod@updates) | Newer versions: look for them, try them out, take them |
//! | [`secrets`] | Passwords and encrypted files, letting a computer in, the recovery key |
//! | [`git_host`] | The SSH key for the Git host, and what strangers can see there |
//! | [`file_versions`](mod@file_versions) | **Earlier versions** of an included file |
//!
//! All but `calls` work on folders and the finished libraries, and know nothing about the bus or about jobs. They block,
//! so they run apart from it. Whoever calls one that changes the profile holds the writer.

mod calls;
pub mod copies;
pub mod drives;
pub mod file_versions;
pub mod git_host;
mod image;
pub(crate) mod nix;
pub mod open;
pub mod place;
pub mod previews;
pub mod save_as;
pub mod secrets;
pub mod share;
mod try_app;
mod unfree;
pub mod updates;
pub mod use_here;

pub use calls::*;

use doma_profile::{Profile, Setup};
use std::path::{Path, PathBuf};

/// This computer, as far as somebody else's profile is concerned.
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

/// Counts bytes towards a total and reports whole percents.
pub(crate) fn counting<'a>(
    work: &'a dyn Work,
    text: &'a str,
    total: u64,
) -> impl FnMut(u64) -> bool + 'a {
    let mut done = 0_u64;
    let mut last = None;
    move |bytes| {
        done = done.saturating_add(bytes);
        // Never 100 before it really is done.
        let percent = (total > 0).then(|| (done.saturating_mul(100) / total).min(99) as u8);
        if percent != last {
            last = percent;
            work.say(text, percent);
        }
        !work.is_cancelled()
    }
}

/// A file or folder that came with this Doma build, in `share/doma/` next to its programs.
pub(crate) fn shipped(places: &crate::places::Places, name: &str) -> PathBuf {
    let build = places.programs.parent().unwrap_or(&places.programs);
    build.join("share/doma").join(name)
}

/// The beginning of an ID, for a name on the disk.
pub(crate) fn short(id: &str) -> &str {
    let digits = id.strip_prefix("sha256-").unwrap_or(id);
    digits.get(..8).unwrap_or(digits)
}
