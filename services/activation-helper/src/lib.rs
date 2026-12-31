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
//! | `programs` | Where the finished programs of a fork are |
//! | [`services`] | Starting and stopping one service of the system |
//! | `finished` | Whether those that were downloaded are the ones that the source names |
//! | [`machine`] | What a switch would do, without doing it |
//! | [`initrd`] | Which parts of a version only show at the next start |
//! | [`generations`] | The versions on the disk |
//! | [`journal`] | Which of them ran until when, and which didn't start |
//! | [`change`] | The switch itself, and the way back when it fails |
//! | [`helper`] | The interface on the system bus |

pub mod change;
pub mod error;
mod files;
mod finished;
pub mod flake;
mod folder;
pub mod generations;
pub mod helper;
pub mod initrd;
pub mod journal;
pub mod machine;
pub mod names;
mod nar;
pub mod nix;
pub mod places;
mod program;
mod programs;
pub mod services;

/// Whether the list of finished programs can have this name.
pub use folder::is_name;
