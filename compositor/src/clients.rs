//! The programs that are connected.
//!
//! There are two doors. Apps come through the usual one. Doma's own parts, such as the Deskbar and the lock screen, come
//! through another socket and see the private protocols as well. A global that is meant for them only is announced with a
//! filter: `|client| clients::is_part(client)`.

use std::{
    os::unix::net::UnixStream,
    sync::{Arc, Mutex, OnceLock},
};

use smithay::{
    reexports::wayland_server::{
        Client,
        backend::{ClientData, ClientId, DisconnectReason},
    },
    wayland::compositor::CompositorClientState,
};

use crate::state::State;

/// Which door a program came through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    App,
    /// A part of the desktop.
    Part,
}

/// Programs that have left and nobody has heard of yet, by their process.
pub(crate) type Left = Arc<Mutex<Vec<Option<i32>>>>;

/// What is known about a program. Smithay keeps its own notes in here, too.
#[derive(Debug)]
pub struct ClientState {
    pub kind: Kind,
    pub(crate) compositor: CompositorClientState,
    pid: OnceLock<i32>,
    left: Left,
}

impl ClientData for ClientState {
    fn initialized(&self, _: ClientId) {}

    fn disconnected(&self, _: ClientId, reason: DisconnectReason) {
        if let DisconnectReason::ProtocolError(error) = reason {
            tracing::warn!(
                pid = self.pid.get(),
                "A program broke the rules and was cut off: {error}"
            );
        }
        if let Ok(mut left) = self.left.lock() {
            left.push(self.pid.get().copied());
        }
    }
}

/// Whether it is a part of the desktop.
pub fn is_part(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.kind == Kind::Part)
}

/// Its process, from the kernel. A program can't lie about it.
pub fn pid(client: &Client) -> Option<i32> {
    client.get_data::<ClientState>()?.pid.get().copied()
}

impl State {
    /// Takes in a program that has just connected.
    pub fn add_client(&mut self, stream: UnixStream, kind: Kind) -> Option<Client> {
        let state = Arc::new(ClientState {
            kind,
            compositor: CompositorClientState::default(),
            pid: OnceLock::new(),
            left: self.left.clone(),
        });
        match self.display_handle.insert_client(stream, state.clone()) {
            Ok(client) => {
                if let Ok(credentials) = client.get_credentials(&self.display_handle) {
                    let _ = state.pid.set(credentials.pid);
                }
                Some(client)
            }
            Err(error) => {
                tracing::warn!("A program couldn't connect: {error}");
                None
            }
        }
    }
}
