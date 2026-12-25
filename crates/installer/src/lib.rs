//! The engine of the installer (docs/INSTALLER.md). It has no interface: the app shows what this returns, and asks.
//!
//! ```text
//! 1. check_hardware ─┐
//! 2. verify ─────────┼─ only read the disks of this computer
//!    open_files      │
//! 3. disks, plan ────┤
//! 4. confirm ────────┘  → Confirmed
//! ═══════════════════════ until here, no disk has changed
//! 5. Partition ──────┐
//! 6. SetUp ──────────┼─ install(Confirmed)
//! 7. Install ────────┘
//! ```
//!
//! **Until step 5, no disk has changed.** Three things make sure of that:
//!
//! - Everything that writes to a device is in [`danger`], and a test looks through the other files for anything that could.
//! - The calls in there need the owner's [`Consent`](danger::Consent) for one exact disk, and compare it with the disk that is
//!   there. For an installation, only [`Installer::confirm`] gives it, after the steps before it.
//! - Whatever can fail without the disk is done before it is erased. The IDs of the new disk are drawn with the
//!   [plan](plan), so the complete system is built while everything on the old one is still there. The recovery key is
//!   used then, too.
//!
//! On a drive with a lightweight image, step 2 writes to one device: the drive itself, behind the image.
//!
//! | Module | Job |
//! | --- | --- |
//! | [`hardware`], [`disks`] | What this computer has. Read from `/sys` |
//! | [`plan`] | The new disk as data: shown first, then handed to disko |
//! | [`danger`] | The calls that write to a device |
//! | [`drive`] | What is on the drive, for whoever builds images |
//! | [`usb`] | Writing an image to a USB drive |
//!
//! Every call blocks and reports through its [`Job`], which also stops it. All of it has to run as root.

#[cfg(test)]
extern crate self as doma_installer;

mod cache;
pub mod danger;
mod desktop;
pub mod disks;
mod download;
pub mod drive;
mod error;
mod extra;
mod folder;
pub mod hardware;
mod home;
mod identity;
pub mod image;
mod installer;
mod job;
pub mod live;
mod places;
pub mod plan;
mod programs;
mod secret;
mod system;
mod try_apps;
mod udev;
pub mod usb;
mod words;

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod testing;

pub use desktop::{App, Known, Offer, Which};
pub use error::{Error, Kind, Result};
pub use extra::{Locked, Opened};
pub use installer::{
    Account, Confirmed, Desktop, Drive, Files, Installed, Installer, Order, Step, Version, Wanted,
};
pub use job::{Job, Progress, Report};
pub use places::{Devices, Owner, Places};
pub use secret::Secret;
