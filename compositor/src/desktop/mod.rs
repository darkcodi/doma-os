//! Doma's own parts: the Deskbar, Search, notifications, the wallpaper, the lock screen and the greeter, and handing the
//! session to the next compositor. Not written yet.
//!
//! The parts connect through the second Wayland socket, where [`clients::is_part`](crate::clients::is_part) is true, and speak
//! JSON lines on `desktop.sock`. What the session manager expects is in `services/session-manager/HANDOVER.md`.
//!
//! # What goes here
//!
//! [`Desktop`] keeps the state. These functions are called already, always on the thread of the compositor:
//!
//! | Function | When |
//! | --- | --- |
//! | [`start`] | Once, before the first program connects. Announce globals here, with the filter `clients::is_part` |
//! | [`listen`] | Once, with `desktop.sock`. [`Socket::open`](crate::sockets::Socket::open) opens it, [`watch`](crate::sockets::Socket::watch) reports connections |
//! | [`committed`] | A surface that isn't a window, a popup or a cursor has a new picture. Layers and lock surfaces end up here |
//! | [`notice`] | For everything that happens, see [`Notice`] |
//! | [`settled`] | At the end of every turn. Send waiting lines here |
//!
//! ## Layers
//!
//! `WlrLayerShellState::new_with_filter` and `WlrLayerShellHandler`, as in anvil. Map a surface with
//! `layer_map_for_output(output).map_layer(…)`. **[`crate::scene`] draws, finds and scales everything in that map already**,
//! with popups, and [`crate::seat`] gives it clicks and keys. In [`committed`], call `arrange()` on the map, send the first
//! configure, then `state.layout_changed()` and `state.redraw(&output)`. If the free area is different, also
//! `state.display_changed(&output)`, so that zoomed windows follow. A popup of a layer arrives as any other one.
//!
//! `on_demand` layers get the keyboard when they are clicked. Search wants it at once: `state.focus_layer(Some(surface))`.
//!
//! ## Lock and greeter
//!
//! `SessionLockManagerState` with the same filter. [`State::cover`] hides everything at once, `state.set_cover_surface(&output,
//! surface)` puts the lock screen there, `state.is_cover_shown()` says when every display shows it, and `state.uncover()` opens
//! the session. Who may do that, and what happens when the lock screen dies, is decided here. The compositor never uncovers by
//! itself. `Options::locked` has covered the session before the first frame.
//!
//! ## Shortcuts, Search and Deskbar
//!
//! `state.seat.shortcuts.set(…)` takes the list and returns what is wrong with it. [`Notice::Shortcut`] and
//! [`Notice::SuperTapped`] say what was pressed, never while the session is covered. `state.windows.wm.windows()` lists all
//! windows. To change one, use the methods of [`State`] in [`crate::windows`].
//!
//! ## The handover
//!
//! On [`Notice::Stopping`], write `state.windows.wm.save()` and `save_places()` to `Options::state`. In [`start`], read them
//! back with `Wm::restore` and `restore_places` into `state.windows.wm`, before any window opens. [`Notice::PlacesChanged`] says
//! when the places are worth writing. `main.rs` sends the line on `--ready-fd`.

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

use crate::{
    notice::Notice,
    options::{Listen, Options},
    run::StartError,
    state::State,
};

/// What this module remembers.
#[derive(Debug, Default)]
pub struct Desktop {}

pub(crate) fn start(_: &mut State, _: &Options) -> Result<(), StartError> {
    Ok(())
}

pub(crate) fn listen(_: &mut State, listen: Listen) -> Result<(), StartError> {
    if !matches!(listen, Listen::Off) {
        tracing::warn!("Nobody answers on desktop.sock in this build yet.");
    }
    Ok(())
}

pub(crate) fn committed(_: &mut State, _: &WlSurface) {}

pub(crate) fn notice(_: &mut State, _: &Notice) {}

pub(crate) fn settled(_: &mut State) {}
