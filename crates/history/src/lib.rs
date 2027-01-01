//! Versions of a profile repository (docs/ARCHITECTURE.md, "Going back and forth" and "Getting changes").
//!
//! This crate works on the repository folder only, `~/.config/doma` as a rule. Activating a system, applying live
//! settings and writing files into the home folder is the profile service's job.
//!
//! # What it can do
//!
//! | The owner wants to | Call |
//! | --- | --- |
//! | Start, or go on after a crash | [`Repository::open`], [`Repository::join`] |
//! | See, commit or take back changes | [`Repository::uncommitted`], [`Repository::diff`], [`Repository::commit`], [`Repository::undo`] |
//! | Look at the timeline | [`Repository::versions`], [`Repository::changes_in`], [`Repository::compare`] |
//! | Go to a version and return | [`Repository::visit`], [`Repository::end_visit`], [`Repository::keep_version`] |
//! | Get changes | [`Repository::look`], [`Repository::incoming`], [`Repository::get_changes`], [`Repository::arriving`], [`Repository::arrived`] |
//! | Push | [`Repository::strangers_can_read`], [`Repository::large_files`], [`Repository::push`] |
//! | Get an older file back | [`Repository::file_versions`], [`Repository::read`] |
//!
//! All calls block, some of them for as long as the network takes. Call them from a thread of their own.
//!
//! # What it promises
//!
//! - **Everything or nothing.** Each call that changes something does all of it. If it is interrupted, by a crash or a
//!   power cut, the next call finishes it.
//! - **No file is lost.** An edit that happens at the same moment is noticed and stays. What was uncommitted when a visit
//!   began becomes a version of its own.
//! - **Nothing else runs.** Git runs without the owner's settings, hooks, filters or helper programs, whatever the
//!   repository contains. SSH uses one key and never asks anything.
//! - **No link leads out.** Everything in the profile and in `.git` is opened, replaced and removed below the open folder. What is a link
//!   there, or becomes one between two steps, is refused or replaced, and never followed.
//!
//! # Included files
//!
//! `home/` and `secrets/home/` hold copies of files from the home folder. This crate compares the copies with the last
//! version, so whoever calls it brings them up to date first, and writes them back after [`Repository::get_changes`].
//! What it hasn't written yet when it ends is in [`Repository::arriving`] at the next start.

mod answers;
mod beneath;
mod cancel;
mod changes;
mod disk;
mod error;
mod firefox;
mod git;
mod home;
mod hosts;
mod incoming;
mod layers;
mod merge;
mod parts;
mod protected;
mod remote;
mod repository;
mod sealed;
mod setups;
mod step;
mod tree;
mod versions;
mod visit;

pub use answers::{ANSWERS, Answers, KEY as ANSWERS_KEY, LARGEST as LARGEST_ANSWERS};
pub use beneath::Root;
pub use cancel::Cancel;
pub use changes::Edit;
pub use error::{Error, Result};
pub use firefox::{
    FIRST_BOOKMARKS as FIRST_BOOKMARKS_KEY, FIRST_SETTINGS as FIRST_SETTINGS_KEY,
    KEY as FIREFOX_KEY, Moved, Texts, differences as differences_in_firefox,
};
pub use git::standing_clock;
pub use incoming::{FileChange, Got, Outcome, Place};
pub use merge::{KeyHolder, NoKey, Side};
pub use protected::{
    KEY as PROTECTED_KEY, PROTECTED, read as read_protected, write as write_protected,
};
pub use remote::Pushed;
pub use repository::{BeforePush, Options, Outgoing, Repository, git_folder};
pub use sealed::{Sealed, SealedSent};
pub use versions::{FileVersion, Listed, Overview};
pub use visit::Arrived;
