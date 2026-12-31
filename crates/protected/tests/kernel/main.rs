//! What the kernel really refuses, on Btrfs and ext4 and as root. `doma-small-vm files` runs this on this computer's kernel:
//!
//! ```sh
//! cargo test -p doma-protected --no-run
//! cargo run -p doma-small-vm -- files target/debug/deps/kernel-… --with target/debug/examples/opens \
//!     --with target/debug/examples/libinside_another.so --with target/debug/examples/protects
//! ```
//!
//! **A way that somebody finds goes into `ways.rs`.**

mod common;
mod costs;
mod names;
mod service;
mod ways;
mod who;
