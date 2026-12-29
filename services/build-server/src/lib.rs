//! Transport and local history for Rust builds between two Doma computers.
//!
//! The client keeps the source of truth. The server sees one frozen snapshot, out
//! of reach of the owner's home directory. Compiler and test jobs run separately
//! in doma-build-engine. The desktop reads history here without opening a network
//! connection. Network and service management methods block and belong on a worker.

mod auth;
mod cargo;
mod channel;
mod client;
mod files;
mod history;
mod local;
mod protocol;
mod server;
mod settings;
mod source;
mod state;
mod store;
mod wire;

pub use cargo::{active, builds_remotely, launch};
pub use channel::{Destination, TASK_CHANNEL, TaskChannel};
pub use history::{Record, Transfer};
pub use server::Service;
pub use settings::{BuildMode, Limits, Permissions, Settings};
pub use state::{PORT, Server, State};
