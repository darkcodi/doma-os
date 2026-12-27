//! `doma-start-words`: says what the start of the computer waits for, if that takes long. Started by systemd, never by hand.
//!
//! What goes on in an ordinary start is known, and `nix/splash/steps.toml` has a line for each step. That file is the argument
//! of this program, which is for anything else, such as a disk that isn't plugged in. It asks systemd what the sign-in waits
//! for, and if that is the same after some seconds, it tells Plymouth how systemd calls it. It ends when the sign-in begins, and
//! says nothing at all if that comes soon.

mod steps;
mod systemd;
mod waits;

use std::io::{self, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::process::ExitCode;
use std::thread::sleep;
use std::time::Duration;

use steps::Steps;

/// Whatever goes on twice in a row after this time is worth a line.
const LONG: Duration = Duration::from_secs(2);
const SOON: Duration = Duration::from_millis(500);
/// What everybody waits for.
const SIGN_IN: &str = "greetd.service";

fn main() -> ExitCode {
    doma_log::start("info");
    let steps = std::env::args_os()
        .nth(1)
        .ok_or("Which steps are known?".to_owned());
    let steps = steps.and_then(|file| Steps::read(file.as_ref()));
    let done = match steps {
        Ok(steps) => watch(&steps).map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("Nobody hears what the start waits for: {e}.");
            ExitCode::FAILURE
        }
    }
}

/// Looks once after a while, and nearly always that is the end of it. Only as long as something is late does it look again and
/// again, because the line has to go as soon as it isn't true any more.
fn watch(steps: &Steps) -> io::Result<()> {
    let mut before = None;
    let mut told = String::new();
    loop {
        sleep(if told.is_empty() { LONG } else { SOON });
        let jobs = systemd::jobs()?;
        if !jobs.iter().any(|job| job.unit == SIGN_IN) {
            return Ok(());
        }
        let now = waits::first(SIGN_IN, &jobs, systemd::after)?;
        let words = match &now {
            Some(job) if before == Some(job.number) && !steps.know(&job.unit) => {
                systemd::description(&job.unit)?
            }
            _ => String::new(),
        };
        if words != told {
            tell(&format!("?{words}"));
            told = words;
        }
        before = now.map(|job| job.number);
    }
}

/// As systemd does it: `U`, and a text with its length before it and a zero at its end. Without Plymouth, there is nobody to
/// tell.
fn tell(words: &str) {
    let mut words = words.as_bytes();
    // A length has one byte. Letters that are cut in the middle don't show.
    words = &words[..words.len().min(200)];
    let length = words.len() as u8 + 1;
    let message = [b"U\x02", &[length][..], words, b"\0"].concat();
    let plymouth = SocketAddr::from_abstract_name("/org/freedesktop/plymouthd");
    let told = plymouth
        .and_then(|address| UnixStream::connect_addr(&address))
        .and_then(|mut plymouth| plymouth.write_all(&message));
    if let Err(e) = told {
        tracing::error!("Plymouth doesn't listen: {e}.");
    }
}
