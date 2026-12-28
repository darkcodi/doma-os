//! `doma-try` opens the window. `doma-try --start` is started by the window through pkexec, with all rights.

use doma_try::computer::Places;
use doma_try::fake::{self, Pretended};
use doma_try::image::Image;
use doma_try::power::Real;
use doma_try::remote::{START, START_OUTSIDE, myself};
use doma_try::start::{PATIENCE, Start};
use doma_try::stop::Stop;
use doma_try::window::{APP, Try};
use doma_try::without;
use doma_try::work::{Here, Work};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::time::Duration;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some(START) => return outside(),
        Some(START_OUTSIDE) => return start_doma(),
        _ => {}
    }
    let work: Arc<dyn Work> = match pretended() {
        Some(pretended) => Arc::new(pretended),
        None => {
            if !without::is_wayland(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty())) {
                return without::say();
            }
            let (Some(session), Ok(image)) = (Real::new(), image()) else {
                return refuse("This copy isn't complete. Download Try Doma again.");
            };
            Arc::new(Here {
                image,
                places: Places::here(),
                session: Arc::new(session),
            })
        }
    };
    // Every other desktop: it may draw no frame, or one that looks like nothing in this window.
    let own_frame = std::env::var_os("DOMA_FOREIGN").is_some_and(|value| value == "1");
    doma_toolkit::run(APP, move |_, cx| Try::new(work, own_frame, cx))
}

fn refuse(why: &str) -> ExitCode {
    eprintln!("doma-try: {why}");
    ExitCode::FAILURE
}

/// The image that belongs to this program, from the folder that the packages put both into.
fn image() -> Result<Image, String> {
    let folder = std::env::var_os("DOMA_TRY").ok_or("DOMA_TRY isn't set.")?;
    Image::read(Path::new(&folder))
}

/// Leaves the session of the person who started this, or signing out would end this, too.
fn outside() -> ExitCode {
    let mut run = Command::new("systemd-run");
    run.args(["--scope", "--quiet", "--collect", "--slice=system.slice"]);
    let name = format!("--unit=doma-try-{}", std::process::id());
    run.arg(name).arg("--").arg(myself()).arg(START_OUTSIDE);
    refuse(&format!("systemd-run: {}", run.exec()))
}

fn start_doma() -> ExitCode {
    if !rustix::process::geteuid().is_root() {
        return refuse("Only root can do this.");
    }
    let (Some(power), Ok(image)) = (Real::new(), image()) else {
        return refuse("This copy isn't complete.");
    };
    let stop = Stop::default();
    listen_for_signals(&stop);
    let (from, to) = (std::io::stdin(), std::io::stdout());
    let start = Start {
        power: Arc::new(power),
        places: Places::here(),
        image,
        stop,
        patience: PATIENCE,
    };
    match start.serve(from, to) {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

/// Whoever ends this also gets back a computer that has nothing of Doma in its memory.
fn listen_for_signals(stop: &Stop) {
    use tokio::signal::unix::{SignalKind, signal};
    let _inside = doma_toolkit::enter_runtime();
    for kind in [
        SignalKind::terminate(),
        SignalKind::interrupt(),
        SignalKind::hangup(),
    ] {
        let Ok(mut signal) = signal(kind) else {
            continue;
        };
        let stop = stop.clone();
        // Signing out can send the last one to everybody who was started from a terminal. It means nothing here.
        let counts = kind != SignalKind::hangup();
        tokio::spawn(async move {
            while signal.recv().await.is_some() {
                if counts {
                    stop.now();
                }
            }
        });
    }
}

/// On a virtual screen, this uses a computer that isn't there: `doma-try secure-boot` is one of the [`fake::scenario`]s.
fn pretended() -> Option<Pretended> {
    std::env::var_os("DOMA_SCREEN")?;
    let name = std::env::args().nth(1).unwrap_or_else(|| "fine".into());
    let computer = fake::scenario(&name).unwrap_or_else(fake::laptop);
    Some(Pretended {
        pace: Duration::from_millis(300),
        ..Pretended::new(computer)
    })
}
