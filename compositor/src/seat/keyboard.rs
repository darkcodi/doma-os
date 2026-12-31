//! Keys: shortcuts, the taps on `Super` and `Ctrl`, layouts, and which surface they go to.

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

use doma_profile::NextLayout;

use super::{
    May, NoSuchLayout,
    shortcuts::{BuiltIn, Combo, Held, Match},
};
use crate::{notice::Notice, options::Keyboard, scene::Item, state::State, wm::WindowId};

/// The kernel counts keys from 0, X11 and Wayland from 8.
const OFFSET: u32 = 8;

/// How long a key for the volume or the brightness is held until it goes on by itself, and how fast it does then.
const HELD: Duration = Duration::from_millis(500);
const AGAIN: Duration = Duration::from_millis(100);

/// Keys that are about the computer and not about an app. They also work while the screen is locked. None of them opens
/// anything or shows what is private.
fn is_for_the_computer(key: Keysym) -> bool {
    // Those that Smithay has no name for.
    const RADIOS: u32 = 0x1008_ffb5;
    const BRIGHTNESS_MIN: u32 = 0x1008_1250;
    const BRIGHTNESS_MAX: u32 = 0x1008_1251;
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
            | keysyms::KEY_XF86AudioForward
            | keysyms::KEY_XF86AudioRewind
            | keysyms::KEY_XF86MonBrightnessUp
            | keysyms::KEY_XF86MonBrightnessDown
            | BRIGHTNESS_MIN
            | BRIGHTNESS_MAX
            | keysyms::KEY_XF86KbdBrightnessUp
            | keysyms::KEY_XF86KbdBrightnessDown
            | keysyms::KEY_XF86KbdLightOnOff
            | keysyms::KEY_XF86TouchpadToggle
            | keysyms::KEY_XF86TouchpadOn
            | keysyms::KEY_XF86TouchpadOff
            | keysyms::KEY_XF86Sleep
            | keysyms::KEY_XF86WLAN
            | keysyms::KEY_XF86Bluetooth
            | RADIOS
    )
}

/// Those that go on while they are held.
fn goes_on(key: Keysym) -> bool {
    matches!(
        key.raw(),
        keysyms::KEY_XF86AudioRaiseVolume
            | keysyms::KEY_XF86AudioLowerVolume
            | keysyms::KEY_XF86AudioForward
            | keysyms::KEY_XF86AudioRewind
            | keysyms::KEY_XF86MonBrightnessUp
            | keysyms::KEY_XF86MonBrightnessDown
            | keysyms::KEY_XF86KbdBrightnessUp
            | keysyms::KEY_XF86KbdBrightnessDown
    )
}

/// The power button of the computer, or of a keyboard.
const POWER: Keysym = Keysym::XF86_PowerOff;

/// `KEY_PRINT`, for printing what an app shows. xkb gives it the same symbol as the key that takes a picture of the screen,
/// `KEY_SYSRQ`.
const PRINT_THIS: u32 = 210;

/// Which keys can be shortcuts at the moment.
#[derive(Clone, Copy)]
struct Ours {
    keys: bool,
    power: bool,
    /// Going on to the next layout. A password is typed on a lock screen, too.
    layout: bool,
}

/// A key that goes down or up.
#[derive(Clone, Copy)]
struct Stroke {
    code: Keycode,
    pressed: bool,
    /// How many other ones are held.
    others: usize,
    time: InputTime,
}

