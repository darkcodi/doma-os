//! Tests of whole Doma systems in virtual machines, in place of the driver of NixOS.
//!
//! `nix/tests/lib/run.nix` puts the machines of a test together and starts this program inside of a build. The tests are in
//! `src/tests`, and [`tests/mod.rs`](../src/tests/mod.rs) shows how one is written.
//!
//! What a test says about a machine happens on [`machine()`], the one it is at right now. Whatever fails panics, and the
//! runner shows where, with the last lines of every console.
//!
//! | Part | What it is for |
//! | --- | --- |
//! | [`Machine`] | Power, commands, keys and pictures of one machine |
//! | [`boots`] | Starting, kept folders and previous roots, and stopping Doma's helpers halfway |
//! | [`hands`] | Sitting in front of it: what the desktop shows, the mouse and the keyboard |
//! | [`film`] | What the display showed, and for how long |
//! | [`versions`] | Building versions and going from one to another, on a computer from `installed.nix` |
//! | [`updates`] | Versions that are on the disk already, on the computer in `updates.nix` |
//! | [`menu`] | Doma's menu with the versions, before the start |
//! | [`installer`] | Clicks through the installer |
//!
//! `use doma_machines::*;` brings everything but the last three and `film`.

pub mod boots;
pub mod film;
pub mod hands;
pub mod installer;
mod keys;
mod lines;
mod machine;
pub mod menu;
mod network;
mod picture;
mod run;
pub mod updates;
pub mod versions;

pub use boots::*;
pub use doma_inside::{Look, short};
pub use hands::*;
pub use machine::{Machine, quote};
pub use picture::{Color, Picture};
pub use run::{
    at, console_of, fact, kernel_parameters, log, machine, machine_named, qemu_options, run,
    start_all, subtest, wait_until,
};
pub use versions::*;

// What nearly every test needs beside that.
pub use regex::Regex;
pub use serde_json::{Value, json};
pub use std::collections::{BTreeMap, BTreeSet};
pub use std::time::{Duration, Instant};
