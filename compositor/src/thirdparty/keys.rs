//! `zwp_keyboard_shortcuts_inhibit_v1`: a window that gets every key, `Super` included. Previews, virtual machines and remote
//! desktops need it.
//!
//! It works while the window has the keyboard. **`Super+Escape` ends it**, until somebody comes back to the window. `Ctrl+Alt+F1`
//! and its siblings work in any case, and so does `Ctrl+Shift+Esc`, which opens Task Manager.

use smithay::{
    input::keyboard::Keysym,
    reexports::wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    wayland::keyboard_shortcuts_inhibit::{
        KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
        KeyboardShortcutsInhibitorSeat,
    },
};

use crate::{seat::Input, state::State, wm::WindowId};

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
        inhibitor.activate();
    }
}
