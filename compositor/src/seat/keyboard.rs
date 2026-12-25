//! Keys: shortcuts, the tap on `Super`, layouts, and which surface they go to.

use smithay::{
    backend::input::{InputTime, KeyState, Keycode},
    input::keyboard::{FilterResult, Keysym, KeysymHandle, ModifiersState},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, SERIAL_COUNTER, Serial},
};

use super::{
    NoSuchLayout,
    shortcuts::{BuiltIn, Combo, Held, Match},
};
use crate::{notice::Notice, options::Keyboard, scene::Item, state::State};

/// The kernel counts keys from 0, X11 and Wayland from 8.
const OFFSET: u32 = 8;

impl State {
    pub(crate) fn key(&mut self, key: u32, pressed: bool, time: InputTime) {
        if self.is_early(key, pressed, time) {
            return;
        }
        let Some(code) = key.checked_add(OFFSET).map(Keycode::new) else {
            return;
        };
        let keyboard = self.seat.keyboard.clone();
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        let held = keyboard.pressed_keys();
        let alone = held.iter().all(|other| *other == code);
        // A lock screen gets every key, and so does a window that asked for it, such as a preview of another desktop.
        let ours = !self.greeter && !self.is_covered() && !crate::thirdparty::wants_every_key(self);
        let serial = SERIAL_COUNTER.next_serial();
        let found = keyboard.input(self, code, state, serial, time, |state, modifiers, key| {
            state.understand(code, pressed, alone, ours, modifiers, key)
        });
        if let Some(Some(found)) = found {
            self.run_shortcut(found);
        }
        if std::mem::take(&mut self.seat.tapped) {
            self.tell(Notice::SuperTapped);
            self.expect_search();
        }
        if !pressed && !keyboard.modifier_state().logo {
            self.end_window_switch();
        }
    }

    /// Decides about a key while Smithay holds the keyboard. `Intercept` keeps it from the app, with the shortcut it belongs to.
    fn understand(
        &mut self,
        code: Keycode,
        pressed: bool,
        alone: bool,
        ours: bool,
        modifiers: &ModifiersState,
        key: KeysymHandle<'_>,
    ) -> FilterResult<Option<Match>> {
        let symbol = key.modified_sym();
        if !pressed {
            // The app saw Super go down, so it also sees it come up.
            self.seat.tapped = self.seat.tap.released(symbol) && ours;
            return if self.seat.swallowed.remove(&code) {
                FilterResult::Intercept(None)
            } else {
                FilterResult::Forward
            };
        }
        self.seat.tap.pressed(symbol, alone);
        let mut found =
            console(modifiers, &key).map(|number| Match::BuiltIn(BuiltIn::Console(number)));
        if self.seat.drag.is_some() && symbol == Keysym::Escape {
            found = Some(Match::BuiltIn(BuiltIn::PutBack));
        }
        if found.is_none() && ours {
            found = self.seat.shortcuts.find(&readings(modifiers, &key));
        }
        if found.is_none() {
            return FilterResult::Forward;
        }
        self.seat.swallowed.insert(code);
        FilterResult::Intercept(found)
    }

    fn run_shortcut(&mut self, found: Match) {
        match found {
            Match::Set(id) => self.tell(Notice::Shortcut(id)),
            Match::BuiltIn(BuiltIn::Console(number)) => {
                if let Some(backend) = &mut self.backend {
                    backend.switch_console(number);
                }
            }
            Match::BuiltIn(BuiltIn::PutBack) => {
                self.cancel_drag();
            }
            Match::BuiltIn(BuiltIn::NextWindow) => self.switch_window(false),
            Match::BuiltIn(BuiltIn::PreviousWindow) => self.switch_window(true),
            Match::BuiltIn(BuiltIn::Workspace(side)) => self.go_to_workspace_beside(side),
        }
    }

    /// Changes the layout of all keyboards. Apps hear about it at once.
    pub fn set_keyboard(&mut self, settings: &Keyboard) -> Result<(), NoSuchLayout> {
        let keyboard = self.seat.keyboard.clone();
        keyboard
            .set_xkb_config(self, super::xkb(settings))
            .map_err(|_| NoSuchLayout(settings.layout.clone()))?;
        keyboard.change_repeat_info(settings.rate, settings.delay);
        Ok(())
    }

    /// Goes on to the next of several layouts.
    pub fn next_layout(&mut self) {
        let keyboard = self.seat.keyboard.clone();
        keyboard.with_xkb_state(self, |mut context| context.cycle_next_layout());
    }

