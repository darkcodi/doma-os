//! Keys: shortcuts, the tap on `Super`, layouts, and which surface they go to.

use std::time::Duration;

use smithay::{
    backend::input::{InputTime, KeyState, Keycode},
    input::keyboard::{FilterResult, Keysym, KeysymHandle, ModifiersState, keysyms},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{IsAlive, SERIAL_COUNTER, Serial},
};

use super::{
    NoSuchLayout,
    shortcuts::{BuiltIn, Combo, Held, Match},
};
use crate::{notice::Notice, options::Keyboard, scene::Item, state::State, wm::WindowId};

/// The kernel counts keys from 0, X11 and Wayland from 8.
const OFFSET: u32 = 8;

/// How long a key for the volume or the brightness is held until it goes on by itself, and how fast it does then.
const HELD: Duration = Duration::from_millis(500);
const AGAIN: Duration = Duration::from_millis(100);

/// Keys that are about the computer and not about an app. They also work while the screen is locked.
fn is_for_the_computer(key: Keysym) -> bool {
    matches!(
        key.raw(),
        keysyms::KEY_XF86AudioRaiseVolume
            | keysyms::KEY_XF86AudioLowerVolume
            | keysyms::KEY_XF86AudioMute
            | keysyms::KEY_XF86AudioMicMute
            | keysyms::KEY_XF86AudioPlay
            | keysyms::KEY_XF86AudioPause
            | keysyms::KEY_XF86AudioStop
            | keysyms::KEY_XF86AudioNext
            | keysyms::KEY_XF86AudioPrev
            | keysyms::KEY_XF86MonBrightnessUp
            | keysyms::KEY_XF86MonBrightnessDown
    )
}

/// Those that go on while they are held.
fn goes_on(key: Keysym) -> bool {
    matches!(
        key.raw(),
        keysyms::KEY_XF86AudioRaiseVolume
            | keysyms::KEY_XF86AudioLowerVolume
            | keysyms::KEY_XF86MonBrightnessUp
            | keysyms::KEY_XF86MonBrightnessDown
    )
}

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
        if pressed && found.is_some() && keyboard.modifier_state().alt {
            // The app saw Alt go down, but not this key. Told again that Alt is held, it doesn't take it for a tap on Alt
            // alone, which opens its menus.
            keyboard.advertise_modifier_state(self);
        }
        if let Some(Some((found, goes_on))) = found {
            if let (Match::Set(id), true) = (&found, goes_on) {
                self.go_on(code, id.clone());
            }
            self.run_shortcut(found);
        }
        if let Some(symbol) = self.seat.menu_key.take() {
            self.menu_key(symbol);
        }
        if !pressed && self.seat.going_on.is_some_and(|(key, _)| key == code) {
            self.go_no_further();
        }
        if std::mem::take(&mut self.seat.tapped) {
            self.tell(Notice::SuperTapped);
            self.expect_menu();
        }
        // In the main menu, the first letter opens Search. The next one may come before the taskbar can say so.
        if std::mem::take(&mut self.seat.typed) && self.is_taskbar_menu_open() {
            self.expect_menu();
        }
        let held = keyboard.modifier_state();
        if !pressed && !held.logo && !held.alt {
            self.end_window_switch();
        }
    }

    /// Decides about a key while Smithay holds the keyboard. `Intercept` keeps it from the app, with the shortcut it belongs to
    /// and whether that goes on while the key is held.
    fn understand(
        &mut self,
        code: Keycode,
        pressed: bool,
        alone: bool,
        ours: bool,
        modifiers: &ModifiersState,
        key: KeysymHandle<'_>,
    ) -> FilterResult<Option<(Match, bool)>> {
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
        let switching = self.seat.switch.is_some();
        if (self.seat.drag.is_some() || switching) && symbol == Keysym::Escape {
            found = Some(Match::BuiltIn(BuiltIn::PutBack));
        }
        if found.is_none() && self.has_every_key() {
            self.seat.menu_key = Some(symbol);
            self.seat.swallowed.insert(code);
            return FilterResult::Intercept(None);
        }
        let locked = self.is_covered() && !self.greeter;
        if found.is_none() && (ours || locked && is_for_the_computer(symbol)) {
            found = self.seat.shortcuts.find(&readings(modifiers, &key));
        }
        let goes_on_switching = matches!(
            found,
            Some(Match::BuiltIn(
                BuiltIn::NextWindow
                    | BuiltIn::PreviousWindow
                    | BuiltIn::PutBack
                    | BuiltIn::Console(_)
            ))
        );
        if switching && !goes_on_switching && !symbol.is_modifier_key() {
            self.seat.menu_key = Some(symbol);
            self.seat.swallowed.insert(code);
            return FilterResult::Intercept(None);
        }
        if found.is_none() {
            let command = modifiers.ctrl || modifiers.alt || modifiers.logo;
            let letter = symbol.key_char().filter(|c| !c.is_control() && *c != ' ');
            self.seat.typed = !command && letter.is_some();
            return FilterResult::Forward;
        }
        self.seat.swallowed.insert(code);
        FilterResult::Intercept(found.map(|found| (found, goes_on(symbol))))
    }

    /// Repeats a shortcut until its key is let go.
    fn go_on(&mut self, code: Keycode, id: String) {
        self.go_no_further();
        let timer = Timer::from_duration(HELD);
        let held = self.loop_handle.insert_source(timer, move |_, _, state| {
            // For a keyboard that was pulled out.
            if !state.seat.keyboard.pressed_keys().contains(&code) {
                state.seat.going_on = None;
                return TimeoutAction::Drop;
            }
            state.tell(Notice::Shortcut(id.clone()));
            TimeoutAction::ToDuration(AGAIN)
        });
        match held {
            Ok(timer) => self.seat.going_on = Some((code, timer)),
            Err(error) => tracing::warn!("a key that is held does nothing more: {error}"),
        }
    }

    /// Ends what [`go_on`](State::go_on) has begun.
    fn go_no_further(&mut self) {
        if let Some((_, timer)) = self.seat.going_on.take() {
            self.loop_handle.remove(timer);
        }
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
                if !self.cancel_window_switch() {
                    self.cancel_drag();
                }
            }
            Match::BuiltIn(BuiltIn::ShowDesktop) => {
                self.leave_taskbar();
                self.toggle_desktop();
            }
            Match::BuiltIn(BuiltIn::NextWindow) => self.switch_window(false),
            Match::BuiltIn(BuiltIn::PreviousWindow) => self.switch_window(true),
            Match::BuiltIn(for_the_window) => {
                if let Some(active) = self.windows.wm.active() {
                    self.leave_taskbar();
                    self.key_for_window(for_the_window, active);
                }
            }
        }
    }

    fn key_for_window(&mut self, what: BuiltIn, id: WindowId) {
        let Some(info) = self.windows.wm.info(id) else {
            return;
        };
        match what {
            BuiltIn::CloseWindow => self.close_window(id),
            BuiltIn::WindowMenu => {
                let corner = info.content.origin();
                self.open_window_menu(id, (f64::from(corner.x), f64::from(corner.y)).into());
            }
            BuiltIn::WindowUp if !info.maximized => self.toggle_maximized(id),
            BuiltIn::WindowDown if info.maximized => self.toggle_maximized(id),
            BuiltIn::WindowDown => self.minimize_window(id),
            _ => {}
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
        if self.seat.switch.is_some() {
            return None;
        }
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
        self.menu_is_ready();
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
