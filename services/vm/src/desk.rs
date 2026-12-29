//! A door to the desktop for one machine alone.
//!
//! The compositor opens a socket for it (`wp_security_context_v1`). Whoever comes through that is an ordinary app: it sees no private
//! protocol, and the compositor knows that it is this machine.

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::wp::security_context::v1::client::{
    wp_security_context_manager_v1::WpSecurityContextManagerV1,
    wp_security_context_v1::WpSecurityContextV1,
};

/// The rooms of isolated apps call themselves the same, so the desktop treats a machine like one of them.
const ENGINE: &str = "os.doma.Room";

/// The compositor lets nobody in any more once this is gone.
#[derive(Debug)]
pub struct Door {
    pub socket: PathBuf,
    _open: Option<OwnedFd>,
}

impl Door {
    /// `socket` is the file to make, and `app` the ID that the desktop knows the machine by.
    pub fn open(socket: &Path, app: &str) -> io::Result<Door> {
        let listener = UnixListener::bind(socket)?;
        let (ours, theirs) = io::pipe()?;
        let connection = Connection::from_socket(desktop()?).map_err(io::Error::other)?;
        let (globals, mut queue) =
            registry_queue_init::<Nobody>(&connection).map_err(io::Error::other)?;
        let handle = queue.handle();
        let manager: WpSecurityContextManagerV1 =
            globals.bind(&handle, 1..=1, ()).map_err(io::Error::other)?;
        let context = manager.create_listener(listener.as_fd(), theirs.as_fd(), &handle, ());
        context.set_sandbox_engine(ENGINE.into());
        context.set_app_id(app.into());
        context.set_instance_id(std::process::id().to_string());
        context.commit();
        context.destroy();
        queue.roundtrip(&mut Nobody).map_err(io::Error::other)?;
        Ok(Door { socket: socket.to_owned(), _open: Some(ours.into()) })
    }

    /// One that leads nowhere, for a machine whose windows nobody wants to see.
    pub fn closed(socket: &Path) -> io::Result<Door> {
        UnixListener::bind(socket)?;
        Ok(Door { socket: socket.to_owned(), _open: None })
    }
}

/// The proxy that apps come through hides the protocol, so this goes past it if it can.
fn desktop() -> io::Result<UnixStream> {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default());
    let named = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into());
    UnixStream::connect(runtime.join("doma/wayland-direct"))
        .or_else(|_| UnixStream::connect(runtime.join(named)))
}

struct Nobody;

impl Dispatch<WlRegistry, GlobalListContents> for Nobody {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(Nobody: WpSecurityContextManagerV1);
delegate_noop!(Nobody: WpSecurityContextV1);
