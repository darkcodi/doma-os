//! The app's way to the screen. The worker `desktop` replaces this with one that survives a new compositor.
//!
//! The compositor opens a socket for this app alone (`wp_security_context_v1`). Whoever comes through it sees no private protocol, and
//! the compositor knows which app it is.

use crate::{Extras, Room};
use anyhow::{Context, Result};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::wp::security_context::v1::client::{
    wp_security_context_manager_v1::WpSecurityContextManagerV1,
    wp_security_context_v1::WpSecurityContextV1,
};

/// The compositor takes connections for as long as this is there.
pub struct Wayland {
    socket: PathBuf,
    _open: OwnedFd,
}

impl Wayland {
    /// The app's socket, outside of the room.
    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

const NAME: &str = "wayland-0";

pub async fn open(room: &Arc<Room>, extras: &mut Extras) -> Result<Wayland> {
    let room = room.clone();
    let opened = tokio::task::spawn_blocking(move || {
        let socket = room.own_runtime.join(NAME);
        let open = listen(&room, &socket).context("The desktop doesn't take the app.")?;
        anyhow::Ok(Wayland {
            socket,
            _open: open,
        })
    });
    extras.set("WAYLAND_DISPLAY", NAME);
    opened.await?
}

struct Nobody;

fn listen(room: &Room, socket: &Path) -> Result<OwnedFd> {
    let listener = UnixListener::bind(socket)?;
    let (ours, theirs) = std::io::pipe()?;
    // The proxy for apps hides the protocol, so this goes past it if it can.
    let named = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| NAME.into());
    let stream = UnixStream::connect(room.runtime.join("doma/wayland-direct"));
    let stream = stream.or_else(|_| UnixStream::connect(room.runtime.join(named)))?;
    let connection = Connection::from_socket(stream)?;
    let (globals, mut queue) = registry_queue_init::<Nobody>(&connection)?;
    let handle = queue.handle();
    let manager: WpSecurityContextManagerV1 = globals.bind(&handle, 1..=1, ())?;
    let context = manager.create_listener(listener.as_fd(), theirs.as_fd(), &handle, ());
    context.set_sandbox_engine("os.doma.Room".into());
    context.set_app_id(room.app.clone());
    context.set_instance_id(room.run.clone());
    context.commit();
    context.destroy();
    queue.roundtrip(&mut Nobody)?;
    Ok(ours.into())
}

impl Dispatch<WlRegistry, GlobalListContents> for Nobody {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as wayland_client::Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(Nobody: WpSecurityContextManagerV1);
delegate_noop!(Nobody: WpSecurityContextV1);
