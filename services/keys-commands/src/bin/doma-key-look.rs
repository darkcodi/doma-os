//! `doma-key-look PID`: says what this program of the owner is about to do, as one line of JSON (`doma_key_programs::look`). The guard starts it
//! as the owner for the service of Doma Keys, which can't read the owner's files, while somebody waits for a window. It changes nothing.

use doma_key_programs::look::{Look, look};
use std::io::Write;
use std::process::{ExitCode, exit};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// The guard waits for 2 seconds. What is there by then is better than nothing, for example without the number of commits.
const PATIENCE: Duration = Duration::from_millis(1500);

fn main() -> ExitCode {
    // What it finds comes out of the owner's files, and no other program needs to help with that.
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    let Some(pid) = std::env::args().nth(1).and_then(|pid| pid.parse().ok()) else {
        eprintln!("doma-key-look PID");
        return ExitCode::from(2);
    };
    let found = Arc::new(Mutex::new(Look::default()));
    let late = found.clone();
    std::thread::spawn(move || {
        std::thread::sleep(PATIENCE);
        // What it has started ends with it.
        say(&late)
    });
    look(pid, &found);
    say(&found)
}

/// Only once, because the other thread can come at the same moment: whoever is first keeps the lock.
fn say(found: &Mutex<Look>) -> ! {
    let found = found.lock().unwrap_or_else(PoisonError::into_inner);
    let mut out = std::io::stdout().lock();
    if let Ok(text) = serde_json::to_string(&*found) {
        let _ = writeln!(out, "{text}");
        let _ = out.flush();
    }
    exit(0)
}