/// A key press that is a shortcut.
struct Found {
    what: Match,
    key: Keysym,
    /// It goes before everything that is open, see [`is_a_way_out`].
    first: bool,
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
        let others = held.iter().filter(|other| **other != code).count();
        let before = keyboard.modifier_state();
        // A lock screen gets every key, and so does a window that asked for it, such as a preview of another desktop.
        let shares = !crate::thirdparty::wants_every_key(self);
        let ours = Ours {
            keys: !self.greeter && !self.is_covered() && shares,
            layout: shares,
            power: self.has_the_button(),
        };
        let stroke = Stroke {
            code,
            pressed,
            others,
            time,
        };
        let serial = SERIAL_COUNTER.next_serial();
        let found = keyboard.input(self, code, state, serial, time, |state, modifiers, key| {
            state.understand(stroke, ours, modifiers, key)
        });
        if pressed && found.is_none() {
            let focus = keyboard.current_focus();
            if let Some(window) = focus.and_then(|surface| self.windows.of_surface(&surface)) {
                self.ask_for_answer(window);
            }
        }
        let now = keyboard.modifier_state();
        // The app saw Alt go down, but not this key. Told again that Alt is held, it doesn't take it for a tap on Alt alone, which
        // opens its menus.
        let is_beside_alt = pressed && now.alt;
        // Nobody gets the key that ends the picture. If it was Super or Alt, whoever has the keyboard by the time it is let go has to
        // hear of that, or would take what is typed next for commands.
        let is_modifier = now != before;
        if found.is_some() && (is_beside_alt || is_modifier) {
            keyboard.advertise_modifier_state(self);
        }
        if let Some(Some(found)) = found {
            self.sees_what_is_there();
            if let (Match::Set(id), true) = (&found.what, goes_on(found.key)) {
                self.go_on(code, id.clone());
            }
            if self.makes_room(&found) {
                self.run_shortcut(found.what);
            }
        }
        if let Some(symbol) = self.seat.menu_key.take() {
            self.menu_key(symbol);
        }
        if !pressed && self.seat.going_on.is_some_and(|(key, _)| key == code) {
            self.go_no_further();
        }
        if std::mem::take(&mut self.seat.goes_on) {
            self.next_layout();
        }
        // A key can change it without us: Caps Lock, or one that the layout itself has for it.
        self.tell_layouts();
        if std::mem::take(&mut self.seat.tapped) {
            self.sees_what_is_there();
            if self.windows_stay() {
                self.cancel_window_switch();
            }
            self.tell(Notice::SuperTapped);
            self.expect_menu();
        }
        if std::mem::take(&mut self.seat.tapped_twice) {
            self.show_where_the_pointer_is();
        }
        // In the main menu, the first letter opens Search. The next one may come before the taskbar can say so.
        if std::mem::take(&mut self.seat.typed) && self.is_taskbar_menu_open() {
            self.expect_menu();
        }
        let held = keyboard.modifier_state();
        if !pressed && !held.logo && !held.alt && !self.windows_stay() {
            self.end_window_switch();
        }
    }

    /// Decides about a key while Smithay holds the keyboard. `Intercept` keeps it from the app, with the shortcut it belongs to.
    fn understand(
        &mut self,
        stroke: Stroke,
        ours: Ours,
        modifiers: &ModifiersState,
        key: KeysymHandle<'_>,
    ) -> FilterResult<Option<Found>> {
        let Stroke {
            code,
            pressed,
            others,
            time,
        } = stroke;
        let symbol = key.modified_sym();
        if !pressed {
            // The app saw Super go down, so it also sees it come up.
            self.seat.tapped = self.seat.tap.released(symbol) && ours.keys;
            self.seat.tapped_twice = self.seat.twice.released(symbol, time) && ours.keys;
            self.seat.goes_on = self.seat.pair.released() && ours.layout;
            return if self.seat.swallowed.remove(&code) {
                FilterResult::Intercept(None)
            } else {
                FilterResult::Forward
            };
        }
        if self.seat.may == May::Nothing {
            self.seat.nothing_was_tapped();
            self.seat.swallowed.insert(code);
            return FilterResult::Intercept(None);
        }
        self.seat.tap.pressed(symbol, others == 0);
        self.seat.twice.pressed(symbol, others == 0, time);
        // With Shift, Alt is Meta.
        let plain = key.raw_syms().first().copied().unwrap_or(symbol);
        let wanted = self.seat.settings.next_layout;
        self.seat.pair.pressed(wanted, plain, others + 1);
        let mut found =
            console(modifiers, &key).map(|number| Match::BuiltIn(BuiltIn::Console(number)));
        // Whatever has the keyboard, it may be stuck.
        let first = is_a_way_out(modifiers, symbol) && !self.greeter && !self.is_covered();
        if found.is_none() && first {
            found = self.seat.shortcuts.find(&readings(modifiers, &key));
        }
        let switching = self.seat.switch.is_some();
        if (self.seat.drag.is_some() || switching) && symbol == Keysym::Escape {
            found = Some(Match::BuiltIn(BuiltIn::PutBack));
        }
        // A key with a picture means the same while a menu is open, and a picture of the screen can have the menu in it.
        if found.is_none()
            && self.has_every_key()
            && (has_a_picture(symbol) || symbol == Keysym::Print)
        {
            let is_free = is_for_the_computer(symbol) || symbol == POWER;
            if is_free || self.seat.menu.is_some() {
                found = self.seat.shortcuts.find(&readings(modifiers, &key));
            }
        }
        if found.is_none() && self.has_every_key() {
            self.seat.menu_key = Some(symbol);
            self.seat.swallowed.insert(code);
            return FilterResult::Intercept(None);
        }
        let locked = self.is_covered() && !self.greeter;
        if found.is_none()
            && (ours.keys || locked && is_for_the_computer(symbol) || symbol == POWER && ours.power)
            && code.raw() != PRINT_THIS + OFFSET
        {
            found = self.seat.shortcuts.find(&readings(modifiers, &key));
        }
        let next = Some(Match::BuiltIn(BuiltIn::NextLayout));
        if found.is_none() && ours.layout && !ours.keys {
            found = self.seat.shortcuts.find(&readings(modifiers, &key));
            found = found.filter(|found| Some(found) == next.as_ref());
        }
        if found == next && key.xkb().lock().is_ok_and(|xkb| xkb.layouts().count() < 2) {
            found = None;
        }
        let is_about_a_window = matches!(
            found,
            Some(Match::BuiltIn(BuiltIn::WindowUp | BuiltIn::WindowDown))
        );
        // In a part that lies over everything, they go through its list. `Super` is held in the one behind `Super+P`.
        if is_about_a_window && !switching && self.is_search_in_front() {
            found = None;
        }
        let goes_on_switching = matches!(
            found,
            Some(Match::BuiltIn(
                BuiltIn::NextWindow
                    | BuiltIn::PreviousWindow
                    | BuiltIn::PutBack
                    | BuiltIn::Windows
                    | BuiltIn::MainMenu
                    | BuiltIn::Console(_)
            ))
        );
        // What isn't about windows doesn't wait until one is chosen. While Alt is held, only the computer itself listens.
        let other = matches!(found, Some(Match::Set(_)))
            && (self.windows_stay() || is_for_the_computer(symbol) || symbol == POWER);
        if switching && !goes_on_switching && !other && !symbol.is_modifier_key() {
            self.seat.menu_key = Some(symbol);
            self.seat.swallowed.insert(code);
            return FilterResult::Intercept(None);
        }
        if found.is_none() && self.seat.may == May::BeAShortcut {
            self.seat.swallowed.insert(code);
            return FilterResult::Intercept(None);
        }
        if found.is_none() {
            let command = modifiers.ctrl || modifiers.alt || modifiers.logo;
            let letter = symbol.key_char().filter(|c| !c.is_control() && *c != ' ');
            self.seat.typed = !command && letter.is_some();
            // Before the app, which has the keyboard, and after everything that is a shortcut.
            if self.is_a_false_answer() || self.is_for_list(modifiers, symbol) {
                self.seat.swallowed.insert(code);
                return FilterResult::Intercept(None);
            }
            let focus = self.seat.keyboard.current_focus();
            if focus.is_some_and(|surface| !self.has_room(&surface, false)) {
                self.seat.swallowed.insert(code);
                return FilterResult::Intercept(None);
            }
            self.seat.typed_for_app = Some(pastes(modifiers, &key));
            return FilterResult::Forward;
        }
        self.seat.swallowed.insert(code);
        FilterResult::Intercept(found.map(|what| Found {
            what,
            key: symbol,
            first,
        }))
    }

    /// Whether a press of the power button is for the session, and not for the greeter or the lock screen, which ask
    /// themselves. A window that gets every other key doesn't get this one, and it isn't lost while a lock screen is missing. The
    /// owner can also have chosen something else than the question.
    fn has_the_button(&self) -> bool {
        let covered = self.greeter || self.is_covered();
        !covered
            || self.seat.keyboard.current_focus().is_none()
            || self.counts_always("XF86PowerOff")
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

    /// What a key with a picture opens takes the place of a menu, of Search and of the box with all windows. Returns whether
    /// there is still something to do.
    fn makes_room(&mut self, found: &Found) -> bool {
        let opens = found.first || has_a_picture(found.key) && !is_for_the_computer(found.key);
        if !opens || !matches!(found.what, Match::Set(_)) {
            return true;
        }
        self.dismiss_popups();
        self.close_window_menu();
        if self.windows_stay() || found.key == POWER {
            self.cancel_window_switch();
        }
        match found.key {
            // Search goes away by itself if it is open.
            Keysym::XF86_Search | Keysym::XF86_Assistant => true,
            // The next one in the list that this key has opened. If something else is in front, the list takes the keyboard itself.
            Keysym::XF86_Display => true,
            // Whoever sees Search in front means that, and not the window behind it.
            Keysym::XF86_Close if self.focused_layer.is_some() => {
                self.focus_layer(None);
                false
            }
            _ => {
                self.focus_layer(None);
                true
            }
        }
    }

    fn run_shortcut(&mut self, found: Match) {
        match found {
            Match::Set(id) => {
                self.lock_if_it_does(&id);
                self.tell(Notice::Shortcut(id));
            }
            Match::BuiltIn(BuiltIn::Windows) => {
                self.dismiss_popups();
                self.close_window_menu();
                self.leave_taskbar();
                self.show_windows();
            }
            Match::BuiltIn(BuiltIn::MainMenu) => {
                self.close_window_menu();
                self.cancel_window_switch();
                self.tell(Notice::SuperTapped);
                self.expect_menu();
            }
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
            Match::BuiltIn(BuiltIn::NextLayout) => self.next_layout(),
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
            // In full screen nobody would see it, and the window would come back to another place than it left.
            BuiltIn::WindowUp if info.maximized || info.fullscreen => {}
            BuiltIn::WindowUp => self.toggle_maximized(id),
            BuiltIn::WindowDown if (info.maximized || info.half.is_some()) && !info.fullscreen => {
                self.restore_window(id)
            }
            BuiltIn::WindowDown => self.minimize_window(id),
            BuiltIn::WindowHalf(half) => self.halve_window(id, half),
            BuiltIn::WindowTo(side) => self.send_window(id, side),
            _ => {}
        }
    }

    /// Changes the layouts of all keyboards and how their keys behave. Apps hear about it at once. The layout in use stays in use
    /// if it is still there, unless another one is the first now.
    pub fn set_keyboard(&mut self, settings: &Keyboard) -> Result<(), NoSuchLayout> {
        let settings = &super::with_latin(settings);
        let before = self.seat.settings.clone();
        let keyboard = self.seat.keyboard.clone();
        let locks = keyboard.modifier_state();
        let mut locks = (locks.num_lock, locks.caps_lock);
        if before.num_lock != settings.num_lock {
            locks.0 = settings.num_lock;
        }
        // With another meaning, nobody could turn it off any more.
        locks.1 &= before.options == settings.options;
        let used = self.layout_in_use();
        let used = before.layouts().get(used as usize).copied();
        let same_keys = Keyboard {
            delay: before.delay,
            rate: before.rate,
            num_lock: before.num_lock,
            next_layout: before.next_layout,
            ..settings.clone()
        } == before;
        if !same_keys {
            keyboard
                .set_xkb_config(self, super::config(settings))
                .map_err(|_| NoSuchLayout(settings.layout.clone()))?;
        }
        // Another first one is there to be typed with. Whatever else comes and goes, nobody loses the layout they type with.
        let now = settings.layouts();
        let same_first = now.first() == before.layouts().first();
        let place = now.iter().position(|layout| Some(*layout) == used);
        let place = place.filter(|_| same_first);
        self.lock_modifiers(locks, place.unwrap_or(0) as u32);
        if (before.rate, before.delay) != (settings.rate, settings.delay) {
            keyboard.change_repeat_info(settings.rate, settings.delay);
        }
        let by_space = settings.next_layout == NextLayout::SuperSpace;
        self.seat.shortcuts.set_next_layout(by_space);
        self.seat.settings = settings.clone();
        self.tell_layouts();
        Ok(())
    }

    fn layout_in_use(&mut self) -> u32 {
        let keyboard = self.seat.keyboard.clone();
        keyboard.with_xkb_state(self, |context| {
            let xkb = context.xkb().lock();
            xkb.map_or(0, |xkb| xkb.active_layout().0)
        })
    }

    /// Num Lock and Caps Lock are on or off, and this layout is in use.
    fn lock_modifiers(&mut self, (num, caps): (bool, bool), layout: u32) {
        let keyboard = self.seat.keyboard.clone();
        let now = keyboard.modifier_state().serialized;
        keyboard.with_xkb_state(self, |mut context| {
            let mut locked = now.locked;
            if let Ok(xkb) = context.xkb().lock() {
                // SAFETY: as in `readings`.
                let keymap = unsafe { xkb.keymap() };
                for (name, on) in [("Mod2", num), ("Lock", caps)] {
                    let place = keymap.mod_get_index(name);
                    if place < keymap.num_mods() {
                        locked = locked & !(1 << place) | u32::from(on) << place;
                    }
                }
            }
            context.set_modifier_mask(now.depressed, now.latched, locked, layout);
        });
    }

    /// Goes on to the next of several layouts.
    pub fn next_layout(&mut self) {
        let keyboard = self.seat.keyboard.clone();
        keyboard.with_xkb_state(self, |mut context| context.cycle_next_layout());
        self.tell_layouts();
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
            // Hold early keys until Main has a lock surface. Moving the pointer must never move the password.
            let main = self.displays.password_output()?;
            return items.iter().find_map(|item| match item {
                Item::Cover { output, surface } if output == main => Some(surface.clone()),
                _ => None,
            });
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
        keysyms::KEY_XF86Switch_VT_1..=KEY_XF86Switch_VT_12 => {
            Some(symbol - KEY_XF86Switch_VT_1 + 1)
        }
        KEY_F1..=KEY_F12 => Some(symbol - KEY_F1 + 1),
        _ => None,
    };
    raw(key.modified_sym().raw())
        .or_else(|| key.raw_syms().first().and_then(|symbol| raw(symbol.raw())))
        .map(|number| number as i32)
}

