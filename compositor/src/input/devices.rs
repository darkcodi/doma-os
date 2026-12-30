//! How mice, touchpads, TrackPoints and keyboards are set up.
//!
//! libinput has good defaults for everything that depends on the hardware. Only what people disagree about is a setting.

use smithay::{
    input::keyboard::LedState,
    reexports::input::{
        AccelProfile, ClickMethod, Device, DeviceCapability, DeviceConfigError, DeviceConfigResult,
        Led, ScrollMethod, SendEventsMode,
    },
};

/// What people like differently. The same for every device of a kind, also for one that is plugged in later.
pub use doma_desktop::Pointing as Settings;

/// The kinds of devices that move the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Also a trackball, and whatever else there is.
    Mouse,
    Touchpad,
    /// The stick between the keys, also that of a keyboard that is plugged in.
    TrackPoint,
}

impl Kind {
    fn of(device: &Device) -> Option<Kind> {
        if !device.has_capability(DeviceCapability::Pointer) {
            return None;
        }
        // Only a touchpad can tell a tap from a touch.
        if device.config_tap_finger_count() > 0 {
            return Some(Kind::Touchpad);
        }
        // SAFETY: there is only one context for udev here, the one that smithay has made for libinput.
        let notes = unsafe { device.udev_device() };
        let is_stick = notes.is_some_and(|notes| {
            let mark = notes.property_value("ID_INPUT_POINTINGSTICK");
            mark.is_some_and(|mark| mark == "1")
        });
        Some(match is_stick {
            true => Kind::TrackPoint,
            false => Kind::Mouse,
        })
    }
}

/// Whether somebody has plugged it in, with a cable or without one. Some touchpads say that they are also a mouse, and some
/// computers have a mouse for a touchpad that they don't know. Neither is on USB or Bluetooth.
fn is_from_outside(device: &Device) -> bool {
    const USB: &str = "0003";
    const BLUETOOTH: &str = "0005";
    let file = format!("/sys/class/input/{}/device/id/bustype", device.sysname());
    let bus = std::fs::read_to_string(file).unwrap_or_default();
    matches!(bus.trim(), USB | BLUETOOTH)
}

/// Whether a program has made it, with `/dev/uinput`. Tools that give keys another meaning do that, and so could a program that wants to
/// answer a question by itself. Keyboards and mice on Bluetooth are made up in another place, and count as real.
pub fn is_made_up(place: &std::path::Path) -> bool {
    place.starts_with("/sys/devices/virtual/input")
}

/// One setting of one device.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tweak {
    Speed(f64),
    Acceleration(bool),
    Natural(bool),
    LeftHanded(bool),
    Tap(bool),
    TwoFingerPress(bool),
    QuietWhileTyping(bool),
    /// Holding the middle button scrolls.
    MiddleScrolls(bool),
}

fn tweaks(settings: &Settings, kind: Kind) -> Vec<Tweak> {
    let speed = |speed: i32| Tweak::Speed(f64::from(speed.clamp(-10, 10)) / 10.0);
    let hand = Tweak::LeftHanded(settings.left_handed);
    match kind {
        Kind::Mouse => vec![
            speed(settings.mouse_speed),
            Tweak::Acceleration(settings.mouse_acceleration),
            Tweak::Natural(settings.reverse_wheel),
            hand,
        ],
        Kind::Touchpad => vec![
            speed(settings.touchpad_speed),
            Tweak::Natural(settings.page_follows_fingers),
            hand,
            Tweak::Tap(settings.tap),
            Tweak::TwoFingerPress(settings.two_finger_press),
            Tweak::QuietWhileTyping(settings.quiet_while_typing),
        ],
        Kind::TrackPoint => vec![
            speed(settings.trackpoint_speed),
            hand,
            Tweak::MiddleScrolls(settings.trackpoint_scrolls),
        ],
    }
}

