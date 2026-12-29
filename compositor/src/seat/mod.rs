//! What a person does, and who gets it.
//!
//! Every device and every test speaks one language: a plain [`Input`], handed to [`State::input`]. It makes no difference
//! whether it comes from libinput, from the window of the nested mode or from `doma screen`. A recording is a list of them.
//!
//! | File | Decides |
//! | --- | --- |
//! | `keyboard.rs` | Shortcuts, the tap on `Super`, layouts, and which surface has the keyboard |
//! | `pointer.rs` | What is under the pointer, clicks on frames and windows, scrolling |
//! | `touch.rs` | Fingers |
//! | `drags.rs` | Moving and resizing windows, with either of them |
//! | `switch.rs` | Going through the windows with `Alt+Tab` |
//! | `menu.rs` | The menu of a window, and moving and resizing with the keyboard |
//!
//! A shortcut or a title bar that takes a press also takes its release. Apps never see half of a click.

mod drags;
mod keyboard;
mod menu;
mod pointer;
pub mod shortcuts;
mod switch;
mod touch;

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use smithay::{
    backend::input::{InputTime, Keycode},
    input::{
        Seat as Handle, SeatState,
        keyboard::{KeyboardHandle, Keysym, LedState, XkbConfig, xkb},
        pointer::{AxisFrame, PointerHandle},
        touch::TouchHandle,
    },
    reexports::calloop::RegistrationToken,
    reexports::wayland_server::{
        Client, DisplayHandle, Resource, Weak, protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point},
};

use doma_profile::NextLayout;

use crate::{
    clients,
    decor::Spot,
    desktop::Touch,
    frame::{menu::Menu, switch::SwitchBox},
    options::Keyboard,
    state::State,
    thirdparty::tablet::Pen,
    wm::WindowId,
};

pub use pointer::{Owner, Under};
use shortcuts::{Pair, Shortcuts, Tap, Twice};

/// The left button, as in `linux/input-event-codes.h`.
pub const LEFT: u32 = 0x110;
pub const RIGHT: u32 = 0x111;
pub const MIDDLE: u32 = 0x112;
pub const BACK: u32 = 0x113;
pub const FORWARD: u32 = 0x114;

/// Something a person did.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Input {
    /// `key` as in `linux/input-event-codes.h`: 30 is the A on an American keyboard.
    Key {
        key: u32,
        pressed: bool,
        time: InputTime,
    },
    /// The pointer moved by this much.
    Motion {
        delta: Point<f64, Logical>,
        /// Before the pointer was made faster. Games want this.
        unaccelerated: Point<f64, Logical>,
        time: InputTime,
    },
    /// The pointer moved here, on the whole desktop.
    MotionTo {
        at: Point<f64, Logical>,
        time: InputTime,
    },
    Button {
        /// [`LEFT`], [`RIGHT`], [`MIDDLE`] or another one from the same list.
        button: u32,
        pressed: bool,
        time: InputTime,
    },
    Scroll(AxisFrame),
    FingerDown {
        /// Which finger, for as long as it stays down.
        finger: u32,
        at: Point<f64, Logical>,
        time: InputTime,
    },
    FingerMove {
        finger: u32,
        at: Point<f64, Logical>,
        time: InputTime,
    },
    FingerUp {
        finger: u32,
        time: InputTime,
    },
    /// All fingers that changed at the same moment have been reported.
    FingerFrame,
    /// The fingers turned out to be a palm, or something else took over.
    FingerCancel,
    /// Several fingers on a touchpad.
    Gesture(Gesture),
    /// A pen on a tablet.
    Pen(crate::thirdparty::tablet::Pen),
}

#[derive(Debug, Clone, Copy)]
pub enum Gesture {
    SwipeBegin {
        fingers: u32,
        time: InputTime,
    },
    SwipeUpdate {
        delta: Point<f64, Logical>,
        time: InputTime,
    },
    SwipeEnd {
        cancelled: bool,
        time: InputTime,
    },
    PinchBegin {
        fingers: u32,
        time: InputTime,
    },
    PinchUpdate {
        delta: Point<f64, Logical>,
        scale: f64,
        rotation: f64,
        time: InputTime,
    },
    PinchEnd {
        cancelled: bool,
        time: InputTime,
    },
    HoldBegin {
        fingers: u32,
        time: InputTime,
    },
    HoldEnd {
        cancelled: bool,
        time: InputTime,
    },
}

