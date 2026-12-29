//! `zwp_keyboard_shortcuts_inhibit_v1`: a window that gets every key, `Super` included. Previews, virtual machines and remote
//! desktops need it.
//!
//! It works while the window has the keyboard. **`Super+Escape` ends it**, until somebody comes back to the window. `Ctrl+Alt+F1`
//! and its siblings work in any case, and so does `Ctrl+Shift+Esc`, which opens Task Manager.
//!
//! An app in a sandbox can ask, and nothing comes of it.

use smithay::{
    input::keyboard::Keysym,
    reexports::wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    wayland::keyboard_shortcuts_inhibit::{
        KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
        KeyboardShortcutsInhibitorSeat,
    },
};

use crate::{clients, seat::Input, state::State, wm::WindowId};

#[derive(Debug)]
pub struct Keys {
    state: KeyboardShortcutsInhibitState,
}

impl Keys {
    pub(super) fn new(display: &DisplayHandle) -> Self {
        Keys {
            state: KeyboardShortcutsInhibitState::new::<State>(display),
        }
    }
}

impl State {
    /// An app in a sandbox gets only what is typed for its window, and never a shortcut of the desktop.
    fn may_have_every_key(&self, surface: &WlSurface) -> bool {
        surface
            .client()
            .is_some_and(|client| !clients::is_sandboxed(&client))
    }

    fn inhibitor_of(&self, surface: &WlSurface) -> Option<KeyboardShortcutsInhibitor> {
        self.seat
            .handle()
            .keyboard_shortcuts_inhibitor_for_surface(surface)
    }

    pub(super) fn focused_window_wants_every_key(&self) -> bool {
        self.seat
            .keyboard()
            .current_focus()
            .and_then(|surface| self.inhibitor_of(&surface))
            .is_some_and(|inhibitor| inhibitor.is_active())
    }

    pub(super) fn watch_the_way_out(&mut self, input: &Input) {
        let Input::Key {
            key, pressed: true, ..
        } = input
        else {
            return;
        };
        let keyboard = self.seat.keyboard();
        let escape = keyboard.keycode_for_keysym(Keysym::Escape);
        if !keyboard.modifier_state().logo || escape.map(|code| code.raw()) != key.checked_add(8) {
            return;
        }
        if let Some(inhibitor) = keyboard
            .current_focus()
            .and_then(|surface| self.inhibitor_of(&surface))
            && inhibitor.is_active()
        {
            inhibitor.inactivate();
        }
    }

    /// Somebody came back to this window, so it may have every key again.
    pub(super) fn returned_to(&mut self, id: WindowId) {
        if let Some(inhibitor) = self
            .windows
            .surface(id)
            .and_then(|surface| self.inhibitor_of(&surface))
            && !inhibitor.is_active()
            && self.may_have_every_key(inhibitor.wl_surface())
        {
            inhibitor.activate();
        }
    }
}

impl KeyboardShortcutsInhibitHandler for State {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.thirdparty.keys.state
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        if self.may_have_every_key(inhibitor.wl_surface()) {
            inhibitor.activate();
        }
    }
}
