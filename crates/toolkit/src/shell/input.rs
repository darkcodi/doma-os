//! The pointer and the keyboard.

use std::sync::Arc;

use calloop::LoopHandle;
use smithay_client_toolkit::{
    activation::RequestData,
    data_device_manager::data_device::DataDevice,
    primary_selection::device::PrimarySelectionDevice,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keymap, Keysym, Modifiers, RawModifiers},
        pointer::{
            CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer,
        },
    },
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    protocol::{
        wl_keyboard::WlKeyboard,
        wl_pointer::{AxisSource, WlPointer},
        wl_seat::WlSeat,
        wl_surface::WlSurface,
    },
};

use wayland_protocols::wp::pointer_gestures::zv1::client::zwp_pointer_gesture_hold_v1::{
    self, ZwpPointerGestureHoldV1,
};
use wayland_protocols::wp::pointer_gestures::zv1::client::zwp_pointer_gesture_pinch_v1::{
    self, ZwpPointerGesturePinchV1,
};

use xkbcommon::xkb;

use super::{Shell, surfaces::Role};
use crate::{
    app::Keyboard,
    control::{Cursor, Input},
    event::{Key, KeyPress, Mods, MouseButton, RealKey},
    host::WinId,
};

/// The keyboard and mouse of the person at the computer.
pub(super) struct Seat {
    pub seat: WlSeat,
    keyboard: Option<WlKeyboard>,
    pointer: Option<ThemedPointer>,
    /// Says when fingers rest on the touchpad.
    resting: Option<ZwpPointerGestureHoldV1>,
    pinching: Option<ZwpPointerGesturePinchV1>,
    /// The window over which two fingers move apart, and how far they were the last time.
    pinched: Option<(WinId, f64)>,
    pub device: Option<DataDevice>,
    mods: Mods,
    /// For what a key would be with nothing held.
    keymap: Option<xkb::Keymap>,
    locks: Locks,
    /// Offers what is selected to the middle button.
    pub marking: Option<PrimarySelectionDevice>,
    /// The window the pointer is on.
    over: Option<WinId>,
}

#[derive(Default)]
struct Locks {
    caps: bool,
    num: bool,
    /// Which of the layouts is in use.
    layout: u32,
}

impl Shell {
    pub(super) fn set_cursor(&mut self, id: WinId, cursor: Cursor) {
        let Some(seat) = &self.seat else { return };
        if seat.over != Some(id) {
            return;
        }
        let icon = match cursor {
            Cursor::Default => CursorIcon::Default,
            Cursor::Text => CursorIcon::Text,
            Cursor::Pointer => CursorIcon::Pointer,
            Cursor::Cross => CursorIcon::Crosshair,
            Cursor::Move => CursorIcon::Move,
            Cursor::ResizeColumn => CursorIcon::ColResize,
            Cursor::ResizeRow => CursorIcon::RowResize,
            Cursor::ResizeDown => CursorIcon::NwseResize,
            Cursor::ResizeUp => CursorIcon::NeswResize,
            Cursor::NotAllowed => CursorIcon::NotAllowed,
            Cursor::Wait => CursorIcon::Wait,
        };
        if let Some(pointer) = &seat.pointer
            && let Err(error) = pointer.set_cursor(&self.conn, icon)
        {
            tracing::debug!("the pointer keeps its shape: {error}");
        }
    }

    pub(super) fn ask_handle(&mut self, id: WinId, asked: u64) {
        let at = self.shown(id);
        let window = at.filter(|at| matches!(self.shown[*at].role, Role::Window(_)));
        let (Some(at), Some(exporter)) = (window, &self.exporter) else {
            self.host.token(asked, String::new());
            return;
        };
        let shown = &mut self.shown[at];
        let exported = exporter.export_toplevel(&shown.surface, &self.qh, asked);
        // The one before is worth nothing from now on, and nobody asks for two at once.
        if let Some(old) = shown.exported.replace(exported) {
            old.destroy();
        }
    }

