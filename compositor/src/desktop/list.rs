//! The list at a field of Firefox: `apps/keys-desk`.
//!
//! It is a layer over everything that never has the keyboard, so the field in Firefox keeps it, and typing goes on. But a list wants the
//! arrows, `Enter` and `Escape`, and **a choice in it gives a password away.** If Firefox passed these keys on, every program that talks to
//! it could press them. So they go from here to the list, on `desktop.sock`, and only if a real keyboard has them.
//!
//! Everything else that somebody types belongs to Firefox and ends the list, and so do a click beside it and another window. From then on,
//! Firefox has all keys again, also if the list takes a moment to go.

use doma_desktop::{Front, ListKey, Rect, ToProgram};
use smithay::{
    backend::input::InputEvent,
    desktop::LayerSurface,
    input::keyboard::{Keysym, ModifiersState},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
};

use crate::{clients, displays::geometry, seat::Owner, seat::Under, state::State, wm::WindowId};

/// What it calls itself. Only parts of the desktop have layers.
const LIST: &str = "keys-list";
/// The app that has it. Its window about a passkey is an ordinary one with the keyboard, and a click in there signs somebody in at a website.
const DESK: &str = "keys-desk";

#[derive(Debug, Default)]
pub(super) struct List {
    /// This one gets no key any more.
    left: Option<WlSurface>,
    /// The key that is about to come is from a keyboard that a program has made.
    by_program: bool,
}

impl State {
    fn list(&self) -> Option<LayerSurface> {
        let mut layers = self.shown_layers();
        layers.find(|layer| layer.namespace() == LIST)
    }

    pub(crate) fn is_list(&self, surface: &WlSurface) -> bool {
        self.list().is_some_and(|list| list.wl_surface() == surface)
    }

    fn tell_list(&mut self, list: &LayerSurface, key: ListKey) {
        let client = list.wl_surface().client();
        let pid = client.and_then(|client| clients::pid(&client));
        if let Some(pid) = pid.and_then(|pid| u32::try_from(pid).ok()) {
            let line = ToProgram::ListKey { key };
            self.desktop.lines.send_to(pid, &line);
        }
    }

    /// Whether this key that goes down is for the list. If it is for somebody else, the list goes.
    pub(crate) fn is_for_list(&mut self, held: &ModifiersState, symbol: Keysym) -> bool {
        let Some(list) = self.list() else {
            return false;
        };
        if symbol.is_modifier_key() {
            return false;
        }
        let key = match symbol {
            _ if held.ctrl || held.alt || held.logo || held.shift => ListKey::Away,
            Keysym::Up | Keysym::KP_Up => ListKey::Up,
            Keysym::Down | Keysym::KP_Down => ListKey::Down,
            Keysym::Return | Keysym::KP_Enter => ListKey::Enter,
            Keysym::Escape => ListKey::Escape,
            _ => ListKey::Away,
        };
        if key == ListKey::Away {
            self.leave_list();
            return false;
        }
        // A program can't choose. Its keys go where they always go.
        if self.desktop.list.by_program
            || self.desktop.list.left.as_ref() == Some(list.wl_surface())
        {
            return false;
        }
        self.tell_list(&list, key);
        true
    }

    fn is_passkey(&self, id: WindowId) -> bool {
        let client = self.windows.surface(id).and_then(|one| one.client());
        self.windows.info(id).is_some_and(|info| &*info.app == DESK)
            && client.is_some_and(|client| clients::is_part(&client))
    }

    /// Whether this key would answer the question about a passkey, and a program has made the keyboard.
    pub(crate) fn is_a_false_answer(&self) -> bool {
        let active = self.windows.wm.active();
        self.desktop.list.by_program && active.is_some_and(|id| self.is_passkey(id))
    }

    /// Somebody goes on with something else.
    pub(crate) fn leave_list(&mut self) {
        let Some(list) = self.list() else {
            return;
        };
        let surface = list.wl_surface();
        if self.desktop.list.left.as_ref() != Some(surface) {
            self.desktop.list.left = Some(surface.clone());
            self.tell_list(&list, ListKey::Away);
        }
    }

    /// Whether this press would hit the list or the window about a passkey. Where a finger or a pen goes down is known only afterwards, so
    /// those always could.
    pub(crate) fn is_answer_under_pointer<B: smithay::backend::input::InputBackend>(
        &self,
        event: &InputEvent<B>,
    ) -> bool {
        match event {
            InputEvent::PointerButton { .. } => match self.under(self.seat.pointer_location()) {
                Under::Surface { of, .. } => match of {
                    Owner::Layer(root) => self.is_list(&root),
                    Owner::Window(id) => self.is_passkey(id),
                    Owner::Cover => false,
                },
                _ => false,
            },
            InputEvent::TouchDown { .. } | InputEvent::TabletToolTip { .. } => {
                let windows = self.windows.wm.windows_of(DESK);
                self.list().is_some() || windows.into_iter().any(|id| self.is_passkey(id))
            }
            _ => false,
        }
    }

    /// Remembers whether the next key is one that somebody has pressed.
    pub fn next_key_is_by_program(&mut self, yes: bool) {
        self.desktop.list.by_program = yes;
    }

    /// What is in front, and where a list goes there.
    pub(super) fn front(&self) -> Front {
        let window = self.windows.wm.active();
        let window = window.and_then(|id| self.windows.wm.info(id));
        let window = window.map(|info| self.describe_window(&info));
        let pointer = self.seat.pointer_location();
        let display = self.display_in_use();
        let (display, scale) = display.map_or((Rect::default(), 1.0), |output| {
            let area = geometry(&output);
            let area = Rect {
                x: area.loc.x.into(),
                y: area.loc.y.into(),
                width: area.size.w.into(),
                height: area.size.h.into(),
            };
            (area, output.current_scale().fractional_scale())
        });
        Front {
            window,
            pointer: (pointer.x, pointer.y),
            display,
            scale,
        }
    }
}
