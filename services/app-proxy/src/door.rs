//! The way to the compositor for the app in a room. The compositor has to know that whoever comes this way is in a room, and which
//! app it is: a security context says so.
//!
//! The socket of that context stays the same for as long as the room is there. Each compositor is told of it again. So an app whose
//! compositor has gone connects at once, and waits in line for the next one.

use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use rustix::fs::{Mode, OFlags, open};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::wp::security_context::v1::client::wp_security_context_manager_v1::WpSecurityContextManagerV1 as Manager;
use wayland_protocols::wp::security_context::v1::client::wp_security_context_v1::WpSecurityContextV1 as SecurityContext;

/// How the compositor recognizes one of Doma's rooms. It has the same word in `compositor/src/clients.rs`.
const ENGINE: &str = "os.doma.Room";

/// The pause after a compositor that couldn't be told, and the longest one after many of them.
const FIRST_PAUSE: Duration = Duration::from_millis(50);
const LONGEST_PAUSE: Duration = Duration::from_secs(2);

/// Lives as long as the room does.
#[derive(Debug)]
pub struct Door {
    socket: OwnedFd,
    /// Every compositor stops to listen once this is closed.
    _open: OwnedFd,
}

impl Door {
    /// Makes the socket and tells the compositor at `compositor` of it, and each one after that. `folder` is where the socket is for a
    /// moment. Nobody finds it there later.
    pub fn open(folder: &Path, compositor: PathBuf, app: String) -> Result<Door> {
        let path = folder.join(format!("doma-door-{}", std::process::id()));
        let listener = UnixListener::bind(&path)
            .with_context(|| format!("There can't be a socket at {}.", path.display()))?;
        let socket = open(&path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty());
        let _ = std::fs::remove_file(&path);
        let socket = socket.context("The way to the desktop can't be used.")?;
        listener.set_nonblocking(true)?;
        let (closes, stays_open) = std::io::pipe()?;
        let (closes, stays_open) = (OwnedFd::from(closes), OwnedFd::from(stays_open));
        std::thread::Builder::new()
            .name("door".into())
            .spawn(move || tell_each_compositor(&compositor, &app, &listener, &closes))?;
        Ok(Door {
            socket,
            _open: stays_open,
        })
    }

    /// Where the proxy connects, in place of the compositor's own socket. Only this process can.
    pub fn path(&self) -> PathBuf {
        format!("/proc/self/fd/{}", self.socket.as_raw_fd()).into()
    }
}

fn tell_each_compositor(compositor: &Path, app: &str, listener: &UnixListener, closes: &OwnedFd) {
    let mut failures = 0;
    loop {
        match tell(compositor, app, listener, closes) {
            Ok(()) => {
                failures = 0;
                tracing::info!("The compositor has gone. The room waits for the next one");
            }
            Err(error) => {
                if failures == 0 {
                    tracing::warn!("The compositor doesn't take in this room: {error}");
                }
                let pause = FIRST_PAUSE.saturating_mul(1 << failures.min(10));
                failures += 1;
                std::thread::sleep(pause.min(LONGEST_PAUSE));
            }
        }
    }
}

/// Returns once this compositor has gone.
fn tell(
    compositor: &Path,
    app: &str,
    listener: &UnixListener,
    closes: &OwnedFd,
) -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::from_socket(UnixStream::connect(compositor)?)?;
    let (globals, mut queue) = registry_queue_init::<Told>(&connection)?;
    let handle = queue.handle();
    let manager: Manager = globals.bind(&handle, 1..=1, ())?;
    let context = manager.create_listener(listener.as_fd(), closes.as_fd(), &handle, ());
    context.set_sandbox_engine(ENGINE.into());
    context.set_app_id(app.into());
    context.commit();
    context.destroy();
    queue.roundtrip(&mut Told)?;
    // Nothing else comes, so this ends with the compositor.
    while queue.blocking_dispatch(&mut Told).is_ok() {}
    Ok(())
}

struct Told;

impl Dispatch<WlRegistry, GlobalListContents> for Told {
    fn event(
        _: &mut Told,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Told>,
    ) {
    }
}

delegate_noop!(Told: Manager);
delegate_noop!(Told: SecurityContext);

/// Ends this process once nobody holds the other end of its standard input any more. That is the room, however it ends.
pub fn end_with_the_room() -> io::Result<()> {
    std::thread::Builder::new()
        .name("end".into())
        .spawn(|| {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            std::process::exit(0);
        })
        .map(drop)
}