/// The keys that were asked for don't exist.
#[derive(Debug, thiserror::Error)]
#[error(
    "The keyboard layout \"{0}\" doesn't exist, so the one from before stays. Choose another one in your profile."
)]
pub struct NoSuchLayout(pub String);

/// What a key may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum May {
    Anything,
    /// Apps don't get it. See `desktop/nobody.rs`.
    BeAShortcut,
    /// It has brought the session back, and that was all.
    Nothing,
}

/// Pointer, keyboard and fingers. There is one of each, whatever is plugged in.
#[derive(Debug)]
pub struct Seat {
    state: SeatState<State>,
    handle: Handle<State>,
    pointer: PointerHandle<State>,
    keyboard: KeyboardHandle<State>,
    touch: TouchHandle<State>,
    pub shortcuts: Shortcuts,
    tap: Tap,
    /// A tap was just completed.
    tapped: bool,
    twice: Twice,
    /// `Ctrl` was just pressed twice.
    tapped_twice: bool,
    /// Two keys that go on to the next layout.
    pair: Pair,
    /// They were let go just now.
    goes_on: bool,
    /// What was set last.
    settings: Keyboard,
    /// What the key that comes next may do.
    pub(crate) may: May,
    /// A letter went to an app just now.
    typed: bool,
    /// An app has got a key. Whether it is one that means pasting.
    typed_for_app: Option<bool>,
    /// The last key that a surface has got, unless something was clicked since then.
    last_key: Option<(Instant, Weak<WlSurface>)>,
    /// Keys whose press didn't go to an app. Their release doesn't either.
    swallowed: HashSet<Keycode>,
    /// The key whose shortcut goes on while it is held. The last one that was pressed.
    going_on: Option<(Keycode, RegistrationToken)>,
    /// The lights on the keyboard, until the backend has set them.
    pub(crate) leds: Option<LedState>,
    /// The surface under the first finger.
    pub(crate) touched: Option<WlSurface>,
    hover: pointer::Hover,
    clicks: pointer::Clicks,
    drag: Option<drags::Drag>,
    /// Comes to the front when the left button is let go, unless something is dragged out of it.
    pub(crate) raise: Option<WindowId>,
    /// Where the last finger was.
    finger: Point<f64, Logical>,
    /// A finger on a frame, and where on it.
    decor_finger: Option<(u32, Spot)>,
    /// The open menu of a window. It has the pointer and all keys.
    pub(crate) menu: Option<Menu>,
    /// `Alt+Tab` was pressed, and `Alt` is still held, or all windows show because of a key of its own.
    pub(crate) switch: Option<switch::Switch>,
    /// The finger that is on it.
    menu_finger: Option<u32>,
    /// A key for the menu, or for a window that is moved with the keyboard.
    menu_key: Option<Keysym>,
}

impl Seat {
    pub(crate) fn new(display: &DisplayHandle, keyboard: &Keyboard) -> Result<Self, NoSuchLayout> {
        let mut state = SeatState::new();
        let mut handle = state.new_wl_seat(display, "seat0");
        let mut settings = with_latin(keyboard);
        let mut keys = handle.add_keyboard(config(&settings), keyboard.delay, keyboard.rate);
        if let Err(error) = &keys {
            tracing::error!("{}: {error}", NoSuchLayout(keyboard.layout.clone()));
            settings = with_latin(&that_exist(keyboard));
            keys = handle.add_keyboard(config(&settings), keyboard.delay, keyboard.rate);
        }
        let keys = keys.map_err(|_| NoSuchLayout(settings.layout.clone()))?;
        let mut shortcuts = Shortcuts::default();
        shortcuts.set_next_layout(settings.next_layout == NextLayout::SuperSpace);
        Ok(Seat {
            pointer: handle.add_pointer(),
            touch: handle.add_touch(),
            keyboard: keys,
            state,
            handle,
            shortcuts,
            tap: Tap::default(),
            tapped: false,
            twice: Twice::default(),
            tapped_twice: false,
            pair: Pair::default(),
            goes_on: false,
            settings,
            may: May::Anything,
            typed: false,
            typed_for_app: None,
            last_key: None,
            swallowed: HashSet::new(),
            going_on: None,
            leds: None,
            touched: None,
            hover: pointer::Hover::default(),
            clicks: pointer::Clicks::default(),
            drag: None,
            raise: None,
            finger: Point::default(),
            decor_finger: None,
            menu: None,
            switch: None,
            menu_finger: None,
            menu_key: None,
        })
    }