    pub(super) fn ask_token(&mut self, asked: u64) {
        let Some(activation) = &self.activation else {
            self.host.token(asked, String::new());
            return;
        };
        let seat = self
            .seat
            .as_ref()
            .and_then(|seat| Some((seat.seat.clone(), self.serial?)));
        let surface = self
            .keyboard_on
            .or(self.seat.as_ref().and_then(|seat| seat.over))
            .and_then(|id| self.shown(id))
            .map(|at| self.shown[at].surface.clone());
        activation.request_token(
            &self.qh,
            RequestData {
                app_id: Some(self.host.info.id.to_string()),
                seat_and_serial: seat,
                surface,
                udata: asked,
            },
        );
    }

    /// Tells the host which window has the keyboard. The keyboard goes from a window to its menu and back in two
    /// steps, and the window shouldn't look deserted in between.
    pub(super) fn follow_keyboard(&mut self) {
        let now = self.keyboard_on;
        let others: Vec<WinId> = self
            .host
            .wins
            .iter()
            .filter(|win| win.active && win.owner.is_none() && Some(win.id) != now)
            .map(|win| win.id)
            .collect();
        for id in others {
            self.host.set_active(id, false);
        }
        if let Some(id) = now {
            self.host.set_active(id, true);
        }
    }

    pub(super) fn press(&mut self, press: &KeyPress) {
        if let Some(id) = self.keyboard_on {
            self.host.catch_up(id);
            self.host.key(id, press);
        }
    }

    /// The window a surface belongs to. For a menu, the window it was opened in.
    fn window_of(&self, surface: &WlSurface) -> Option<WinId> {
        let id = self.shown[self.by_surface(surface)?].id;
        let win = self.host.win(id)?;
        Some(win.owner.unwrap_or(id))
    }
}

