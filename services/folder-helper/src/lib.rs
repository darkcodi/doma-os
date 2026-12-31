//! The folder helper: makes chosen folders survive a restart, although every boot starts with an empty root.
//!
//! It runs as root and has one job (docs/ARCHITECTURE.md, "What survives a restart"):
//!
//! - **Keep** moves a folder into persistent storage and mounts it in its old place, without losing a file on the way.
//! - **At boot**, before anyone signs in, it finishes moves that a power cut interrupted, mounts every kept folder, and
//!   moves the files of folders that aren't kept any more to the previous root.
//! - **Cleared away** lists what earlier boots cleared, brings it back or erases it for good.
//!
//! The paths come from a list the owner can edit, and any program of the owner can ask. So every request is treated as
//! hostile. Two rules carry most of that: nothing is ever opened by its whole path ([`disk`]), and whatever is under way
//! is in a folder that only root can enter until it is complete.
//!
//! What is protected ([`protected`]) can be let go by anybody, because only root gets into a previous root. It comes out
//! of there only by a click of the owner.
//!
//! # Where things are
//!
//! | Path | What |
//! | --- | --- |
//! | `/persistent/home/<user>/<path>` | A kept folder. Folders that only lead to one are here too |
//! | `/persistent/doma/folders/<user>.json` | The list, see [`list`] |
//! | `/persistent/doma/moves/<id>.json` | A note about a move that is under way, see [`notes`] |
//! | `/persistent/doma/moves/<id>/` | Its half-finished copy |
//! | `/persistent/doma/old-roots.json` | When each previous root was replaced, see [`roots`] |
//! | `/var/lib/doma-folder-helper/root.json` | On the clean root: its own ID, and what was mounted while it was in use |
//!
//! # Units
//!
//! `doma-folder-helper --boot` runs once before sign-in. `doma-folder-helper` without options serves D-Bus, is started
//! by the bus and ends after 30 seconds without work. Neither unit may use an option of systemd that gives it a mount
//! namespace of its own, such as `ProtectSystem=` or `PrivateTmp=`: nobody else would see the mounted folders. The
//! program checks that and refuses to start.

mod boot;
pub mod btrfs;
mod cleared;
pub mod copy;
pub mod disk;
pub mod error;
mod helper;
pub mod holders;
pub mod job;
mod keep;
pub mod late;
pub mod list;
pub mod meta;
pub mod mounter;
pub mod notes;
pub mod path;
pub mod people;
pub mod place;
pub mod protected;
pub mod roots;
pub mod service;
pub mod views;

pub use helper::{Helper, Places};