#[derive(Debug)]
struct Plugged {
    device: Device,
    /// `None` for a keyboard, a pen and the like.
    kind: Option<Kind>,
    /// It is a mouse that somebody has plugged in.
    is_extra_mouse: bool,
    /// It has moved or clicked. Many keyboards say that they are a mouse, too, and never do.
    was_used: bool,
}

/// Whether the touchpad is on, apart from the devices themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Switch {
    /// As the owner wants it.
    on: bool,
    off_with_mouse: bool,
    has_mouse: bool,
    /// Somebody has pressed the key to have it beside the mouse. Until that mouse is gone.
    anyway: bool,
    /// Nothing else here moves the pointer. Then only the key turns it off, because the key also turns it on again.
    alone: bool,
    by_key: bool,
}

impl Switch {
    fn is_on(self) -> bool {
        match self.on {
            true => self.anyway || !self.off_with_mouse || !self.has_mouse,
            false => self.alone && !self.by_key,
        }
    }

    fn mouse(&mut self, there: bool) {
        // Without the mouse, somebody may need it who has forgotten about the key.
        self.by_key &= there == self.has_mouse;
        self.has_mouse = there;
        self.anyway &= there;
    }

    /// The key: on, off, or the other way round.
    fn press(&mut self, on: Option<bool>) {
        self.on = on.unwrap_or(!self.is_on());
        self.anyway = self.on && self.has_mouse;
        self.by_key = !self.on;
    }
}

/// Everything that is plugged in.
#[derive(Debug)]
pub struct Devices {
    list: Vec<Plugged>,
    settings: Settings,
    touchpad: Switch,
    leds: LedState,
}

impl Default for Devices {
    fn default() -> Devices {
        let settings = Settings::default();
        Devices {
            list: Vec::new(),
            touchpad: Switch {
                on: settings.touchpad,
                off_with_mouse: settings.touchpad_off_with_mouse,
                has_mouse: false,
                anyway: false,
                alone: true,
                by_key: false,
            },
            settings,
            leds: LedState::default(),
        }
    }
}

impl Devices {
    pub fn added(&mut self, mut device: Device) {
        let kind = Kind::of(&device);
        tracing::info!("{} is there", device.name());
        if device.has_capability(DeviceCapability::Keyboard) {
            device.led_update(Led::from(self.leds));
        }
        self.list.push(Plugged {
            is_extra_mouse: kind == Some(Kind::Mouse) && is_from_outside(&device),
            was_used: false,
            device,
            kind,
        });
        let last = self.list.len() - 1;
        self.tune(last);
        self.count_mice();
    }

    pub fn removed(&mut self, device: &Device) {
        tracing::info!("{} is gone", device.name());
        self.list.retain(|other| other.device != *device);
        self.count_mice();
    }

    /// Something moved or clicked.
    pub fn used(&mut self, device: &Device) {
        let is_new = |plugged: &&mut Plugged| plugged.is_extra_mouse && !plugged.was_used;
        let mut new = self.list.iter_mut().filter(is_new);
        if let Some(plugged) = new.find(|plugged| plugged.device == *device) {
            plugged.was_used = true;
            self.count_mice();
        }
    }

    fn count_mice(&mut self) {
        let is_mouse = |plugged: &Plugged| plugged.is_extra_mouse && plugged.was_used;
        let there = self.list.iter().any(is_mouse);
        self.touchpad.mouse(there);
        self.switch();
    }

    /// Whether there is a mouse, a touchpad or something else that moves the pointer.
    pub fn has_pointer(&self) -> bool {
        self.list.iter().any(|plugged| {
            plugged.kind.is_some() || plugged.device.has_capability(DeviceCapability::TabletTool)
        })
    }