impl SeatHandler for Shell {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if self.seat.as_ref().is_some_and(|own| own.seat != seat) {
            // One person per computer.
            return;
        }
        let device = self
            .copying
            .as_ref()
            .map(|manager| manager.get_data_device(qh, &seat));
        let marking = self
            .marking
            .as_ref()
            .map(|manager| manager.get_selection_device(qh, &seat));
        let own = self.seat.get_or_insert_with(|| Seat {
            seat: seat.clone(),
            keyboard: None,
            pointer: None,
            resting: None,
            pinching: None,
            pinched: None,
            device,
            mods: Mods::NONE,
            keymap: None,
            locks: Locks::default(),
            marking,
            over: None,
        });
        match capability {
            Capability::Keyboard if own.keyboard.is_none() => {
                let events: LoopHandle<'static, Shell> = self.events.clone();
                let keyboard = self.seats.get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    events,
                    // Called while the library holds its own lock, so only note it.
                    Box::new(|shell: &mut Shell, _, event| shell.key_repeats(&event)),
                );
                self.method.use_seat(&seat, qh);
                match keyboard {
                    Ok(keyboard) => own.keyboard = Some(keyboard),
                    Err(error) => tracing::error!("The keyboard doesn't work: {error}"),
                }
            }
            Capability::Pointer if own.pointer.is_none() => {
                let surface = self.compositor.create_surface(qh);
                let pointer = self.seats.get_pointer_with_theme::<Shell, ()>(
                    qh,
                    &seat,
                    self.shm.wl_shm(),
                    surface,
                    ThemeSpec::System,
                );
                match pointer {
                    Ok(pointer) => {
                        let gestures = self.gestures.as_ref();
                        own.resting = gestures
                            .map(|gestures| gestures.get_hold_gesture(pointer.pointer(), qh, ()));
                        own.pinching = gestures
                            .map(|gestures| gestures.get_pinch_gesture(pointer.pointer(), qh, ()));
                        own.pointer = Some(pointer);
                    }
                    Err(error) => tracing::error!("The mouse doesn't work: {error}"),
                }
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        let Some(own) = self.seat.as_mut().filter(|own| own.seat == seat) else {
            return;
        };
        match capability {
            Capability::Keyboard => {
                if let Some(keyboard) = own.keyboard.take() {
                    keyboard.release();
                }
                self.keyboard_on = None;
            }
            Capability::Pointer => {
                own.pointer = None;
                if let Some(pinching) = own.pinching.take() {
                    pinching.destroy();
                }
                if let Some(resting) = own.resting.take() {
                    resting.destroy();
                }
                if let Some(over) = own.over.take() {
                    self.host.pointer_left(over);
                }
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: WlSeat) {
        if self.seat.as_ref().is_some_and(|own| own.seat == seat) {
            self.seat = None;
        }
    }
}

impl KeyboardHandler for Shell {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.keyboard_on = self.window_of(surface);
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
    ) {
        self.alt_alone = false;
        let window = self.window_of(surface);
        // The menu that is gone hung on another one, which gets the keyboard next.
        if window.is_none() && self.host.menus_open() {
            return;
        }
        // The menu may be gone already, and the keyboard with it.
        if window.is_none_or(|id| Some(id) == self.keyboard_on) {
            self.keyboard_on = None;
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.serial = Some(serial);
        self.by_person = true;
        // Keys that repeated before this one come first.
        for press in std::mem::take(&mut self.repeated) {
            self.press(&press);
        }
        self.follow_keyboard();
        let press = self.translate(&event, false);
        // Two at once aren't a single tap on Alt either.
        let is_alt = matches!(event.keysym, Keysym::Alt_L);
        self.alt_alone = is_alt && press.mods == Mods::ALT;
        self.press(&press);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key_repeats(&event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        let tapped = std::mem::take(&mut self.alt_alone) && event.keysym == Keysym::Alt_L;
        let Some(id) = self.keyboard_on else { return };
        let all_keys = self.shown(id).is_some_and(|at| self.shown[at].all_keys);
        if all_keys || self.host.hears_key_up(id) {
            self.host.catch_up(id);
            self.host.tell_focused(id, &Input::KeyUp(event.raw_code));
        }
        if tapped && !all_keys {
            self.host.catch_up(id);
            self.host.alt_tapped(id);
        }
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        layout: u32,
    ) {
        let mods = Mods {
            shift: modifiers.shift,
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            logo: modifiers.logo,
        };
        // The compositor says it again when it used a key together with Alt, such as Tab.
        if let Some(seat) = &mut self.seat {
            if seat.mods == mods {
                self.alt_alone = false;
            }
            seat.mods = mods;
            seat.locks = Locks {
                caps: modifiers.caps_lock,
                num: modifiers.num_lock,
                layout,
            };
        }
        self.host.mods = mods;
        if let Some(id) = self.keyboard_on {
            self.host.holds(id, mods);
        }
        self.host.set_keyboard(Keyboard {
            caps_lock: modifiers.caps_lock,
            layout,
            layouts: self.host.keyboard().layouts.clone(),
        });
    }

    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        keymap: Keymap<'_>,
    ) {
        let keymap = keymap.as_string();
        let layouts = layouts(&keymap);
        if let Some(seat) = &mut self.seat {
            let format = xkb::KEYMAP_FORMAT_TEXT_V1;
            let context = xkb::Context::new(xkb::CONTEXT_NO_DEFAULT_INCLUDES);
            seat.keymap = xkb::Keymap::new_from_string(&context, keymap, format, 0);
        }
        self.host.set_keyboard(Keyboard {
            layouts,
            ..self.host.keyboard().clone()
        });
    }
}

/// The names of the layouts in a keymap. XKB writes them as `name[1]="English (US)";`, and some programs as
/// `name[Group1]=`. Each has a line of its own.
fn layouts(keymap: &str) -> Arc<[String]> {
    keymap
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("name["))
        .filter_map(|rest| {
            let (group, rest) = rest.split_once(']')?;
            let is_layout = group.trim_start_matches("Group").parse::<u32>().is_ok();
            let name = rest.trim_start().strip_prefix('=')?;
            let name = name.trim_start().strip_prefix('"')?;
            let (name, _) = name.split_once('"')?;
            is_layout.then(|| name.to_string())
        })
        .collect()
}

impl Shell {
    fn key_repeats(&mut self, event: &KeyEvent) {
        // The library repeats finished compositions, such as "é". One is enough.
        let long = event
            .utf8
            .as_ref()
            .is_some_and(|text| text.chars().count() > 1);
        // A window that can't keep up shouldn't scroll on after the key is let go.
        if !long && self.repeated.len() < 4 {
            let press = self.translate(event, true);
            self.repeated.push(press);
        }
    }

