//! Stands in for `doma-compositor --backend headless` in tests of screens, cases and replays.
//! Takes the same options and answers the same socket. It draws boxes and knows one app, a small copy of Explorer.

use doma_screens::fake::{FakeFiles, FakeScreen};
use doma_screens::protocol::Display;
use doma_screens::{Folders, Server, Who};
use rustix::event::{PollFd, PollFlags, poll};
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut displays = Vec::new();
    let mut sockets = Vec::new();
    let (mut session, mut ready) = (None, None);
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or(format!("{argument} needs a value."));
        match argument.as_str() {
            "--display" => displays.push(display(&value()?, displays.len())?),
            "--screen-fd" => sockets.push((socket(&value()?)?, Who::Agent)),
            "--screen-owner-fd" => sockets.push((socket(&value()?)?, Who::Owner)),
            "--backend" | "--renderer" => drop(value()?),
            // As if it were a session manager with nothing but this screen in its session.
            "--virtual" => session = Some(PathBuf::from(value()?)),
            "--ready-fd" => ready = Some(File::from(socket(&value()?)?)),
            other => return Err(format!("Unknown option {other}.")),
        }
    }
    // For tests of a compositor that doesn't start.
    if let Ok(words) = std::env::var("DOMA_FAKE_REFUSES") {
        return Err(words);
    }
    let mut screen = if displays.is_empty() {
        FakeScreen::default()
    } else {
        FakeScreen::with_displays(displays)
    };
    // As with a real app, the answer to input comes a moment later.
    screen.prompt = false;
    screen.set_environment(vec![("WAYLAND_DISPLAY".into(), "wayland-doma-0".into())]);
    screen.opens = Some(open);
    let mut server = Server::new(Folders {
        pictures: std::env::var_os("DOMA_PICTURES").map(PathBuf::from),
        logs: std::env::var_os("DOMA_LOGS").map(PathBuf::from),
    })
    .map_err(|e| e.to_string())?;
    for (socket, who) in sockets {
        server
            .adopt(socket.into(), who)
            .map_err(|e| e.to_string())?;
    }
    if let Some(folder) = session {
        let bus = format!("unix:path={}", folder.join("bus.sock").display());
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        if home != folder.join("home") {
            return Err(format!(
                "{} isn't the home folder of this session.",
                home.display()
            ));
        }
        if let Some(mut ready) = ready.take() {
            writeln!(ready, "{{\"bus\":\"{bus}\"}}").map_err(|e| e.to_string())?;
        }
    }
    loop {
        server.dispatch(&mut screen);
        if server.wants_to_quit() {
            return Ok(());
        }
        if screen.react() {
            continue;
        }
        let limit = server.deadline().map(|deadline| {
            let left = deadline.saturating_duration_since(Instant::now());
            rustix::time::Timespec {
                tv_sec: left.as_secs().cast_signed(),
                tv_nsec: left.subsec_nanos().into(),
            }
        });
        let _ = poll(
            &mut [PollFd::from_borrowed_fd(server.as_fd(), PollFlags::IN)],
            limit.as_ref(),
        );
    }
}

fn open(screen: &mut FakeScreen, app: &str, pid: u32) {
    if app != "explorer" {
        let id = screen.open(app, app, (200.0, 200.0, 400.0, 300.0), None);
        screen.change_window(id, |w| w.pid = Some(pid));
        return;
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let profile = std::env::var_os("DOMA_PROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut files = FakeFiles::new(home, profile, std::env::var("DOMA_FAKE_BUG").ok());
    files.open(screen, "~", Some(pid));
    screen.set_app(files);
}

/// A listening socket that was opened for this program before it started.
fn socket(number: &str) -> Result<OwnedFd, String> {
    let fd: i32 = number
        .parse()
        .map_err(|_| format!("{number} isn't a number."))?;
    if !std::path::Path::new(&format!("/proc/self/fd/{fd}")).exists() || fd < 3 {
        return Err(format!("There is no socket {fd}."));
    }
    // SAFETY: it is open, as we just saw, and nothing else in this program knows its number.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// `1440x900@60*1.5`, as the compositor takes it.
fn display(text: &str, nth: usize) -> Result<Display, String> {
    let wrong = || format!("\"{text}\" isn't a display such as 1440x900@60*1.0.");
    let (rest, scale) = text.split_once('*').unwrap_or((text, "1"));
    let (size, refresh) = rest.split_once('@').unwrap_or((rest, "60"));
    let (width, height) = size.split_once('x').ok_or_else(wrong)?;
    Ok(Display {
        name: format!("HEADLESS-{}", nth + 1),
        width: width.parse().map_err(|_| wrong())?,
        height: height.parse().map_err(|_| wrong())?,
        scale: scale.parse().map_err(|_| wrong())?,
        refresh: refresh.parse::<u32>().map_err(|_| wrong())? * 1000,
        ..Display::default()
    })
}
