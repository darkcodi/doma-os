//! An X server of its own for each app that needs one. Owned by the worker `desktop`.
//!
//! Whoever is connected to an X server sees every key and every window there. So apps in different rooms never share one.
//!
//! The server is `xwayland-satellite`, which shows the windows as those of any other app. It starts with the first connection, and
//! talks to the desktop through the room's own socket. It runs beside the room and not in it, because it has to be there for all
//! programs of the app. What the app sends could take it over, so it has a sandbox of its own: it gets the room's way to the desktop
//! and the graphics card, and nothing of the owner.

use crate::{Extras, Room};
use anyhow::{Context, Result};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::unix::AsyncFd;
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

/// In its room, each app has the first one.
const DISPLAY: &str = ":0";
const SOCKET: &str = "X0";
/// If the server ends sooner than this, whoever wanted it is turned away, instead of starting it again and again.
const TOO_SOON: Duration = Duration::from_secs(5);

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
        // It has a sandbox of its own with nothing but the store in it, where a link to it from elsewhere leads nowhere.
        satellite: real(&crate::tool("xwayland-satellite")),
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
            let ended = match start(&programs, &wayland, listener.as_raw_fd()) {
                Ok(mut server) => server.wait().await.map(|status| status.to_string()),
                Err(error) => Err(error),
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

fn start(programs: &Programs, wayland: &Path, listener: RawFd) -> std::io::Result<Child> {
    const INSIDE: &str = "/run/desktop/wayland-0";
    let mut command = Command::new(&programs.bubblewrap);
    command
        .env_clear()
        // Memory that this app shares isn't that of others, so there is a new room for that, too. X shares it with descriptors.
        .args(["--unshare-all", "--die-with-parent", "--new-session"])
        .args(["--ro-bind", "/nix/store", "/nix/store"])
        // It is the same program elsewhere, and lies in /usr there.
        .args(["--ro-bind-try", "/usr", "/usr"])
        .args(["--symlink", "usr/lib64", "/lib64"])
        .args(["--symlink", "usr/bin", "/bin"])
        .args(["--ro-bind-try", "/run/opengl-driver", "/run/opengl-driver"])
        .args(["--ro-bind-try", "/etc/fonts", "/etc/fonts"])
        .args(["--ro-bind-try", "/sys", "/sys"])
        .args(["--proc", "/proc", "--dev", "/dev"])
        .args(["--dev-bind-try", "/dev/dri", "/dev/dri"])
        .args(["--tmpfs", "/tmp", "--dir", "/run/user/0"])
        .arg("--ro-bind")
        .arg(wayland)
        .arg(INSIDE)
        .args(["--setenv", "WAYLAND_DISPLAY", INSIDE])
        .args(["--setenv", "XDG_RUNTIME_DIR", "/run/user/0"])
        .args(["--setenv", "HOME", "/tmp"])
        .arg("--setenv")
        .arg("PATH")
        .arg(beside(&programs.satellite))
        .arg("--")
        .arg(&programs.satellite)
        // Only the room can reach the socket, and the names of users say nothing in there.
        .args([DISPLAY, "-ac", "-listenfd", &listener.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // SAFETY: only a system call runs between the fork and the program, and it touches no memory.
    unsafe {
        command.pre_exec(move || match libc::fcntl(listener, libc::F_SETFD, 0) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    command.spawn()
}

fn real(program: &Path) -> PathBuf {
    program.canonicalize().unwrap_or_else(|_| program.into())
}

/// Where it looks for Xwayland, if it doesn't know that already.
fn beside(program: &Path) -> std::ffi::OsString {
    let real = real(program);
    let folder = real.parent().unwrap_or(Path::new("/usr/bin"));
    let folders = [folder, Path::new("/usr/bin")];
    std::env::join_paths(folders).unwrap_or_else(|_| "/usr/bin".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The system has its tools behind links, and the server's sandbox has only what is in the store.
    #[test]
    fn a_link_to_the_server_is_followed() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        std::fs::create_dir(folder.join("store")).unwrap();
        std::fs::write(folder.join("store/satellite"), "").unwrap();
        std::os::unix::fs::symlink("store/satellite", folder.join("tool")).unwrap();
        assert_eq!(real(&folder.join("tool")), folder.join("store/satellite"));
    }
}