    fn translate(&self, event: &KeyEvent, repeat: bool) -> KeyPress {
        let Some(seat) = &self.seat else {
            return translate(event, Mods::NONE, repeat);
        };
        let mut press = translate(event, seat.mods, repeat);
        if let Some(real) = &mut press.real {
            real.caps_lock = seat.locks.caps;
            real.num_lock = seat.locks.num;
            // Codes of XKB begin at 8.
            let symbols = seat.keymap.as_ref().map_or(&[][..], |keymap| {
                keymap.key_get_syms_by_level((event.raw_code + 8).into(), seat.locks.layout, 0)
            });
            real.plain = symbols.first().and_then(|symbol| symbol.key_char());
        }
        press
    }
}

pub(super) fn translate(event: &KeyEvent, mods: Mods, repeat: bool) -> KeyPress {
    if let Some((key, held, letter)) = command_of(event.keysym) {
        return KeyPress {
            key,
            mods: held,
            text: None,
            latin: letter,
            repeat,
            code: Some(event.raw_code),
            real: None,
        };
    }
    let symbol = event.keysym;
    let mut mods = mods;
    // Wayland tells what is held only after the key that changes it.
    match symbol {
        Keysym::Shift_L | Keysym::Shift_R => mods.shift = true,
        Keysym::Control_L | Keysym::Control_R => mods.ctrl = true,
        Keysym::Alt_L | Keysym::Alt_R | Keysym::Meta_L | Keysym::Meta_R => mods.alt = true,
        Keysym::Super_L | Keysym::Super_R => mods.logo = true,
        _ => {}
    }
    let key = match symbol {
        Keysym::Return | Keysym::KP_Enter => Key::Return,
        Keysym::Escape => Key::Escape,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Insert | Keysym::KP_Insert => Key::Insert,
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Prior | Keysym::KP_Prior => Key::PageUp,
        Keysym::Next | Keysym::KP_Next => Key::PageDown,
        Keysym::Menu => Key::Menu,
        Keysym::Shift_L
        | Keysym::Shift_R
        | Keysym::Control_L
        | Keysym::Control_R
        | Keysym::Alt_L
        | Keysym::Alt_R
        | Keysym::Meta_L
        | Keysym::Meta_R
        | Keysym::Super_L
        | Keysym::Super_R
        | Keysym::Hyper_L
        | Keysym::Hyper_R
        | Keysym::Caps_Lock
        | Keysym::Num_Lock
        | Keysym::ISO_Level3_Shift
        | Keysym::ISO_Next_Group => Key::Modifier,
        _ => {
            let number = symbol.raw();
            let first = Keysym::F1.raw();
            if (first..first + 35).contains(&number) {
                Key::F((number - first + 1) as u8)
            } else {
                match symbol.key_char().filter(|letter| !letter.is_control()) {
                    Some(letter) => Key::Char(letter.to_lowercase().next().unwrap_or(letter)),
                    None => Key::Other(number),
                }
            }
        }
    };
    let text = event
        .utf8
        .clone()
        .filter(|text| !mods.is_command() && !text.is_empty())
        .filter(|text| !text.starts_with(|letter: char| letter.is_control()));
    KeyPress {
        key,
        mods,
        text,
        latin: us_layout(event.raw_code),
        repeat,
        code: Some(event.raw_code),
        real: Some(RealKey {
            symbol: symbol.raw(),
            sign: symbol.key_char(),
            ..RealKey::default()
        }),
    }
}

/// Some keyboards have a key for a command that others need two keys for, such as copy or back. Apps know it as those two.
fn command_of(symbol: Keysym) -> Option<(Key, Mods, Option<char>)> {
    let letter = |letter: char| (Key::Char(letter), Mods::ALT, Some(letter));
    let alt = |key: Key| (key, Mods::ALT, None);
    let alone = |key: Key| (key, Mods::NONE, None);
    Some(match symbol {
        Keysym::XF86_Copy => letter('c'),
        Keysym::XF86_Cut => letter('x'),
        Keysym::XF86_Paste => letter('v'),
        Keysym::Undo => letter('z'),
        Keysym::Redo => letter('y'),
        Keysym::Find => letter('f'),
        Keysym::XF86_New => letter('n'),
        Keysym::XF86_Open => letter('o'),
        Keysym::XF86_Save => letter('s'),
        Keysym::XF86_Back => alt(Key::Left),
        Keysym::XF86_Forward => alt(Key::Right),
        Keysym::XF86_HomePage => alt(Key::Home),
        Keysym::XF86_Reload | Keysym::XF86_Refresh => alone(Key::F(5)),
        _ => return None,
    })
}

/// The letter or digit this key has on a US keyboard.
fn us_layout(code: u32) -> Option<char> {
    const ROWS: [(u32, &str); 4] = [
        (2, "1234567890"),
        (16, "qwertyuiop"),
        (30, "asdfghjkl"),
        (44, "zxcvbnm"),
    ];
    ROWS.iter().find_map(|(first, letters)| {
        let at = code.checked_sub(*first)? as usize;
        letters.chars().nth(at)
    })
}

impl PointerHandler for Shell {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some(at) = self.by_surface(&event.surface) else {
                continue;
            };
            let id = self.shown[at].id;
            // Surfaces are larger than what they show by the room for a shadow.
            let [top, _, _, left] = self.host.win(id).map_or([0; 4], |win| win.around);
            let (x, y) = (
                event.position.0 - f64::from(left),
                event.position.1 - f64::from(top),
            );
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    if let Some(seat) = &mut self.seat {
                        seat.over = Some(id);
                    }
                    // The compositor forgets the shape each time.
                    let cursor = self.host.win(id).map_or(Cursor::Default, |win| win.cursor);
                    self.set_cursor(id, cursor);
                    self.host.pointer_moved(id, x, y);
                }
                PointerEventKind::Leave { .. } => {
                    if let Some(seat) = &mut self.seat
                        && seat.over == Some(id)
                    {
                        seat.over = None;
                    }
                    self.host.pointer_left(id);
                }
                PointerEventKind::Motion { .. } => self.host.pointer_moved(id, x, y),
                PointerEventKind::Press {
                    time,
                    button,
                    serial,
                } => {
                    self.alt_alone = false;
                    self.serial = Some(serial);
                    self.by_person = true;
                    // The click may be what brought the keyboard here.
                    self.follow_keyboard();
                    if let Some(button) = to_button(button) {
                        self.host.catch_up(id);
                        self.host.pointer_moved(id, x, y);
                        self.host.pointer_pressed(id, button, time);
                    }
                }
                PointerEventKind::Release { button, serial, .. } => {
                    self.serial = Some(serial);
                    self.by_person = true;
                    if let Some(button) = to_button(button) {
                        self.host.catch_up(id);
                        self.host.pointer_released(id, button);
                    }
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    source,
                    time,
                } => {
                    // One notch of a wheel is three rows.
                    let notch = f64::from(self.host.look.size.row) * 3.0;
                    let far = |axis: smithay_client_toolkit::seat::pointer::AxisScroll| {
                        if axis.value120 != 0 {
                            f64::from(axis.value120) / 120.0 * notch
                        } else if axis.discrete != 0 {
                            f64::from(axis.discrete) * notch
                        } else {
                            axis.absolute
                        }
                    };
                    let (mut dx, mut dy) = (far(horizontal), far(vertical));
                    if self.host.mods.shift && dx == 0.0 {
                        (dx, dy) = (dy, 0.0);
                    }
                    if source != Some(AxisSource::Finger) {
                        self.host.scrolled(id, dx, dy);
                        continue;
                    }
                    if (dx, dy) != (0.0, 0.0) {
                        self.host.fingers_moved(id, dx, dy, time);
                    }
                    if horizontal.stop || vertical.stop {
                        self.host.fingers_lifted(id, time);
                    }
                }
            }
        }
    }
}

