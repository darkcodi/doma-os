//! Nix, for whatever has to be built in a sandbox: a VM, or the Doma that somebody's profile names.

use crate::error::{Error, Result};
use std::ffi::OsString;
use std::path::Path;
use std::process::{Child, Command};

/// DOMA_NIX names another command, such as one that asks a container.
pub fn program() -> OsString {
    let named = std::env::var_os("DOMA_NIX").filter(|nix| !nix.is_empty());
    named.unwrap_or_else(|| OsString::from("nix"))
}

/// `nix build`, without what the source it builds would like to have set.
pub fn build(nix: &OsString) -> Command {
    let mut command = Command::new(nix);
    command.args([
        "build",
        "--no-link",
        "--print-build-logs",
        "--no-write-lock-file",
    ]);
    command.args(["--extra-experimental-features", "nix-command flakes"]);
    // A flake may ask for settings of its own, and this one is whatever somebody has edited.
    command.args(["--option", "accept-flake-config", "false"]);
    command
}

pub fn flake(source: &Path) -> String {
    format!("path:{}", source.display())
}

/// `what`: a sentence that says what needs it.
pub fn start(command: &mut Command, what: &str) -> Result<Child> {
    command.spawn().map_err(|e| {
        Error::new(
            "unavailable",
            format!("Nix can't be started: {e}. {what} DOMA_NIX names another command."),
        )
    })
}
