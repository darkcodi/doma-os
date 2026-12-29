//! `doma-vm-init`: the first program in the machine of `doma-vm`. The kernel starts it, nobody else.
//!
//! It makes a small system in memory around what is shared from outside, starts the program that shows the windows outside and then
//! the app, and turns the machine off when the app has ended. Nothing in here has to be cleaned up: the machine is all there is.

mod app;
mod network;
mod system;

use std::fmt::Display;
use std::path::Path;
use std::process::ExitCode;

use doma_vm::Inside;

fn main() -> ExitCode {
    if std::process::id() != 1 {
        eprintln!("This is the first program of a machine, and this computer has one already.");
        return ExitCode::FAILURE;
    }
    if let Err(e) = run() {
        say(&e);
    }
    system::turn_off();
    ExitCode::FAILURE
}

fn run() -> Result<(), String> {
    system::first_folders().map_err(|e| format!("the first folders: {e}"))?;
    let inside = std::fs::read(doma_vm::FILE).map_err(|e| format!("what to do: {e}"))?;
    let inside: Inside = serde_json::from_slice(&inside).map_err(|e| format!("what to do: {e}"))?;
    if inside.command.is_empty() {
        return Ok(());
    }
    for module in &inside.modules {
        system::load(Path::new(module)).map_err(|e| format!("{module}: {e}"))?;
    }
    system::new_root(&inside).map_err(|e| format!("the folders: {e}"))?;
    network::start(inside.network.as_ref()).map_err(|e| format!("the network: {e}"))?;
    app::run(&inside).map_err(|e| format!("the app: {e}"))
}

/// `doma-vm` reads this line from the console of the machine and logs it.
fn say(what: &dyn Display) {
    let line = format!("doma-vm-init: {what}\n");
    if std::fs::write("/dev/hvc0", &line).is_err() {
        eprint!("{line}");
    }
}
