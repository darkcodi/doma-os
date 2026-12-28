//! The pages Wi-Fi, Bluetooth and Displays.
//!
//! Each page has a model without any drawing. It is told what the person did and what the system said, and it answers with
//! requests such as [`wifi::Ask`]. Somebody else carries them out beside the interface, however long that takes, and brings the
//! answer back under the same [`Ticket`]. A model never waits, so a page can't hang when a service answers late or not at all.
//!
//! What a page shows comes out of the model as plain data too, such as [`wifi::Details`]. The view only draws it. Every word on
//! screen can therefore be tested without a window.

pub mod arrange;
pub mod bluetooth;
pub mod bluetooth_page;
pub mod displays;
pub mod displays_page;
pub mod live;
pub mod plugged;
mod rehearsal;
mod request;
pub mod screens;
pub mod system;
pub mod view;
pub mod wifi;
pub mod wifi_page;

pub use doma_platform::bluetooth::Radio;
pub use request::{Body, Button, Failure, Known, Password, Switch, Ticket};

#[cfg(test)]
pub mod tests;
