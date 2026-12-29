//! `wp_security_context_v1`: Flatpak and others give the apps in their sandbox a socket of their own.
//!
//! Whoever comes through it is an ordinary app. It never sees a private protocol, and can't make a socket for others.

use smithay::{
    reexports::wayland_server::DisplayHandle,
    wayland::security_context::{
        SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
        SecurityContextState,
    },
};

use crate::{
    clients::{ClientState, Kind},
    state::State,
};

pub(super) fn announce(display: &DisplayHandle) -> SecurityContextState {
    SecurityContextState::new::<State, _>(display, |client| {
        client
            .get_data::<ClientState>()
            .is_some_and(|state| state.kind != Kind::Sandboxed)
    })
}

impl SecurityContextHandler for State {
    fn context_created(&mut self, socket: SecurityContextListenerSource, context: SecurityContext) {
        tracing::debug!(app = ?context.app_id, "A sandbox opens a socket for its app");
        let watched = self
            .loop_handle
            .insert_source(socket, move |stream, (), state| {
                state.add_sandboxed(stream, context.clone());
            });
        if let Err(error) = watched {
            tracing::warn!("An app in a sandbox can't connect: {error}");
        }
    }
}