    pub fn set(&mut self, settings: &Settings) {
        self.settings = *settings;
        // The key has told the owner's profile the same, and the mouse beside it is still there.
        if self.touchpad.on != settings.touchpad
            || self.touchpad.off_with_mouse != settings.touchpad_off_with_mouse
        {
            self.touchpad.on = settings.touchpad;
            self.touchpad.off_with_mouse = settings.touchpad_off_with_mouse;
            self.touchpad.anyway = false;
            self.touchpad.by_key = false;
        }
        for at in 0..self.list.len() {
            self.tune(at);
        }
        self.switch();
    }

    /// Turns all touchpads on or off, or the other way round with `None`. Returns how they are then, and `None` if there is none.
    pub fn set_touchpad(&mut self, on: Option<bool>) -> Option<bool> {
        let is_touchpad = |plugged: &Plugged| plugged.kind == Some(Kind::Touchpad);
        if !self.list.iter().any(is_touchpad) {
            return None;
        }
        self.touchpad.press(on);
        self.switch();
        Some(self.touchpad.is_on())
    }

    /// Turns touchpads and TrackPoints on or off. The last one stays on: a mouse can be unplugged, and whoever comes back to a
    /// pointer that doesn't move may not know the way with the keyboard.
    fn switch(&mut self) {
        let has = |kind| self.list.iter().any(|plugged| plugged.kind == Some(kind));
        let has_mouse = self.touchpad.has_mouse;
        self.touchpad.alone = !has_mouse && !(self.settings.trackpoint && has(Kind::TrackPoint));
        // Without a touchpad, a mouse that is built in may be one that nobody knows as such.
        let only_stick = !has_mouse && !has(Kind::Touchpad) && !has(Kind::Mouse);
        let stick = self.settings.trackpoint || only_stick;
        for Plugged { device, kind, .. } in &mut self.list {
            let on = match kind {
                Some(Kind::Touchpad) => self.touchpad.is_on(),
                Some(Kind::TrackPoint) => stick,
                _ => continue,
            };
            let mode = match on {
                true => SendEventsMode::ENABLED,
                false => SendEventsMode::DISABLED,
            };
            if device.config_send_events_mode() == mode {
                continue;
            }
            if let Err(error) = device.config_send_events_set_mode(mode) {
                tracing::warn!("{} can't be turned on or off: {error:?}", device.name());
            }
        }
    }

    pub fn set_leds(&mut self, leds: LedState) {
        self.leds = leds;
        for Plugged { device, .. } in &mut self.list {
            if device.has_capability(DeviceCapability::Keyboard) {
                device.led_update(Led::from(leds));
            }
        }
    }

    fn tune(&mut self, at: usize) {
        let Plugged { device, kind, .. } = &mut self.list[at];
        let Some(kind) = kind else { return };
        for tweak in tweaks(&self.settings, *kind) {
            if let Err(error) = apply(device, tweak) {
                tracing::warn!("{} can't be set to {tweak:?}: {error:?}", device.name());
            }
        }
    }
}

