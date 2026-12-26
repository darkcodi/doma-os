//! `xdg-decoration` and KDE's older protocol: every window gets Doma's title bar, so an app is always told to draw none.
//!
//! An app that ignores both shows two title bars. That is known and accepted.

use std::cell::Cell;

use smithay::{
    reexports::{
        wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
        wayland_protocols_misc::server_decoration::server::{
            org_kde_kwin_server_decoration::{Mode as KdeMode, OrgKdeKwinServerDecoration},
            org_kde_kwin_server_decoration_manager::Mode as KdeDefault,
        },
        wayland_server::{DisplayHandle, WEnum, protocol::wl_surface::WlSurface},
    },
    wayland::{
        compositor::with_states,
        shell::{
            kde::decoration::{KdeDecorationHandler, KdeDecorationState},
            xdg::{ToplevelSurface, decoration::XdgDecorationHandler},
        },
    },
};

use crate::state::State;

pub(super) fn announce(display: &DisplayHandle) -> KdeDecorationState {
    KdeDecorationState::new::<State>(display, KdeDefault::Server)
}

/// Asks for no title bar. Sent with the first configure, or right away if that has already happened.
fn insist(toplevel: &ToplevelSurface) {
    toplevel.with_pending_state(|state| state.decoration_mode = Some(Mode::ServerSide));
    if toplevel.is_initial_configure_sent() {
        toplevel.send_pending_configure();
    }
}

impl XdgDecorationHandler for State {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        insist(&toplevel);
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, _: Mode) {
        // The protocol wants an answer to every request, also if it is the same as before.
        toplevel.with_pending_state(|state| state.decoration_mode = Some(Mode::ServerSide));
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        insist(&toplevel);
    }

    fn decoration_destroyed(&mut self, _: ToplevelSurface) {}
}

/// The app behind this surface has heard twice that it should draw no title bar.
struct Told(Cell<bool>);

impl KdeDecorationHandler for State {
    fn kde_decoration_state(&self) -> &KdeDecorationState {
        &self.protocols.kde_decoration
    }

    fn request_mode(
        &mut self,
        surface: &WlSurface,
        decoration: &OrgKdeKwinServerDecoration,
        mode: WEnum<KdeMode>,
    ) {
        // An app that asks for its own title bar is told once more. Most then agree by asking for ours, and Firefox asks for
        // its own again. Answering any of that would go back and forth forever.
        let told = with_states(surface, |states| {
            let told = states.data_map.get_or_insert(|| Told(Cell::new(false)));
            told.0.replace(true)
        });
        if !told && mode != WEnum::Value(KdeMode::Server) {
            decoration.mode(KdeMode::Server);
        }
    }
}
