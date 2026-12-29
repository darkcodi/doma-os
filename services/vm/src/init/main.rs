//! `doma-vm-init`: the first program in the machine of `doma-vm`. The kernel starts it, nobody else.
//!
//! It makes a small system in memory around what is shared from outside, starts the program that shows the windows outside and then
//! the app, and turns the machine off when the app has ended. Nothing in here has to be cleaned up: the machine is all there is.

mod app;
mod network;
mod system;

use std::fmt::Display;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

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
    let step = |what: &str| {
        let up = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        say(&format!("{what} after {} ms", up.tv_sec * 1000 + up.tv_nsec / 1_000_000));
    };|what: &str| {
        if inside.loud {
            let up = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
            say(&format!("{what} after {} ms", up.tv_sec * 1000 + up.tv_nsec / 1_000_000));
        }
    };
    for module in &inside.modules {
        system::load(Path::new(module)).map_err(|e| format!("{module}: {e}"))?;
    }
    system::new_root(&inside).map_err(|e| format!("the folders: {e}"))?;
    network::start(inside.network.as_ref()).map_err(|e| format!("the network: {e}"))?;
    step(doma_vm::STARTS);
    app::run(&inside).map_err(|e| format!("the app: {e}"))
}

/// `doma-vm` reads this line from the console of the machine and logs it.
fn say(what: &dyn Display) {
    let line = format!("doma-vm-init: {what}\n");
    if let Some(mut console) = console() {
        let _ = console.write_all(line.as_bytes());
        // The machine may be turned off right after this.
        let _ = rustix::termios::tcdrain(&console);
    }
}

/// It is there a moment after its driver, and only somebody who has something to say waits for it.
fn console() -> Option<File> {
    (0..100).find_map(|_| {
        let open = File::options().write(true).open("/dev/hvc0").ok();
        if open.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        open
    })
}