    pub fn handle(&self) -> &Handle<State> {
        &self.handle
    }

    pub fn pointer(&self) -> &PointerHandle<State> {
        &self.pointer
    }

    /// The box with all windows, if it shows.
    pub fn window_box(&self) -> Option<&SwitchBox> {
        self.switch.as_ref()?.shown.as_ref()
    }

    pub fn keyboard(&self) -> &KeyboardHandle<State> {
        &self.keyboard
    }

    pub fn touch(&self) -> &TouchHandle<State> {
        &self.touch
    }

    /// Where the pointer is on the desktop.
    pub fn pointer_location(&self) -> Point<f64, Logical> {
        self.pointer.current_location()
    }

    /// The open menu of a window.
    pub fn window_menu(&self) -> Option<&Menu> {
        self.menu.as_ref()
    }

    /// Where the last finger was.
    pub fn finger_location(&self) -> Point<f64, Logical> {
        self.finger
    }

    /// Something else happened while keys were held that mean something alone.
    fn nothing_was_tapped(&mut self) {
        self.tap.spoil();
        self.twice.spoil();
        self.pair.spoil();
    }

    pub(crate) fn state_mut(&mut self) -> &mut SeatState<State> {
        &mut self.state
    }
}

/// It is always there, and has the letters of most passwords.
const AMERICAN: (&str, &str) = ("us", "");

/// The layouts without those that nobody knows. A slip in a profile that was written by hand costs only that one layout: at the
/// sign-in, a password would have to be typed with a keyboard that its owner never had.
fn that_exist(settings: &Keyboard) -> Keyboard {
    let mut layouts = settings.layouts();
    layouts.retain(|layout| keymap(&settings.with_layouts(&[*layout])).is_some());
    if layouts.is_empty() {
        layouts.push(AMERICAN);
    }
    settings.with_layouts(&layouts)
}

/// Adds the American layout behind the others if none of them has Latin letters. Otherwise nobody could type most passwords, also
/// on the lock screen, and shortcuts such as `Ctrl+C` would have no key.
fn with_latin(settings: &Keyboard) -> Keyboard {
    // xkb has no room for more than four.
    let mut layouts = settings.layouts();
    layouts.truncate(4);
    if layouts.contains(&AMERICAN) || keymap(settings).is_none_or(|keymap| has_latin(&keymap)) {
        return settings.clone();
    }
    layouts.truncate(3);
    layouts.push(AMERICAN);
    settings.with_layouts(&layouts)
}

fn has_latin(keymap: &xkb::Keymap) -> bool {
    let writes_a = |key, layout| keymap.key_get_syms_by_level(key, layout, 0) == [Keysym::a];
    (keymap.min_keycode().raw()..=keymap.max_keycode().raw()).any(|key| {
        let key = Keycode::new(key);
        (0..keymap.num_layouts_for_key(key)).any(|layout| writes_a(key, layout))
    })
}

/// `None` if one of the layouts doesn't exist.
fn keymap(settings: &Keyboard) -> Option<xkb::Keymap> {
    let mut context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    // Whoever uses the layouts says what is wrong.
    context.set_log_level(xkb::LogLevel::Critical);
    let options = settings.options.clone();
    let Keyboard {
        rules,
        model,
        layout,
        variant,
        ..
    } = settings;
    xkb::Keymap::new_from_names(
        &context,
        rules,
        model,
        layout,
        variant,
        options,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
}

fn config(keyboard: &Keyboard) -> XkbConfig<'_> {
    XkbConfig {
        rules: &keyboard.rules,
        model: &keyboard.model,
        layout: &keyboard.layout,
        variant: &keyboard.variant,
        options: keyboard.options.clone(),
    }
}

/// Whoever has pressed a key so long ago may still be typing.
const TYPING: Duration = Duration::from_secs(1);

/// What was pressed or let go, for [`crate::protocols::paste`].
#[derive(Debug, Clone, Copy)]
enum Click {
    Button(u32),
    Finger,
    /// Apps can have a protocol of their own for it.
    Pen,
}

impl Click {
    fn of(input: &Input) -> Option<Click> {
        match input {
            Input::Button { button, .. } => Some(Click::Button(*button)),
            Input::FingerDown { .. } | Input::FingerUp { .. } => Some(Click::Finger),
            Input::Pen(Pen::Tip { .. } | Pen::Button { .. }) => Some(Click::Pen),
            _ => None,
        }
    }
}

