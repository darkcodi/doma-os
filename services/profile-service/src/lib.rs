//! The only code that writes a profile, as `os.doma.Profile1` on the session bus (docs/ARCHITECTURE.md).
//!
//! | Module | Job |
//! | --- | --- |
//! | [`bus`] | The interface: one short method for each question, and who asks |
//! | [`service`] | What everything shares: the last good state of the profile, one writer at a time |
//! | [`jobs`] | Slow work: progress, cancelling, and how it ended |
//! | [`own`] | Settings of this computer: reading, changing, which computer has what |
//! | [`watch`], [`layers`] | Edits by hand, and which files they can be in |
//! | [`first_start`] | Waiting for the tools of Build server, and going on once they are here |
//! | [`folders`] | Folders to keep, with the folder helper |
//! | [`included`] | Copies of the owner's files in the repository |
//! | [`held`], [`protected`] | Which of these files are protected and what the owner has said about them, and the list of what is protected |
//! | [`changes`] | What isn't committed, pushed or active yet: Your changes, commits, pushes |
//! | [`builds`] | Building and activating, with the activation helper |
//! | [`apps`], [`sets`] | Apps that need no part of the system: getting them, and the sets of them on the disk |
//! | [`visits`] | History: the timeline, going to a version and back |
//! | [`names`] | What the menu before the start calls the versions |
//! | [`notes`] | Which system and which apps each version had, and which versions that menu offers |
//! | [`start`] | Before anybody can sign in: going to the version that was chosen in that menu |
//! | [`arrivals`] | **Get changes** from the owner's other computers |
//! | [`firefox`] | What the owner sets in Firefox, between Firefox and the profile |
//! | [`upkeep`] | What the greeter knows, and clearing old versions away |
//! | [`others`] | Everything with other people and computers: open, try, use, share, secrets, updates |
//!
//! **Threads.** The bus runs on one thread and never waits for a disk. Whatever reads or writes files, runs Git or
//! computes for long goes through [`service::Service::apart`]. **Whoever changes something holds [`service::Writer`]**,
//! so changes happen one after another, whoever asks for them.

pub mod answers;
pub mod apps;
pub mod arrivals;
pub mod automatic;
pub mod builds;
pub mod bus;
pub mod caller;
pub mod carrier;
pub mod changes;
mod debian;
pub mod desktop;
pub mod downloads;
pub mod error;
pub mod file_apps;
pub mod firefox;
pub mod first_start;
pub mod flathub;
pub mod folders;
pub mod held;
pub mod included;
pub mod jobs;
pub mod layers;
pub mod names;
pub mod notes;
pub mod others;
pub mod own;
pub mod photo;
pub mod places;
pub mod preferences;
pub mod printers;
pub mod protected;
pub mod service;
mod services;
pub mod sets;
pub mod start;
pub mod upkeep;
pub mod visits;
pub mod watch;
mod web;
pub mod written;

pub use error::{Failure, Result};
pub use service::Service;
