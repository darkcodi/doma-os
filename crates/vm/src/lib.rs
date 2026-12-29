//! The small machine that a suspicious app runs in. See `docs/APP_ISOLATION.md#in-a-vm`.
//!
//! This crate decides what the machine gets and puts its command together. The programs are in `services/vm`: `doma-vm` starts the
//! machine for one app and ends with it, and `doma-vm-init` is the first program inside. What the machine is made of (its kernel,
//! the program that shows its windows, the libraries) comes from `nix/vm-guest`.

mod elf;
mod guest;
mod inside;
mod machine;
mod parcel;

pub use elf::with_libraries;
pub use guest::{Guest, closure_of};
pub use inside::{ENDED, FILE, Inside, Network, PATIENCE, SAYS, SHARED, STARTS, USER};
pub use machine::{Machine, memory};
pub use parcel::Parcel;
