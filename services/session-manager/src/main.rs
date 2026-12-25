//! `doma-session-manager`: see the library.

use anyhow::{Context, Result, bail};
use clap::Parser;
use doma_session_manager::journal;
use doma_session_manager::process::Environment;
use doma_session_manager::session::{self, Mode, Options};
use std::ffi::OsString;
use std::io::IsTerminal;
use std::os::fd::{BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Starts the parts of a Doma session and keeps them running.
///
/// Without options, it is the session of whoever just signed in. Started inside another desktop, it opens in a window and
/// leaves everything around it alone.
#[derive(Debug, Parser)]
#[command(name = "doma-session-manager", version)]
struct Arguments {
    /// Only the compositor and the greeter, before anyone has signed in
    #[arg(long, conflicts_with = "virtual_screen")]
    greeter: bool,
    /// A screen without a monitor. Its home folder, message bus and sockets are in this folder
    #[arg(long = "virtual", value_name = "FOLDER", id = "virtual_screen")]
    virtual_screen: Option<PathBuf>,
    /// A display for a window or a virtual screen, such as 1440x900@60*1.0
    #[arg(long, value_name = "SIZE")]
    display: Vec<String>,
    /// Gets one line of JSON once everything has started
    #[arg(long, value_name = "NUMBER")]
    ready_fd: Option<RawFd>,
    /// The listening socket for `doma screen`, on a virtual screen. Without it, there is one at doma/screen.sock
    #[arg(long, value_name = "NUMBER", requires = "virtual_screen")]
    screen_fd: Option<RawFd>,
    /// A second one, for the owner of the screen alone
    #[arg(long, value_name = "NUMBER", requires = "virtual_screen")]
    screen_owner_fd: Option<RawFd>,
    /// The Doma build to start. The one this program belongs to, unless named
    #[arg(long, value_name = "FOLDER")]
    build: Option<PathBuf>,
    /// The running system, with the setup it was built from. /run/current-system, unless named
    #[arg(long, value_name = "FOLDER")]
    system: Option<PathBuf>,
    /// Where the greeter's settings are
    #[arg(
        long,
        value_name = "FOLDER",
        default_value = "/persistent",
        hide = true
    )]
    persistent: PathBuf,
    /// Where other builds may come from
    #[arg(long, value_name = "FOLDER", hide = true)]
    store: Option<PathBuf>,
    /// More options for the compositor
    #[arg(last = true)]
    compositor: Vec<OsString>,
}

fn main() -> ExitCode {
    keep_descriptors();
    let arguments = Arguments::parse();
    if on_a_covered_terminal(&arguments) {
        journal::take_over("doma-session-manager");
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("DOMA_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();
    match run(arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Whether this writes to a terminal that the desktop covers in a moment, as it does after a sign-in.
fn on_a_covered_terminal(arguments: &Arguments) -> bool {
    let elsewhere = arguments.virtual_screen.is_some() || inside_a_desktop();
    std::io::stderr().is_terminal() && (arguments.greeter || !elsewhere)
}

fn inside_a_desktop() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

fn run(arguments: Arguments) -> Result<()> {
    let mut given: Vec<RawFd> = [
        arguments.ready_fd,
        arguments.screen_fd,
        arguments.screen_owner_fd,
    ]
    .into_iter()
    .flatten()
    .collect();
    given.sort_unstable();
    if given.windows(2).any(|pair| pair[0] == pair[1]) {
        bail!("Every descriptor needs a number of its own.");
    }
    let environment: Environment = std::env::vars_os().collect();
    let mode = if arguments.greeter {
        Mode::Greeter
    } else if let Some(folder) = arguments.virtual_screen {
        Mode::Virtual(std::path::absolute(folder)?)
    } else if inside_a_desktop() {
        Mode::Window
    } else {
        Mode::Real
    };

    let build = match arguments.build {
        Some(build) => build
            .canonicalize()
            .with_context(|| format!("There is no Doma build at {}.", build.display()))?,
        None => own_build()?,
    };
    let store = match (arguments.store, &mode) {
        (Some(store), _) => Some(store.canonicalize().context("There is no such store.")?),
        (None, Mode::Real | Mode::Greeter) => Some("/nix/store".into()),
        (None, Mode::Window | Mode::Virtual(_)) => None,
    };
    let mut compositor_arguments = Vec::new();
    for display in arguments.display {
        compositor_arguments.extend(["--display".into(), display.into()]);
    }
    compositor_arguments.extend(arguments.compositor);

    let options = Options {
        mode,
        build,
        store,
        system: arguments.system,
        persistent: arguments.persistent,
        compositor_arguments,
        ready: take("--ready-fd", arguments.ready_fd)?,
        screen: take("--screen-fd", arguments.screen_fd)?,
        screen_owner: take("--screen-owner-fd", arguments.screen_owner_fd)?,
    };
    // One thread is enough, and it has to be this one: see `process::start`.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("The session can't start.")?
        .block_on(session::run(options, environment))
}

/// The build that this program is part of.
fn own_build() -> Result<PathBuf> {
    let program = std::env::current_exe().context("This program can't be found.")?;
    match program.parent() {
        Some(folder) if folder.file_name() == Some("bin".as_ref()) => {
            Ok(folder.parent().unwrap_or(Path::new("/")).to_owned())
        }
        _ => bail!("This program isn't part of a Doma build. Name one with --build."),
    }
}

/// Whatever this program inherited stays with it. Otherwise every app of the session would have it, too.
fn keep_descriptors() {
    let Ok(open) = std::fs::read_dir("/proc/self/fd") else {
        return;
    };
    let numbers: Vec<RawFd> = open
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter(|number| *number > 2)
        .collect();
    for number in numbers {
        // SAFETY: this changes a flag of a descriptor that is open, and is an error for one that isn't. Nothing else runs yet.
        let fd = unsafe { BorrowedFd::borrow_raw(number) };
        let _ = rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::CLOEXEC);
    }
}

/// Takes over a descriptor that whoever started this program has left open.
fn take(option: &str, number: Option<RawFd>) -> Result<Option<OwnedFd>> {
    let Some(number) = number else {
        return Ok(None);
    };
    let nothing = || format!("{option} {number} isn't an open descriptor.");
    if number < 3 {
        bail!(nothing());
    }
    // SAFETY: only asks the kernel whether the number is in use. An unused one is an error and nothing else.
    let borrowed = unsafe { BorrowedFd::borrow_raw(number) };
    rustix::io::fcntl_setfd(borrowed, rustix::io::FdFlags::CLOEXEC).with_context(nothing)?;
    // SAFETY: it is open, and it came from outside: this runs before the program has opened anything that it keeps. Nobody
    // else in here knows the number.
    Ok(Some(unsafe { OwnedFd::from_raw_fd(number) }))
}
