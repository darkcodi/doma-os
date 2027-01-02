//! The session manager: starts the parts of a session, starts one again that stops, owns the sockets that apps connect to,
//! and replaces the desktop while windows stay open.
//!
//! How it hands a session to a compositor is described in [`handover`]. Programs that only need that part use this crate with
//! `default-features = false`.
//!
//! | Module | Job |
//! | --- | --- |
//! | [`handover`] | What the session manager and a compositor say to each other |
//! | [`names`] | Apps that earlier versions called something else |
//! | [`machine`] | Every decision, without processes, clocks or a bus. Tested with made-up time |
//! | [`plan`] | Which parts a build has, from its `session.toml` |
//! | [`session`] | Carries out what the machine decides |
//! | [`successor`] | Another session manager takes over in this process |
//! | [`sockets`], [`process`], [`link`], [`saved`] | Listening sockets, child processes, `desktop.sock`, saved state |
//! | [`bus`], [`line`], [`surroundings`], [`apps`], [`setup`] | `os.doma.Session1`, logind and systemd, third-party apps, the profile |
//! | [`journal`] | Where the session and its parts write what happens |
//! | [`night`] | When the displays are warmer |
//! | [`power`] | Every decision about the battery, the lid, the keys for power and the power mode. Tested with made-up time |
//! | [`darker`] | A darker display on battery |
//! | [`clock`] | The time zone, and where the time comes from |
//! | [`openers`] | Which app opens what, for other programs |
//! | [`takeover`] | When another app wants to open a kind of link or file, and Doma asks. Tested without files |
//! | [`windows`] | Shortcuts that close or hide a window |

pub mod handover;
pub mod names;

#[cfg(feature = "manager")]
pub mod apps;
#[cfg(feature = "manager")]
pub mod awake;
#[cfg(feature = "manager")]
pub mod bus;
#[cfg(feature = "manager")]
pub mod clock;
#[cfg(feature = "manager")]
pub mod darker;
#[cfg(feature = "manager")]
pub mod groups;
#[cfg(feature = "manager")]
pub mod journal;
#[cfg(feature = "manager")]
pub mod line;
#[cfg(feature = "manager")]
pub mod link;
#[cfg(feature = "manager")]
pub mod machine;
#[cfg(feature = "manager")]
pub mod media;
#[cfg(feature = "manager")]
pub mod night;
#[cfg(feature = "manager")]
pub mod openers;
#[cfg(feature = "manager")]
pub mod plan;
#[cfg(feature = "manager")]
pub mod pointers;
#[cfg(feature = "manager")]
pub mod power;
#[cfg(feature = "manager")]
pub mod process;
#[cfg(feature = "manager")]
pub mod saved;
#[cfg(feature = "manager")]
pub mod session;
#[cfg(feature = "manager")]
pub mod setup;
#[cfg(feature = "manager")]
pub mod sockets;
#[cfg(feature = "manager")]
pub mod sounds;
#[cfg(feature = "manager")]
pub mod successor;
#[cfg(feature = "manager")]
pub mod surroundings;
#[cfg(feature = "manager")]
pub mod takeover;
#[cfg(feature = "manager")]
pub mod windows;
