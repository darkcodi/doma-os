//! Adapters for networking, Bluetooth, sound, sessions, power, drives, the time zone and Tailscale.
//!
//! Each part of the system is a trait with a real implementation, which talks to the service that NixOS has for it, and a
//! fake in memory. Doma's programs use the traits, so all of them can be tested without the service and run on a virtual
//! screen, which never touches the computer.
//!
//! | Trait | Real | Fake |
//! | --- | --- | --- |
//! | [`network::Network`] | NetworkManager | [`network::FakeNetwork`] |
//! | [`bluetooth::Bluetooth`] | BlueZ | [`bluetooth::FakeBluetooth`] |
//! | [`sound::Sound`] | PipeWire | [`sound::FakeSound`] |
//! | [`login::Login`] | logind | [`login::FakeLogin`] |
//! | [`backlight::Backlight`] | The kernel and logind | [`backlight::FakeBacklight`] |
//! | [`keyboard_light::KeyboardLight`] | The kernel and logind | [`keyboard_light::FakeKeyboardLight`] |
//! | [`power::Power`] | UPower | [`power::FakePower`] |
//! | [`power::PowerControl`] | The session manager | [`power::FakePowerControl`] |
//! | [`drives::Drives`] | UDisks | [`drives::FakeDrives`] |
//! | [`region::Region`] | Files in `/etc` and timedated | [`region::FakeRegion`] |
//! | [`tailscale::Tailscale`] | tailscaled | [`tailscale::FakeTailscale`] |
//!
//! [`awake`] is no adapter: with it, an app keeps the computer from falling asleep while it has something to finish.
//!
//! They all work alike:
//!
//! - `state()` gives a [`Receiver`](tokio::sync::watch::Receiver): what is known now, and a way to wait for the next change.
//!   A change that makes no difference on screen isn't one. Nothing looks at anything twice without a reason, so an adapter
//!   at rest never wakes up.
//! - A service may be missing, start late, or go away. Its state then says that it isn't available, and fills again when the
//!   service is there.
//! - A request ends once its work is done, and the state shows it by then. Requests don't wait for each other. Each has a
//!   deadline, except where the time depends on the owner's data.
//! - An [`Error`] is a sentence for the owner.
//!
//! The real adapters need a tokio runtime and a [`zbus::Connection`] to the system bus. One connection is enough for all of
//! them. Sound has a connection of its own to PipeWire. An adapter stops when it is dropped.

pub mod awake;
pub mod backlight;
pub mod bluetooth;
mod client;
pub mod drives;
mod error;
pub mod fake;
mod files;
mod follow;
pub mod keyboard_light;
pub mod login;
mod mirror;
pub mod network;
pub mod plugs;
pub mod power;
pub mod recent;
pub mod region;
pub mod sound;
mod switches;
pub mod tailscale;
mod text;

pub use client::PATIENCE;
pub use error::{Error, Result};
