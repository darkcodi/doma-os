//! More protocols for third-party apps, such as input methods, activation, locked pointers and pictures from the graphics
//! card, and starting `xwayland-satellite`. Not written yet.
//!
//! # What goes here
//!
//! One file per protocol. [`ThirdParty`] keeps Smithay's state for each of them. Announce the globals in [`start`], and
//! implement the handler traits for [`State`] in the file they belong to. `delegate_dispatch2!` in [`crate::protocols`] already
//! covers them, so nothing has to be added there.
//!
//! These functions are called already, always on the thread of the compositor:
//!
//! | Function | When | For |
//! | --- | --- | --- |
//! | [`start`] | Once, before the first program connects | Everything |
//! | [`new_surface`] | An app made a surface | Hooks before a commit: waiting for a dmabuf, explicit sync |
//! | [`wants_every_key`] | Before a shortcut is looked up | Keyboard shortcuts inhibit. A preview gets `Super`, too |
//! | [`hold_pointer`] | The pointer is about to move | Pointer constraints. `None` keeps it where it is |
//! | [`notice`] | For everything that happens, see [`Notice`] | Activation tokens, idle, the list of windows |
//! | [`x11_display`] | Once, before the session manager hears that all is ready | `xwayland-satellite` |
//!
//! | Need | Use |
//! | --- | --- |
//! | Whether the graphics card can use a dmabuf | `Backend::import` of `state.backend` |
//! | Raise a window, or only mark it | `state.activate_window(id)`, `state.windows.wm.want_attention(id)` and `state.windows_changed()` |
//! | Input method popups | `state.popups.track_popup(…)`. They are drawn and found like any other popup |
//! | Virtual keyboards and pointers | [`State::input`] |
//! | A picture of one window, for sharing it | [`crate::picture`] and [`Notice::Drew`] |
//! | A private protocol | The filter `clients::is_part` |
//!
//! [`State::input`]: crate::state::State::input

use smithay::{
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point},
    wayland::pointer_constraints::PointerConstraintsHandler,
};

use crate::{notice::Notice, options::Options, run::StartError, state::State};

/// What this module remembers.
#[derive(Debug, Default)]
pub struct ThirdParty {}

pub(crate) fn start(_: &mut State, _: &Options) -> Result<(), StartError> {
    Ok(())
}

pub(crate) fn new_surface(_: &mut State, _: &WlSurface) {}

/// Whether the window with the keyboard gets the keys that would otherwise be Doma's.
pub(crate) fn wants_every_key(_: &State) -> bool {
    false
}

/// Where the pointer may go instead of `to`.
pub(crate) fn hold_pointer(_: &mut State, to: Point<f64, Logical>) -> Option<Point<f64, Logical>> {
    Some(to)
}

pub(crate) fn notice(_: &mut State, _: &Notice) {}

/// `DISPLAY` for older apps, such as `:1`. `main.rs` passes it on to the session manager.
pub fn x11_display(_: &State) -> Option<String> {
    None
}

/// Smithay asks for this before a surface can have the pointer. Without the global, nobody can ask for a constraint. It belongs
/// into a file of its own together with that.
impl PointerConstraintsHandler for State {}
