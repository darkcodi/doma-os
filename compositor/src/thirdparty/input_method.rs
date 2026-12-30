//! `zwp_text_input_v3`, `zwp_input_method_v2` and `zwp_virtual_keyboard_v1`: writing Japanese and other languages that need
//! more letters than a keyboard has.
//!
//! An app says where its text cursor is. The input method, a program such as fcitx5, takes the keys, shows a list of words
//! next to the cursor and sends the finished text. Keys it has no use for come back through a virtual keyboard.
//!
//! **An input method reads every key.** So the last two protocols are only on the socket for the parts of the desktop, and a
//! virtual keyboard only works for the program that is the input method.

use smithay::{
    backend::input::{Event, InputEvent, KeyboardKeyEvent},
    desktop::{PopupKind, PopupManager, utils::bbox_from_surface_tree},
    input::keyboard::{FilterResult, KeymapFile},
    reexports::wayland_server::{Client, DisplayHandle, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Size},
    wayland::{
        input_method::{
            InputMethodHandler, InputMethodKeyboardGrab, InputMethodManagerState, InputMethodSeat,
            PopupSurface,
        },
        text_input::{TextInputActivation, TextInputManagerState},
        virtual_keyboard::{
            VirtualKeyboardBackend, VirtualKeyboardDevice, VirtualKeyboardHandler,
            VirtualKeyboardManagerState, VirtualKeyboardSpecialEvent,
        },
    },
};

use crate::{clients::is_real_part, seat::Input, state::State};

#[derive(Debug)]
pub struct InputMethod {
    _text_input: TextInputManagerState,
    _manager: InputMethodManagerState,
    _virtual_keyboard: VirtualKeyboardManagerState,
    /// The layout of the real keyboard, while keys of a virtual one with another layout are written.
    keymap: Option<KeymapFile>,
}

impl InputMethod {
    pub(super) fn new(display: &DisplayHandle) -> Self {
        InputMethod {
            _text_input: TextInputManagerState::new::<State>(display),
            _manager: InputMethodManagerState::new::<State, _>(display, is_real_part),
            _virtual_keyboard: VirtualKeyboardManagerState::new::<State, _>(display, is_real_part),
            keymap: None,
        }
    }
}

/// Where the list of words goes: below the line that is being written, or above it if there is no room, and always whole on
/// the display.
fn beside(
    cursor: Rectangle<i32, Logical>,
    list: Size<i32, Logical>,
    display: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    let end = display.loc + display.size;
    let below = cursor.loc.y + cursor.size.h;
    let above = cursor.loc.y - list.h;
    let y = if below + list.h <= end.y || above < display.loc.y {
        below.min(end.y - list.h).max(display.loc.y)
    } else {
        above
    };
    let x = cursor.loc.x.min(end.x - list.w).max(display.loc.x);
    (x, y).into()
}

impl State {
    /// Puts the list of words next to the text cursor. It follows when the window moves.
    pub(crate) fn place_input_method_popup(&self, popup: &PopupSurface) {
        let Some(parent) = popup.get_parent() else {
            return;
        };
        let corner = self.items().iter().find_map(|item| {
            let (surface, corner) = item.root()?;
            (surface == parent.surface).then_some(corner)
        });
        let Some(corner) = corner else {
            return;
        };
        let mut cursor = popup.text_input_rectangle();
        cursor.loc += corner;
        let Some(output) = self.displays.near(cursor.loc.to_f64()) else {
            return;
        };
        let size = bbox_from_surface_tree(popup.wl_surface(), (0, 0)).size;
        popup.set_location(beside(cursor, size, crate::displays::geometry(output)) - corner);
    }

    /// Nobody but the lock screen gets a key while the session is covered, and nobody but a question while there is one.
    pub(crate) fn take_keys_from_input_method(&mut self) {
        let keyboard = self.seat.keyboard().clone();
        if keyboard.with_grab(|_, grab| grab.is::<InputMethodKeyboardGrab>()) == Some(true) {
            keyboard.unset_grab(self);
        }
    }

    /// A key of the real keyboard means what is printed on it, whatever was typed with a virtual one before.
    pub(super) fn restore_keymap(&mut self, input: &Input) {
        if !matches!(input, Input::Key { .. }) {
            return;
        }
        if let Some(keymap) = self.thirdparty.input_method.keymap.take() {
            self.use_keymap(keymap);
        }
    }