impl Dispatch<ZwpPointerGesturePinchV1, ()> for Shell {
    fn event(
        shell: &mut Shell,
        _: &ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Shell>,
    ) {
        use zwp_pointer_gesture_pinch_v1::Event as Pinch;
        let begun = match &event {
            Pinch::Begin { surface, .. } => shell.by_surface(surface),
            _ => None,
        };
        let begun = begun.map(|at| (shell.shown[at].id, 1.0));
        let Some(seat) = &mut shell.seat else { return };
        match event {
            Pinch::Begin { .. } => seat.pinched = begun,
            // It counts from where the fingers were at the beginning.
            Pinch::Update { scale, .. } => {
                if let Some((id, before)) = &mut seat.pinched {
                    let (id, by) = (*id, scale / *before);
                    *before = scale;
                    shell.host.pinched(id, by);
                }
            }
            _ => seat.pinched = None,
        }
    }
}

impl Dispatch<ZwpPointerGestureHoldV1, ()> for Shell {
    fn event(
        shell: &mut Shell,
        _: &ZwpPointerGestureHoldV1,
        event: zwp_pointer_gesture_hold_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Shell>,
    ) {
        // Whoever puts a finger on something that moves wants to hold it.
        if let zwp_pointer_gesture_hold_v1::Event::Begin { surface, .. } = event
            && let Some(at) = shell.by_surface(&surface)
        {
            let id = shell.shown[at].id;
            shell.host.stop_gliding(id);
        }
    }
}