impl State {
    /// A person did something, or a test did it in their place. Everything that follows has happened when this returns,
    /// except for what apps answer. The picture follows at the end of the turn.
    pub fn input(&mut self, input: Input) {
        let clicks = Click::of(&input);
        self.do_input(input);
        self.note_for_the_clipboard(clicks);
        self.follow_drag();
    }

    fn do_input(&mut self, input: Input) {
        crate::thirdparty::before_input(self, &input);
        let may = match self.touched(&input) {
            Touch::Counts => May::Anything,
            Touch::Wakes => May::Nothing,
            Touch::Blind => May::BeAShortcut,
        };
        if may != May::Anything {
            // The keyboard has to know which keys are down, so a key goes on until there.
            let Input::Key { key, pressed, time } = input else {
                return;
            };
            self.seat.may = may;
            self.key(key, pressed, time);
            self.seat.may = May::Anything;
            return;
        }
        let Some(input) = self.beside_apps(input) else {
            return;
        };
        match input {
            Input::Key { key, pressed, time } => self.key(key, pressed, time),
            Input::Motion {
                delta,
                unaccelerated,
                time,
            } => self.pointer_moved_by(delta, unaccelerated, time),
            Input::MotionTo { at, time } => self.pointer_moved_to(at, time),
            Input::Button {
                button,
                pressed,
                time,
            } => self.button(button, pressed, time),
            Input::Scroll(frame) => self.scroll(frame),
            Input::FingerDown { finger, at, time } => self.finger_down(finger, at, time),
            Input::FingerMove { finger, at, time } => self.finger_moved(finger, at, time),
            Input::FingerUp { finger, time } => self.finger_up(finger, time),
            Input::FingerFrame => self.finger_frame(),
            Input::FingerCancel => self.finger_cancel(),
            Input::Gesture(gesture) => self.gesture(gesture),
            Input::Pen(pen) => self.pen(pen),
        }
    }

    /// What a person does in an app in a room decides what it may read, see [`crate::protocols::paste`].
    fn note_for_the_clipboard(&mut self, click: Option<Click>) {
        if let Some(pastes) = self.seat.typed_for_app.take() {
            let to = self.seat.keyboard.current_focus();
            self.seat.last_key = to.map(|to| (Instant::now(), to.downgrade()));
            self.typed_in_app(pastes);
        }
        if click.is_some() {
            self.seat.last_key = None;
        }
        let below = match click {
            None => return,
            Some(Click::Button(_)) => self.seat.pointer.current_focus(),
            Some(Click::Finger) => self.seat.touched.clone(),
            Some(Click::Pen) => self.seat.keyboard.current_focus(),
        };
        self.clicked_in_app(below, matches!(click, Some(Click::Button(MIDDLE))));
    }

    /// Whether somebody is typing in a window that this app in a room has nothing to do with. If its new window came to the front now, it
    /// would get the rest: of a password, or `Ctrl+V` and with that the clipboard.
    pub(crate) fn somebody_types_elsewhere(&self, client: &Client) -> bool {
        let Some(room) = clients::room(client) else {
            return false;
        };
        let Some((when, surface)) = &self.seat.last_key else {
            return false;
        };
        let Ok(surface) = surface.upgrade() else {
            return false;
        };
        let into = surface.client();
        let is_own = into.is_some_and(|into| clients::room(&into).as_ref() == Some(&room));
        // Whoever has typed the name of an app in Search wants to see it.
        let is_window = self.active_surface() == Some(surface);
        is_window && !is_own && when.elapsed() < TYPING
    }

    /// Ends whatever a person is in the middle of: a menu, a drag, a tap on `Super`. Used before the session is covered and
    /// when the devices go away.
    pub fn cancel_input(&mut self) {
        self.seat.nothing_was_tapped();
        self.dismiss_popups();
        self.close_window_menu();
        self.cancel_window_switch();
        self.cancel_drag();
        let time = self.now();
        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        let pointer = self.seat.pointer.clone();
        if pointer.is_grabbed() {
            pointer.unset_grab(self, serial, time);
        }
        self.finger_cancel();
        self.leave_decor();
    }

    /// Lets go of every key that is still down. For devices that go away while a key is held.
    pub fn release_keys(&mut self) {
        let time = self.now();
        for key in self.seat.keyboard.pressed_keys() {
            self.key(key.raw().saturating_sub(8), false, time);
        }
    }
}
