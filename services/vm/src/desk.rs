//! A door to the desktop for one machine alone.
//!
//! It is the same as that of a room: `doma-app-proxy --room` stays while the desktop is replaced, and comes to the compositor through a
//! security context. So a machine's windows are those of an ordinary isolated app. The compositor holds back what others have copied,
//! and nobody answers for a machine, so it gets the clipboard only when somebody presses the keys for that.

use std::io::{self, BufRead, BufReader};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Nobody comes in any more once this is gone.
#[derive(Debug)]
pub struct Door {
    pub socket: PathBuf,
    proxy: Option<Child>,
}

impl Door {
    /// `socket` is the file to make, and `app` the ID that the desktop knows the machine by.
    pub fn open(socket: &Path, app: &str) -> io::Result<Door> {
        let program = doma_beside::program()?.with_file_name("doma-app-proxy");
        let (ready, tells) = io::pipe()?;
        let tells = OwnedFd::from(tells);
        let number = tells.as_raw_fd();
        let mut command = Command::new(program);
        command
            .arg("--listen")
            .arg(socket)
            .arg("--compositor")
            .arg(desktop())
            .args(["--room", app, "--ready-fd", &number.to_string()])
            // It ends with this, also if this program is ended.
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        // SAFETY: one call that is allowed between fork and exec, about a descriptor that is open.
        unsafe { command.pre_exec(move || crate::cable::keep(number)) };
        let proxy = Some(command.spawn()?);
        let door = Door {
            socket: socket.to_owned(),
            proxy,
        };
        drop(tells);
        let mut line = String::new();
        BufReader::new(ready).read_line(&mut line)?;
        let said: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
        if said["pid"].is_u64() {
            return Ok(door);
        }
        let why = said["failed"].as_str().unwrap_or("its proxy has stopped");
        Err(io::Error::other(format!(
            "there is no way to the desktop: {why}"
        )))
    }

    /// One that leads nowhere, for a machine whose windows nobody wants to see.
    pub fn closed(socket: &Path) -> io::Result<Door> {
        UnixListener::bind(socket)?;
        Ok(Door {
            socket: socket.to_owned(),
            proxy: None,
        })
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        if let Some(proxy) = &mut self.proxy {
            let _ = proxy.kill();
            let _ = proxy.wait();
        }
    }
}

/// The compositor's own socket. The usual one for apps belongs to the proxy of the session, which knows nothing of rooms.
fn desktop() -> PathBuf {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default());
    let direct = runtime.join("doma/wayland-direct");
    if direct.exists() {
        return direct;
    }
    runtime.join(std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into()))
}
