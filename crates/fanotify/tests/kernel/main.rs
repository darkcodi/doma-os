//! What the kernel really does, on Btrfs and ext4 and as root. `doma-small-vm files` runs this on this computer's kernel,
//! and it prints its numbers:
//!
//! ```sh
//! cargo test -p doma-fanotify --no-run
//! cargo run -p doma-small-vm -- files target/debug/deps/kernel-… --with target/debug/examples/opens
//! ```

mod common;
mod costs;
mod lsm;
mod new_files;
mod stops;
mod ways;
mod who;
