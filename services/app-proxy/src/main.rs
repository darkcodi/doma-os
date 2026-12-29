//! The program itself. The session manager starts it with the socket that apps connect to.

use std::fs::File;
use std::io::Write;
use std::mem::MaybeUninit;
use std::os::fd::{BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{ArgGroup, Parser};
use doma_app_proxy::door::{self, Door};
use doma_app_proxy::proxy::Proxy;
use rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};
use rustix::net::sockopt::socket_acceptconn;

/// Keeps third-party apps connected while Doma's compositor is replaced
#[derive(Debug, Parser)]
#[command(version, group(ArgGroup::new("apps").required(true)))]
struct Arguments {
    /// The listening socket for apps, as the number of an open descriptor
    #[arg(long, value_name = "NUMBER", group = "apps")]
    listen_fd: Option<RawFd>,
    /// Makes the socket for apps at this path. For trying things out
    #[arg(long, value_name = "PATH", group = "apps")]
    listen: Option<PathBuf>,
    /// Where the compositor listens
    #[arg(long, value_name = "PATH")]
    compositor: PathBuf,
    /// Serves the app in a room, which the compositor knows by this ID from then on. Ends with its standard input
    #[arg(long, value_name = "ID")]
    room: Option<String>,
    /// Takes one line as soon as apps can connect
    #[arg(long, value_name = "NUMBER")]
    ready_fd: Option<RawFd>,
}

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    doma_log::start("info");

    let error = match serve(&arguments) {
        Ok(()) => return ExitCode::SUCCESS,
        Err(error) => error,
    };
    tracing::error!("{error:#}");
    ExitCode::FAILURE
}

fn serve(arguments: &Arguments) -> Result<()> {
    if arguments.listen_fd.is_some() && arguments.listen_fd == arguments.ready_fd {
        bail!("--listen-fd and --ready-fd have to be different descriptors.");
    }
    // Before anything else opens a file, so that the numbers still mean what the session manager meant.
    let ready = arguments.ready_fd.map(take).transpose()?.map(File::from);
    let started = listener(arguments).and_then(|listener| {
        let retires = retirement().context("The session manager can't be heard.")?;
        let door = door(arguments)?;
        let compositor = match &door {
            Some(door) => door.path(),
            None => arguments.compositor.clone(),
        };
        let proxy =
            Proxy::new(listener, compositor, retires).context("The sockets can't be watched.")?;
        Ok((proxy, door))
    });
    let line = match &started {
        Ok(_) => serde_json::json!({ "pid": std::process::id(), "retires": true }),
        Err(error) => serde_json::json!({ "failed": format!("{error:#}") }),
    };
    if let Some(mut ready) = ready
        && let Err(error) = writeln!(ready, "{line}")
    {
        tracing::warn!("The session manager didn't get the news: {error}");
    }
    let (mut proxy, _door) = started?;
    proxy.run().context("Apps can't be served any more.")
}

/// The app in a room comes to the compositor on a way of its own.
fn door(arguments: &Arguments) -> Result<Option<Door>> {
    let Some(app) = &arguments.room else {
        return Ok(None);
    };
    door::end_with_the_room()?;
    let folder = arguments.listen.as_deref().and_then(Path::parent);
    let folder = folder.context("A room needs the path of its socket, with --listen.")?;
    Door::open(folder, arguments.compositor.clone(), app.clone()).map(Some)
}

/// There is something to read here once the session manager says that another proxy takes the new apps: `SIGUSR1`.
fn retirement() -> std::io::Result<OwnedFd> {
    let mut signals = MaybeUninit::uninit();
    // SAFETY: the first call fills the set, and the others only read or change it. The new descriptor belongs to nobody else.
    unsafe {
        libc::sigemptyset(signals.as_mut_ptr());
        libc::sigaddset(signals.as_mut_ptr(), libc::SIGUSR1);
        let signals = signals.as_ptr();
        // Otherwise it would end this process.
        if libc::sigprocmask(libc::SIG_BLOCK, signals, std::ptr::null_mut()) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        match libc::signalfd(-1, signals, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) {
            -1 => Err(std::io::Error::last_os_error()),
            number => Ok(OwnedFd::from_raw_fd(number)),
        }
    }
}

fn listener(arguments: &Arguments) -> Result<UnixListener> {
    let listener = match (arguments.listen_fd, &arguments.listen) {
        (Some(number), _) => {
            let socket = take(number)?;
            if !matches!(socket_acceptconn(&socket), Ok(true)) {
                bail!(
                    "Descriptor {number} isn't a listening socket. The session manager has to pass one that is."
                );
            }
            UnixListener::from(socket)
        }
        (None, Some(path)) => bind(path)?,
        (None, None) => bail!("Name the socket for apps, with --listen-fd or --listen."),
    };
    // Waiting for one app would stop all others.
    listener
        .set_nonblocking(true)
        .context("The socket for apps can't be used.")?;
    Ok(listener)
}

/// Makes a socket for apps, and clears away one that nobody listens to any more.
fn bind(path: &Path) -> Result<UnixListener> {
    if UnixStream::connect(path)
        .is_err_and(|error| error.kind() == std::io::ErrorKind::ConnectionRefused)
    {
        // If this fails, the next step says what is wrong.
        let _ = std::fs::remove_file(path);
    }
    UnixListener::bind(path).with_context(|| {
        format!(
            "The socket {} can't be made. Choose a path that isn't in use.",
            path.display()
        )
    })
}

/// Takes over a descriptor that this program was started with.
fn take(number: RawFd) -> Result<OwnedFd> {
    let problem =
        || format!("Descriptor {number} isn't open. The session manager has to pass one that is.");
    if number <= 2 {
        bail!(problem());
    }
    // SAFETY: only borrowed to ask whether it is open. If it isn't, the kernel says so.
    let borrowed = unsafe { BorrowedFd::borrow_raw(number) };
    fcntl_getfd(borrowed).with_context(problem)?;
    fcntl_setfd(borrowed, FdFlags::CLOEXEC).with_context(problem)?;
    // SAFETY: it is open, as just checked, and was passed to this program for this purpose. Each argument is taken once
    // and before this program opens anything itself, so nobody else owns the number.
    Ok(unsafe { OwnedFd::from_raw_fd(number) })
}