/// `Ctrl+Shift+Esc` and `Ctrl+Alt+Del`. Task Manager and the box that leads to it have to open also when a window gets every other
/// key, such as a game that hangs. Behind a lock screen they do nothing.
fn is_a_way_out(modifiers: &ModifiersState, symbol: Keysym) -> bool {
    let held = Held::from(modifiers);
    let ctrl = Held {
        ctrl: true,
        ..Held::default()
    };
    match symbol {
        Keysym::Escape => {
            held == Held {
                shift: true,
                ..ctrl
            }
        }
        Keysym::Delete => held == Held { alt: true, ..ctrl },
        _ => false,
    }
}

/// The symbols that are named `XF86…` in xkb.
fn has_a_picture(key: Keysym) -> bool {
    (0x1008_0000..=0x1008_ffff).contains(&key.raw())
}

/// Whether apps paste with this key: `Ctrl+V`, `Ctrl+Shift+V`, `Shift+Insert`, or one that has it as its picture.
fn pastes(modifiers: &ModifiersState, key: &KeysymHandle<'_>) -> bool {
    if key.modified_sym() == Keysym::XF86_Paste {
        return true;
    }
    if modifiers.alt || modifiers.logo {
        return false;
    }
    // With another alphabet, apps go by the Latin letter that is on the key, too.
    let printed = key.raw_latin_sym_or_raw_current_sym();
    match printed.unwrap_or_else(|| key.modified_sym()) {
        Keysym::v | Keysym::V => modifiers.ctrl,
        Keysym::Insert | Keysym::KP_Insert => modifiers.shift && !modifiers.ctrl,
        _ => false,
    }
}

/// How a key press can be read, the most likely way first. The same key says different things in different layouts:
///
/// 1. What is printed on it, or the Latin letter in another layout, so that `Super+B` works while writing Greek.
/// 2. What it types, without the Shift that takes: `Ctrl+Plus` is the key with `=` and `+` and Shift.
/// 3. Anything else it can type: `Super+1` is the key with `&` and `1` on a French keyboard.
///
/// A key with a picture can be several keys at once for the kernel: the one for an assistant is `Shift+Super+F23`, and xkb makes
/// a single symbol of that. Then nothing counts as held.
fn readings(modifiers: &ModifiersState, key: &KeysymHandle<'_>) -> Vec<Combo> {
    // Whatever is held, a person who presses this one means the computer.
    if key.modified_sym() == POWER {
        let held = Held::default();
        return vec![Combo { held, key: POWER }];
    }
    let held = Held::from(modifiers);
    let mut ways = Vec::new();
    let printed = key.raw_syms().first().copied();
    let meant = key.modified_sym();
    if held != Held::default() && has_a_picture(meant) && printed != Some(meant) {
        ways.push(Combo {
            held: Held::default(),
            key: meant,
        });
        return ways;
    }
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
