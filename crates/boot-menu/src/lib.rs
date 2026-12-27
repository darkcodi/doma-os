//! The menu with the versions, before one of them starts.
//!
//! The firmware starts this program, and this program always hands over to systemd-boot, which has the last word: it counts
//! the starts of a new version, and takes an earlier one if none of them worked. The menu only says which one somebody has
//! chosen, and for that systemd-boot has variables of its own. So there is no way to start a computer that only goes through
//! here, and whatever goes wrong here ends at the menu of systemd-boot, which has the same versions in plain text.
//!
//! This part decides and draws, and is tested on any computer. `main.rs` is the part that talks to the firmware.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod canvas;
pub mod entries;
pub mod letters;
pub mod menu;
pub mod names;
pub mod pictures;
pub mod scale;
pub mod screens;
pub mod trust;

/// The colors of `crates/look/assets/look.toml`.
pub mod colors {
    include!(concat!(env!("OUT_DIR"), "/colors.rs"));
}