fn to_button(code: u32) -> Option<MouseButton> {
    match code {
        0x110 => Some(MouseButton::Left),
        0x111 => Some(MouseButton::Right),
        0x112 => Some(MouseButton::Middle),
        // What mice call their buttons at the side differs, and other programs take both for the same.
        0x113 | 0x116 => Some(MouseButton::Back),
        0x114 | 0x115 => Some(MouseButton::Forward),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(keysym: Keysym, raw_code: u32, utf8: Option<&str>) -> KeyEvent {
        KeyEvent {
            time: 0,
            raw_code,
            keysym,
            utf8: utf8.map(str::to_string),
        }
    }

    #[test]
    fn letters_type_and_commands_do_not() {
        let plain = translate(&event(Keysym::O, 24, Some("O")), Mods::SHIFT, false);
        assert_eq!(plain.key, Key::Char('o'));
        assert_eq!(plain.text.as_deref(), Some("O"));
        let command = translate(&event(Keysym::o, 24, Some("\u{f}")), Mods::CTRL, false);
        assert_eq!(command.text, None);
        assert_eq!(command.latin, Some('o'));
    }

    #[test]
    fn a_key_with_a_picture_is_the_command_that_it_shows() {
        for (symbol, code, wanted) in [
            (Keysym::XF86_Copy, 133, "Alt+C"),
            (Keysym::XF86_Paste, 135, "Alt+V"),
            (Keysym::Undo, 131, "Alt+Z"),
            (Keysym::XF86_Back, 158, "Alt+Left"),
            (Keysym::XF86_HomePage, 172, "Alt+Home"),
            (Keysym::XF86_Reload, 173, "F5"),
        ] {
            let press = translate(&event(symbol, code, None), Mods::NONE, false);
            let shortcut: crate::event::Shortcut = wanted.parse().unwrap();
            assert!(shortcut.matches(&press), "{wanted}");
            assert_eq!(press.text, None);
        }
    }

    #[test]
    fn a_modifier_counts_itself() {
        let alt = translate(&event(Keysym::Alt_L, 56, None), Mods::CTRL, false);
        assert_eq!((alt.key, alt.code), (Key::Modifier, Some(56)));
        assert!(alt.mods.ctrl && alt.mods.alt && !alt.mods.shift && !alt.mods.logo);
        let logo = translate(&event(Keysym::Super_L, 125, None), Mods::NONE, false);
        assert!(logo.mods.logo);
    }

    #[test]
    fn layouts_are_read_from_the_keymap() {
        let keymap = r#"xkb_symbols "pc_us_de" {
            name[1]="English (US)";
            name[2]="German (no dead keys)";
            key <ESC> { [ Escape ] };
        };
        xkb_types "complete" {
            type "ONE_LEVEL" {
                level_name[1]= "Any";
            };
        };"#;
        let names: Vec<_> = layouts(keymap).to_vec();
        assert_eq!(names, ["English (US)", "German (no dead keys)"]);
    }

    #[test]
    fn return_types_nothing() {
        let press = translate(&event(Keysym::Return, 28, Some("\r")), Mods::NONE, false);
        assert_eq!((press.key, press.text), (Key::Return, None));
    }

    #[test]
    fn function_keys_and_places_on_the_keyboard() {
        assert_eq!(
            translate(&event(Keysym::F5, 63, None), Mods::NONE, false).key,
            Key::F(5)
        );
        assert_eq!(us_layout(2), Some('1'));
        assert_eq!(us_layout(38), Some('l'));
        assert_eq!(us_layout(50), Some('m'));
        assert_eq!(us_layout(28), None);
    }
}