    /// Gives the keyboard to whoever should have it: the cover, a layer that insists, a layer that was clicked, or the active
    /// window. A menu that is open keeps it.
    pub fn update_keyboard_focus(&mut self, serial: Serial) {
        let wanted = self.keyboard_target();
        let keyboard = self.seat.keyboard.clone();
        if keyboard.current_focus() != wanted {
            keyboard.set_focus(self, wanted, serial);
        }
    }

    fn keyboard_target(&self) -> Option<WlSurface> {
        use smithay::wayland::shell::wlr_layer::{KeyboardInteractivity, Layer};

        let items = self.items();
        if self.is_covered() {
            // The display with the pointer, or any other one that has a surface.
            let near = self.displays.near(self.seat.pointer_location());
            let surface = |item: &Item| match item {
                Item::Cover { output, surface } => Some((output.clone(), surface.clone())),
                _ => None,
            };
            let surfaces: Vec<_> = items.iter().filter_map(surface).collect();
            return surfaces
                .iter()
                .find(|(output, _)| Some(output) == near)
                .or(surfaces.first())
                .map(|(_, surface)| surface.clone());
        }
        let mut clicked = None;
        for item in &items {
            let Item::Layer { layer, .. } = item else {
                continue;
            };
            let state = layer.cached_state();
            match state.keyboard_interactivity {
                KeyboardInteractivity::Exclusive
                    if matches!(state.layer, Layer::Overlay | Layer::Top) =>
                {
                    return Some(layer.wl_surface().clone());
                }
                KeyboardInteractivity::None => {}
                _ if self.focused_layer.as_ref() == Some(layer.wl_surface()) => {
                    clicked = Some(layer.wl_surface().clone());
                }
                _ => {}
            }
        }
        clicked.or_else(|| self.active_surface())
    }

    /// A layer that takes keys if it is asked to, such as Search, gets them until something else is clicked. `None` gives them
    /// back to the active window.
    pub fn focus_layer(&mut self, surface: Option<WlSurface>) {
        self.focused_layer = surface.filter(IsAlive::alive);
        self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
        self.search_is_ready();
    }
}

/// `Ctrl+Alt+F1` and so on. Works always, so that there is a way out of anything.
fn console(modifiers: &ModifiersState, key: &KeysymHandle<'_>) -> Option<i32> {
    use smithay::input::keyboard::keysyms::{
        KEY_F1, KEY_F12, KEY_XF86Switch_VT_1, KEY_XF86Switch_VT_12,
    };
    if !(modifiers.ctrl && modifiers.alt) {
        return None;
    }
    let raw = |symbol: u32| match symbol {
        KEY_XF86Switch_VT_1..=KEY_XF86Switch_VT_12 => Some(symbol - KEY_XF86Switch_VT_1 + 1),
        KEY_F1..=KEY_F12 => Some(symbol - KEY_F1 + 1),
        _ => None,
    };
    raw(key.modified_sym().raw())
        .or_else(|| key.raw_syms().first().and_then(|symbol| raw(symbol.raw())))
        .map(|number| number as i32)
}

/// How a key press can be read, the most likely way first. The same key says different things in different layouts:
///
/// 1. What is printed on it, or the Latin letter in another layout, so that `Super+B` works while writing Greek.
/// 2. What it types, without the Shift that takes: `Ctrl+Plus` is the key with `=` and `+` and Shift.
/// 3. Anything else it can type: `Super+1` is the key with `&` and `1` on a French keyboard.
fn readings(modifiers: &ModifiersState, key: &KeysymHandle<'_>) -> Vec<Combo> {
    let held = Held::from(modifiers);
    let mut ways = Vec::new();
    if let Some(printed) = key.raw_latin_sym_or_raw_current_sym() {
        ways.push(Combo { held, key: printed });
    }
    if held.shift {
        ways.push(Combo {
            held: Held {
                shift: false,
                ..held
            },
            key: key.modified_sym(),
        });
    }
    if let Ok(xkb) = key.xkb().lock() {
        let code = key.raw_code();
        let layout = xkb.active_layout().0;
        // SAFETY: the keymap is only read, on this thread and while its lock is held, and no reference to it is kept.
        let keymap = unsafe { xkb.keymap() };
        for level in 0..keymap.num_levels_for_key(code, layout) {
            for symbol in keymap.key_get_syms_by_level(code, layout, level) {
                ways.push(Combo { held, key: *symbol });
            }
        }
    }
    ways
}
