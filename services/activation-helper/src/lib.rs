//! Switches to a system the owner approved (docs/ARCHITECTURE.md, "What happens when you change something").
//!
//! The profile service runs as you, and so could any other program that asks for a switch. So this helper, which is
//! root, doesn't believe that a finished build belongs to what you approved. It takes a snapshot and the hardware
//! settings, checks the snapshot's ID, asks Nix itself which system those two lead to, and switches to that one only.
//!
//! | Module | Job |
//! | --- | --- |
//! | [`flake`] | The small flake that Nix evaluates. Also for the profile service, the preview and the installer |
//! | [`nix`] | Works out and builds a system, at low priority and with a memory limit |

pub mod error;
mod files;
pub mod flake;
mod nar;
pub mod nix;
pub mod places;
mod program;
