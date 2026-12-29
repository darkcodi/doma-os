//! An X server of its own for each app that needs one. Owned by the worker `desktop`.
//!
//! Whoever is connected to an X server sees every key and every window there. So apps in different rooms never share one.
//!
//! The server is `xwayland-satellite`, which shows the windows as those of any other app. It starts with the first connection, and
//! talks to the desktop through the room's own socket. It runs beside the room and not in it, because it has to be there for all
//! programs of the app. What the app sends could take it over, so it has a sandbox of its own, see
//! [`boxed`]: it gets the room's way to the desktop and the graphics card, and nothing of the owner.

use crate::sound::boxed::{self, Boxed, Contents};
use crate::{Extras, Room};
use anyhow::{Context, Result};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::unix::AsyncFd;
use tokio::task::JoinHandle;

/// In its room, each app has the first one.
const DISPLAY: &str = ":0";
const SOCKET: &str = "X0";
/// If the server ends sooner than this, whoever wanted it is turned away, instead of starting it again and again.
const TOO_SOON: Duration = Duration::from_secs(5);

/// Whether the X server of this room runs. There is one room in each `doma-room`.
static RUNS: AtomicBool = AtomicBool::new(false);

/// Whether the X server of this room runs. It then has a connection to the desktop, also without any window.
pub fn runs() -> bool {
    RUNS.load(Ordering::Relaxed)
}

/// Lives as long as the room does.
#[derive(Debug)]
pub struct X11 {
    task: Option<JoinHandle<()>>,
}

impl Drop for X11 {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            // With it goes the server.
            task.abort();
        }
    }
}

/// Before the room is made. Adds the socket and `DISPLAY`.
///
/// `wayland` is a socket for apps in a room, outside of it. See [`crate::wayland`].
pub async fn open(room: &Arc<Room>, wayland: Option<&Path>, extras: &mut Extras) -> Result<X11> {
    let Some(wayland) = wayland else {
        return Ok(X11 { task: None });
    };
    let folder = room.folder.join("x11");
    std::fs::create_dir_all(&folder)?;
    let programs = Programs {
        bubblewrap: crate::tool("bwrap"),
        satellite: crate::tool("xwayland-satellite"),
    };
    let x11 = serve(&folder, wayland, programs)?;
    // Nobody in the room can put another socket there.
    extras.read(folder, "/tmp/.X11-unix");
    extras.set("DISPLAY", DISPLAY);
    Ok(x11)
}

#[derive(Debug)]
pub struct Programs {
    pub bubblewrap: PathBuf,
    pub satellite: PathBuf,
}

/// Listens in this folder at once, and starts nothing before somebody connects.
pub fn serve(folder: &Path, wayland: &Path, programs: Programs) -> Result<X11> {
    let path = folder.join(SOCKET);
    let listener = UnixListener::bind(&path)
        .with_context(|| format!("There can't be a socket at {}.", path.display()))?;
    listener.set_nonblocking(true)?;
    let comes = OwnedFd::from(listener.try_clone()?);
    // SAFETY: the descriptor belongs to the `AsyncFd` alone, and stays open for as long as that exists.
    let comes = unsafe { AsyncFd::register(comes) }?;
    let wayland = wayland.to_owned();
    let task = tokio::spawn(async move {
        loop {
            // The server takes the connection itself. This only sees that there is one.
            match comes.readable().await {
                Ok(mut ready) => ready.clear_ready(),
                Err(error) => return tracing::warn!("Older apps can't show windows: {error}"),
            }
            let began = Instant::now();
            let ended = match start(&programs, &wayland, &listener).await {
                Ok(mut server) => {
                    RUNS.store(true, Ordering::Relaxed);
                    let ended = server.wait().await.map(|status| status.to_string());
                    RUNS.store(false, Ordering::Relaxed);
                    ended
                }
                Err(error) => Ok(format!("{error:#}")),
            };
            if began.elapsed() < TOO_SOON {
                tracing::warn!(
                    "The X server has ended at once: {ended:?}. Older apps can't show windows"
                );
                while listener.accept().is_ok() {}
            } else {
                tracing::info!("The X server has ended: {ended:?}");
            }
        }
    });
    Ok(X11 { task: Some(task) })
}

async fn start(programs: &Programs, wayland: &Path, apps: &UnixListener) -> Result<Boxed> {
    const INSIDE: &str = "/run/desktop/wayland-0";
    let mut contents = Contents {
        program: programs.satellite.clone(),
        // Only the room can reach the socket, and the names of users say nothing in there.
        words: [DISPLAY, "-ac", "-listenfd", &boxed::SOCKET.to_string()]
            .map(Into::into)
            .into(),
        ..Contents::default()
    };
    contents
        .add(["--ro-bind-try", "/run/opengl-driver", "/run/opengl-driver"])
        .add(["--ro-bind-try", "/etc/fonts", "/etc/fonts"])
        .add(["--ro-bind-try", "/sys", "/sys"])
        .add(["--dev-bind-try", "/dev/dri", "/dev/dri"])
        .add([Path::new("--ro-bind"), wayland, Path::new(INSIDE)])
        .add(["--setenv", "WAYLAND_DISPLAY", INSIDE])
        .add([
            "--setenv".into(),
            "PATH".into(),
            beside(&programs.satellite),
        ]);
    Boxed::start(programs.bubblewrap.clone(), contents, apps).await
}

/// Where it looks for Xwayland, if it doesn't know that already.
fn beside(program: &Path) -> std::ffi::OsString {
    let real = program.canonicalize().unwrap_or_else(|_| program.into());
    let folder = real.parent().unwrap_or(Path::new("/usr/bin"));
    let folders = [folder, Path::new("/usr/bin")];
    std::env::join_paths(folders).unwrap_or_else(|_| "/usr/bin".into())
}