/// A device without the setting is left alone.
fn apply(device: &mut Device, tweak: Tweak) -> DeviceConfigResult {
    let result = match tweak {
        Tweak::Speed(speed) if device.config_accel_is_available() => {
            device.config_accel_set_speed(speed)
        }
        Tweak::Acceleration(on) if device.config_accel_is_available() => {
            // The profile that fits the device best isn't the same for all of them.
            let usual = device.config_accel_default_profile();
            device.config_accel_set_profile(match on {
                true => usual.unwrap_or(AccelProfile::Adaptive),
                false => AccelProfile::Flat,
            })
        }
        Tweak::Natural(on) if device.config_scroll_has_natural_scroll() => {
            device.config_scroll_set_natural_scroll_enabled(on)
        }
        Tweak::LeftHanded(on) if device.config_left_handed_is_available() => {
            device.config_left_handed_set(on)
        }
        Tweak::Tap(on) => device.config_tap_set_enabled(on),
        // Older touchpads have a real button for each, and nothing to choose.
        Tweak::TwoFingerPress(two_fingers) if !device.config_click_methods().is_empty() => device
            .config_click_set_method(match two_fingers {
                true => ClickMethod::Clickfinger,
                false => ClickMethod::ButtonAreas,
            }),
        Tweak::QuietWhileTyping(on) if device.config_dwt_is_available() => {
            device.config_dwt_set_enabled(on)
        }
        Tweak::MiddleScrolls(on) => device.config_scroll_set_method(match on {
            true => ScrollMethod::OnButtonDown,
            false => ScrollMethod::NoScroll,
        }),
        _ => Ok(()),
    };
    match result {
        Err(DeviceConfigError::Unsupported) => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_a_program_has_made_is_made_up() {
        let made_up = |place: &str| is_made_up(std::path::Path::new(place));
        assert!(made_up("/sys/devices/virtual/input/input33/event27"));
        // On USB, built in, and on Bluetooth.
        for real in [
            "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/0003:046D:C52B.0003/input/input20/event5",
            "/sys/devices/platform/i8042/serio0/input/input3/event3",
            "/sys/devices/virtual/misc/uhid/0005:05AC:0267.0004/input/input30/event20",
        ] {
            assert!(!made_up(real), "{real}");
        }
    }

    #[test]
    fn a_touchpad_scrolls_like_paper_and_a_wheel_does_not() {
        let settings = Settings::default();
        assert!(tweaks(&settings, Kind::Touchpad).contains(&Tweak::Natural(true)));
        let mouse = tweaks(&settings, Kind::Mouse);
        assert!(mouse.contains(&Tweak::Natural(false)));
        assert!(!mouse.iter().any(|tweak| matches!(tweak, Tweak::Tap(_))));
    }

    #[test]
    fn each_kind_has_its_own_speed_and_a_broken_one_stays_possible() {
        let settings = Settings {
            mouse_speed: -99,
            touchpad_speed: 5,
            trackpoint_speed: 99,
            ..Settings::default()
        };
        for (kind, wanted) in [
            (Kind::Mouse, -1.0),
            (Kind::Touchpad, 0.5),
            (Kind::TrackPoint, 1.0),
        ] {
            assert!(tweaks(&settings, kind).contains(&Tweak::Speed(wanted)));
        }
    }

    #[test]
    fn a_mouse_turns_the_touchpad_off_until_somebody_presses_the_key() {
        let mut touchpad = Switch {
            on: true,
            off_with_mouse: true,
            has_mouse: false,
            anyway: false,
            alone: false,
            by_key: false,
        };
        assert!(touchpad.is_on());
        touchpad.mouse(true);
        assert!(!touchpad.is_on());
        // It is off, so the key turns it on. The owner's wish hasn't changed.
        touchpad.press(None);
        assert!(touchpad.is_on() && touchpad.on);
        touchpad.press(None);
        assert!(!touchpad.is_on() && !touchpad.on);
        touchpad.press(Some(true));
        assert!(touchpad.is_on());
        // The next mouse turns it off again.
        touchpad.mouse(false);
        touchpad.mouse(true);
        assert!(!touchpad.is_on() && touchpad.on);
    }

    #[test]
    fn the_only_one_is_turned_off_with_its_key_alone() {
        let mut touchpad = Switch {
            on: false,
            off_with_mouse: false,
            has_mouse: false,
            anyway: false,
            alone: false,
            by_key: false,
        };
        assert!(!touchpad.is_on());
        // The mouse is gone, and the TrackPoint is off.
        touchpad.alone = true;
        assert!(touchpad.is_on());
        touchpad.press(None);
        assert!(!touchpad.is_on() && !touchpad.on);
        touchpad.press(None);
        assert!(touchpad.is_on() && touchpad.on);
        // Turned off beside a mouse, and then that one goes away.
        touchpad.alone = false;
        touchpad.mouse(true);
        touchpad.press(None);
        assert!(!touchpad.is_on());
        touchpad.mouse(false);
        touchpad.alone = true;
        assert!(touchpad.is_on());
    }
}
