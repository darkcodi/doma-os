//! Virtual screens: everything around them except the compositor (docs/TESTING.md).
//!
//! | You want to | Use |
//! | --- | --- |
//! | make, list and remove named screens | [`Screens`] |
//! | read a screen and act on it | [`Client`] |
//! | answer `doma screen`, in the program that draws | [`Server`] with your [`Screen`] |
//! | read cases and run them | [`Cases`], [`Runner`] |
//! | write a failure down and run it again | [`replay`] |
//! | try all of it without a compositor | [`fake`] |
//!
//! The compositor needs only the first half. The feature `cases`, on by default, adds screens, cases and replays.

#[cfg(feature = "cases")]
mod case;
mod client;
#[cfg(feature = "cases")]
mod compare;
mod engine;
mod error;
pub mod fake;
#[cfg_attr(not(feature = "cases"), allow(dead_code))]
mod files;
#[cfg(feature = "cases")]
mod fixture;
mod keys;
mod matching;
mod picture;
#[cfg(feature = "cases")]
mod places;
#[cfg(feature = "cases")]
mod profile;
mod programs;
pub mod protocol;
#[cfg(feature = "cases")]
pub mod replay;
#[cfg(feature = "cases")]
mod runner;
#[cfg(feature = "cases")]
mod sandbox;
mod screen;
#[cfg(feature = "cases")]
mod screens;
mod server;
mod stats;
mod strict;
mod tree;

#[cfg(feature = "cases")]
pub use {case::*, compare::*, fixture::*, profile::*, runner::*, sandbox::*, screens::*};
pub use {
    client::*, error::*, keys::*, matching::*, picture::*, programs::*, screen::*, server::*,
    stats::*, strict::*, tree::*,
};