    fn use_keymap(&mut self, keymap: KeymapFile) {
        let keyboard = self.seat.keyboard().clone();
        if let Err(error) = keyboard.set_keymap_from_keymap_file(self, keymap) {
            tracing::warn!("A keyboard layout can't be used: {error}");
        }
    }

    fn use_keymap_of(&mut self, device: &VirtualKeyboardDevice) {
        let Some(keymap) = device.keymap() else {
            return;
        };
        let now = self.seat.keyboard().keymap_file();
        if now.id() == keymap.id() {
            return;
        }
        self.thirdparty.input_method.keymap.get_or_insert(now);
        self.use_keymap(keymap);
    }

    fn is_input_method(&self, client: Option<Client>) -> bool {
        let input_method = self.seat.handle().input_method().client();
        client.is_some()
            && client == input_method
            && !self.is_covered()
            // Whoever sends keys could say yes to itself.
            && !self.is_asking()
    }
}

impl InputMethodHandler for State {
    // Smithay holds the lock of the input method in all of these. Don't ask it for anything.

    fn new_popup(&mut self, popup: PopupSurface) {
        self.place_input_method_popup(&popup);
        if let Err(error) = self.popups.track_popup(PopupKind::from(popup)) {
            tracing::debug!("The list of an input method was gone before it could open: {error}");
        }
        self.layout_changed();
        self.redraw_all();
    }

    fn dismiss_popup(&mut self, popup: PopupSurface) {
        if let Some(parent) = popup.get_parent().map(|parent| parent.surface.clone()) {
            // It fails if the window is gone, and then the list is, too.
            let _ = PopupManager::dismiss_popup(&parent, &PopupKind::from(popup));
        }
        self.layout_changed();
        self.redraw_all();
    }

    fn popup_repositioned(&mut self, popup: PopupSurface) {
        self.place_input_method_popup(&popup);
        self.layout_changed();
        self.redraw_all();
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        self.windows
            .of_surface(parent)
            .and_then(|id| self.windows.window(id))
            .map(|window| window.geometry())
            .unwrap_or_default()
    }
}

impl TextInputActivation for State {}

impl VirtualKeyboardHandler for State {
    fn process_virtual_keyboard_event(&mut self, event: InputEvent<VirtualKeyboardBackend>) {
        let keyboard = self.seat.keyboard().clone();
        match event {
            InputEvent::Keyboard { event } => {
                let device = event.device();
                if !self.is_input_method(device.client()) {
                    return;
                }
                self.use_keymap_of(&device);
                let (code, state, time) = (event.key_code(), event.state(), event.time());
                let serial = SERIAL_COUNTER.next_serial();
                let grabbed = self.seat.handle().input_method().keyboard_grab_client();
                if grabbed.is_some() && grabbed == device.client() {
                    // A key it took and doesn't want. Through its own grab it would come back to it forever.
                    keyboard.input_forward_bypassing_grab(self, code, state, serial, time, true);
                } else {
                    keyboard.input_from_source(
                        device.source(),
                        self,
                        code,
                        state,
                        serial,
                        time,
                        |_, _, _| FilterResult::<()>::Forward,
                    );
                }
            }
            InputEvent::Special(VirtualKeyboardSpecialEvent::Modifiers {
                device,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            }) => {
                if self.is_input_method(device.client()) {
                    self.use_keymap_of(&device);
                    keyboard.with_xkb_state(self, |mut keys| {
                        keys.set_modifier_mask(mods_depressed, mods_latched, mods_locked, group);
                    });
                }
            }
            InputEvent::DeviceRemoved { device } => {
                keyboard.release_source(self, device.source());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_words_never_hides_the_line_or_leaves_the_display() {
        let display = Rectangle::new((100, 0).into(), (800, 600).into());
        let line = |x, y| Rectangle::new((x, y).into(), (2, 20).into());
        let list = Size::from((200, 150));
        assert_eq!(beside(line(300, 100), list, display), (300, 120).into());
        let above = beside(line(300, 550), list, display);
        assert_eq!(above, (300, 400).into(), "no room below");
        let left = beside(line(880, 100), list, display);
        assert_eq!(left, (700, 120).into(), "no room on the right");
        let huge = beside(line(300, 300), (2000, 2000).into(), display);
        assert_eq!(huge, (100, 0).into(), "its start is what counts");
    }
}
