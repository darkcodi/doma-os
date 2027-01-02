//! Runs tests that need real drivers and services in a small virtual machine without a disk.
//!
//! The machine has this computer's own kernel and reads /usr from it, and nothing else. On NixOS, and so on Doma, that is the
//! running system and its store. It needs QEMU and /dev/kvm, and neither a build with Nix nor any rights: nothing here touches
//! this computer's own displays, services, networks or drives. A test in the machine can ask QEMU for something, such as a
//! picture of the display or a key press, by writing a file ([`machine`]).
//!
//! ```sh
//! cargo test -p doma-compositor --test drm --no-run     # Prints the path of the program with the tests
//! cargo run -p doma-small-vm -- displays target/debug/deps/drm-… [name of a test]
//!
//! cargo test -p doma-platform --no-run                  # The paths of both programs
//! cargo run -p doma-small-vm -- services target/debug/deps/real-… target/debug/deps/contract-… [name of a test]
//!
//! cargo test -p doma-session-manager --test groups --no-run
//! cargo run -p doma-small-vm -- groups target/debug/deps/groups-… [name of a test]
//!
//! cargo test -p doma-units --test real --no-run
//! cargo run -p doma-small-vm -- groups target/debug/deps/real-…
//!
//! cargo test -p doma-protected --no-run
//! cargo run -p doma-small-vm -- files target/debug/deps/kernel-… --with target/debug/examples/opens --with …
//!
//! cargo test -p doma-lock --test real_password --no-run
//! cargo run -p doma-small-vm -- passwords target/debug/deps/real_password-… target/debug/doma-check-password
//! ```

mod displays;
mod files;
mod groups;
mod machine;
mod passwords;
mod proof;
mod services;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Parser)]
#[command(
    name = "doma-small-vm",
    about = "Runs tests in a small virtual machine with this computer's kernel"
)]
struct Arguments {
    #[command(subcommand)]
    tests: Tests,
}

#[derive(Debug, Subcommand)]
enum Tests {
    /// The compositor on real display drivers: compositor/tests/drm.rs
    Displays(displays::Displays),
    /// The adapters for Wi-Fi, drives, power and so on with the real services: crates/platform/tests/real.rs
    Services(services::Services),
    /// The groups of apps with the real systemd: services/session-manager/tests/groups.rs, services/watcher/tests/groups.rs and
    /// compositor/tests/on_time.rs, and crates/units/tests/real.rs
    Groups(groups::Groups),
    /// What the kernel refuses for protected files, on real file systems: crates/protected/tests/kernel
    Files(files::Files),
    /// A new password with the real passwd and PAM: apps/lock/tests/real_password.rs
    Passwords(passwords::Passwords),
    /// One permission check in a disposable machine. See docs/PERMISSIONS_WITHOUT_ROOMS.md
    Proof(proof::Proof),
}

#[derive(Debug, Args)]
struct Common {
    /// Only tests with this in their name
    #[arg(default_value = "")]
    name: String,
    /// Where to leave what came out
    #[arg(long)]
    keep: Option<PathBuf>,
    /// Seconds until it is stopped
    #[arg(long, default_value_t = 400)]
    time: u64,
}

fn main() -> ExitCode {
    let done = match Arguments::parse().tests {
        Tests::Displays(displays) => displays.run(),
        Tests::Services(services) => services.run(),
        Tests::Groups(groups) => groups.run(),
        Tests::Files(files) => files.run(),
        Tests::Passwords(passwords) => passwords.run(),
        Tests::Proof(proof) => proof.run(),
    };
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("The machine can't run: {e}.");
            ExitCode::FAILURE
        }
    }
}
