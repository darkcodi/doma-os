//! Transport and local history for Rust builds between two Doma computers.
//!
//! The client keeps the source of truth. The server sees one frozen snapshot, out
//! of reach of the owner's home directory. Compiler and test jobs run separately
//! in doma-build-engine. The desktop reads history here without opening a network
//! connection. Network and service management methods block and belong on a worker.

mod auth;
mod cargo;
mod catalog;
mod channel;
mod client;
mod files;
pub mod folder;
mod folder_worker;
mod history;
mod local;
#[cfg(feature = "managed-proof")]
pub mod managed_proof;
mod ordinary;
mod preferences;
mod protocol;
mod server;
mod settings;
mod source;
mod state;
mod store;
mod tool_settings;
mod usage;
mod wait;
mod wire;
mod young;
pub use catalog::Projects;
pub use doma_build_engine::{Backend, Linker, ToolChoice, ToolPackage, ToolProject, Usage};
pub use tool_settings::ToolSettings;
pub use usage::{UsageTotal, usage_totals};

pub use cargo::{active, builds_remotely, launch};
pub use channel::{Destination, TASK_CHANNEL, TaskChannel, for_room};
pub use history::{Record, Transfer};
pub use server::Service;
pub use settings::{BuildMode, Limits, Permissions, Settings, StartCancelled};
pub use state::{PORT, Server, State};
pub use wait::{Reason, TOOLS, ToolsMissing, Wait, Waiting};
