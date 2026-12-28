//! What a profile says about mice, touchpads and TrackPoints: how fast they are, which button does what, and what a click does.

use serde::{Deserialize, Serialize};

/// The slowest and the fastest speed. 0 is what the system below has at first.
pub const SPEEDS: std::ops::RangeInclusive<i32> = -10..=10;
/// How many milliseconds may lie between the two clicks of a double-click.
pub const DOUBLE_CLICKS: std::ops::RangeInclusive<u32> = 200..=900;

/// The mouse, and what counts for everything that has buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Mouse {
    /// The left and the right button change places, also those of the touchpad and the TrackPoint.
    pub left_handed: bool,
    /// One click opens a file or a folder, and pointing at it selects it. Otherwise a double-click opens it.
    pub one_click: bool,
    /// Milliseconds, one of [`DOUBLE_CLICKS`]. For Doma's own windows.
    pub double_click: u32,
    /// One of [`SPEEDS`].
    pub speed: i32,
    /// The pointer goes further when the hand moves faster.
    pub acceleration: bool,
    /// Turning the wheel moves the page and not the scroll bar.
    pub reverse_wheel: bool,
    pub pointer_size: PointerSize,
    /// Pressing `Ctrl` twice shows where the pointer is.
    pub ctrl_shows_pointer: bool,
}

impl Default for Mouse {
    fn default() -> Self {
        Mouse {
            left_handed: false,
            one_click: false,
            double_click: 400,
            speed: 0,
            acceleration: true,
            reverse_wheel: false,
            pointer_size: PointerSize::Normal,
            ctrl_shows_pointer: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PointerSize {
    #[default]
    Normal,
    Large,
    VeryLarge,
}

impl PointerSize {
    pub const ALL: [PointerSize; 3] = [
        PointerSize::Normal,
        PointerSize::Large,
        PointerSize::VeryLarge,
    ];

    pub fn title(self) -> &'static str {
        match self {
            PointerSize::Normal => "Normal",
            PointerSize::Large => "Large",
            PointerSize::VeryLarge => "Very large",
        }
    }

    /// In logical pixels, as themes for pointers and `XCURSOR_SIZE` count it: once, twice and three times the drawing.
    pub fn pixels(self) -> u32 {
        match self {
            PointerSize::Normal => 24,
            PointerSize::Large => 48,
            PointerSize::VeryLarge => 72,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Touchpad {
    pub on: bool,
    /// Nobody needs it then. A TrackPoint is no mouse.
    pub off_with_mouse: bool,
    pub ignore_while_typing: bool,
    pub speed: i32,
    /// Touching it for a moment is a click, and with two fingers one with the right button.
    pub tap: bool,
    pub right_button: RightButton,
    /// Two fingers move the page, as on a phone. Otherwise they move the scroll bar, as a wheel does.
    pub page_follows_fingers: bool,
}

impl Default for Touchpad {
    fn default() -> Self {
        Touchpad {
            on: true,
            off_with_mouse: false,
            ignore_while_typing: true,
            speed: 0,
            tap: true,
            right_button: RightButton::Corner,
            page_follows_fingers: true,
        }
    }
}

/// Where the right button of a touchpad is that is one large button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RightButton {
    #[default]
    Corner,
    /// Wherever two fingers press it down.
    TwoFingers,
}

impl RightButton {
    pub const ALL: [RightButton; 2] = [RightButton::Corner, RightButton::TwoFingers];

    pub fn title(self) -> &'static str {
        match self {
            RightButton::Corner => "the lower right corner",
            RightButton::TwoFingers => "a press with two fingers",
        }
    }
}

/// The little stick between the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct TrackPoint {
    pub on: bool,
    pub speed: i32,
    pub middle_button: MiddleButton,
}

impl Default for TrackPoint {
    fn default() -> Self {
        TrackPoint {
            on: true,
            speed: 0,
            middle_button: MiddleButton::Scroll,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MiddleButton {
    /// While it is held, the TrackPoint scrolls. A short press is a click.
    #[default]
    Scroll,
    Button,
}

impl MiddleButton {
    pub const ALL: [MiddleButton; 2] = [MiddleButton::Scroll, MiddleButton::Button];
}

/// All of it on its way from the session manager to the compositor. It is flat, and has no words that an older program doesn't know.
/// A field that is missing is as in a new profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Pointing {
    /// Left and right are swapped, on everything that has buttons.
    pub left_handed: bool,
    /// Also for the titles of windows, which the compositor draws.
    #[serde(flatten)]
    pub clicks: Clicks,
    /// From -10, slow, to 10, fast. The same for the others.
    pub mouse_speed: i32,
    pub mouse_acceleration: bool,
    /// Turning the wheel moves the page and not the scroll bar.
    pub reverse_wheel: bool,
    pub touchpad: bool,
    /// The touchpad does nothing while a mouse is plugged in.
    pub touchpad_off_with_mouse: bool,
    /// The touchpad does nothing while somebody types.
    pub quiet_while_typing: bool,
    pub touchpad_speed: i32,
    /// Touching the touchpad for a moment is a click.
    pub tap: bool,
    /// A press with two fingers is the right button. Otherwise it is the lower right corner.
    pub two_finger_press: bool,
    /// Two fingers move the page, as on a phone.
    pub page_follows_fingers: bool,
    pub trackpoint: bool,
    pub trackpoint_speed: i32,
    /// While the middle button is held, the TrackPoint scrolls.
    pub trackpoint_scrolls: bool,
    /// In logical pixels, see [`PointerSize::pixels`].
    pub pointer_size: u32,
    pub ctrl_shows_pointer: bool,
}

impl Default for Pointing {
    fn default() -> Pointing {
        Pointing::of(
            &Mouse::default(),
            &Touchpad::default(),
            &TrackPoint::default(),
        )
    }
}

impl Pointing {
    pub fn of(mouse: &Mouse, touchpad: &Touchpad, trackpoint: &TrackPoint) -> Pointing {
        Pointing {
            left_handed: mouse.left_handed,
            clicks: Clicks {
                double_click: mouse.double_click,
                one_click: mouse.one_click,
            },
            mouse_speed: mouse.speed,
            mouse_acceleration: mouse.acceleration,
            reverse_wheel: mouse.reverse_wheel,
            touchpad: touchpad.on,
            touchpad_off_with_mouse: touchpad.off_with_mouse,
            quiet_while_typing: touchpad.ignore_while_typing,
            touchpad_speed: touchpad.speed,
            tap: touchpad.tap,
            two_finger_press: touchpad.right_button == RightButton::TwoFingers,
            page_follows_fingers: touchpad.page_follows_fingers,
            trackpoint: trackpoint.on,
            trackpoint_speed: trackpoint.speed,
            trackpoint_scrolls: trackpoint.middle_button == MiddleButton::Scroll,
            pointer_size: mouse.pointer_size.pixels(),
            ctrl_shows_pointer: mouse.ctrl_shows_pointer,
        }
    }
}

/// What a click does in Doma's own windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Clicks {
    /// How many milliseconds may lie between the two clicks of a double-click.
    pub double_click: u32,
    /// One click opens a file or a folder, and pointing at it selects it.
    pub one_click: bool,
}

impl Default for Clicks {
    fn default() -> Clicks {
        let mouse = Mouse::default();
        Clicks {
            double_click: mouse.double_click,
            one_click: mouse.one_click,
        }
    }
}
