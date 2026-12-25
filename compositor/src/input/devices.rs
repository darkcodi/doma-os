//! How mice, touchpads and keyboards are set up.
//!
//! libinput has good defaults for everything that depends on the hardware. Only what people disagree about is a setting.

use smithay::{
    input::keyboard::LedState,
    reexports::input::{Device, DeviceCapability, DeviceConfigResult, Led},
};

/// What people like differently. The same for every device of a kind, also for one that is plugged in later.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// From -1, slow, to 1, fast.
    pub mouse_speed: f64,
    /// Turning the wheel moves the paper, not the view.
    pub mouse_natural: bool,
    pub touchpad_speed: f64,
    /// Two fingers move the paper, as on a phone.
    pub touchpad_natural: bool,
    /// Touching the touchpad for a moment is a click.
    pub tap: bool,
    /// The touchpad does nothing while somebody types.
    pub quiet_while_typing: bool,
    /// Left and right are swapped, on mice and touchpads.
    pub left_handed: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mouse_speed: 0.0,
            mouse_natural: false,
            touchpad_speed: 0.0,
            touchpad_natural: true,
            tap: true,
            quiet_while_typing: true,
            left_handed: false,
        }
    }
}

/// One setting of one device.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tweak {
    Speed(f64),
    Natural(bool),
    LeftHanded(bool),
    Tap(bool),
    QuietWhileTyping(bool),
}

impl Settings {
    fn tweaks(&self, touchpad: bool) -> Vec<Tweak> {
        let speed = |speed: f64| match speed.is_finite() {
            true => speed.clamp(-1.0, 1.0),
            false => 0.0,
        };
        if touchpad {
            vec![
                Tweak::Speed(speed(self.touchpad_speed)),
                Tweak::Natural(self.touchpad_natural),
                Tweak::LeftHanded(self.left_handed),
                Tweak::Tap(self.tap),
                Tweak::QuietWhileTyping(self.quiet_while_typing),
            ]
        } else {
            vec![
                Tweak::Speed(speed(self.mouse_speed)),
                Tweak::Natural(self.mouse_natural),
                Tweak::LeftHanded(self.left_handed),
            ]
        }
    }
}

/// Everything that is plugged in.
#[derive(Debug, Default)]
pub struct Devices {
    list: Vec<Device>,
    settings: Settings,
    leds: LedState,
}

impl Devices {
    pub fn added(&mut self, mut device: Device) {
        tracing::info!("{} is there", device.name());
        self.tune(&mut device);
        if device.has_capability(DeviceCapability::Keyboard) {
            device.led_update(Led::from(self.leds));
        }
        self.list.push(device);
    }

    pub fn removed(&mut self, device: &Device) {
        tracing::info!("{} is gone", device.name());
        self.list.retain(|other| other != device);
    }

    /// Whether there is a mouse, a touchpad or something else that moves the pointer.
    pub fn has_pointer(&self) -> bool {
        self.list.iter().any(|device| {
            device.has_capability(DeviceCapability::Pointer)
                || device.has_capability(DeviceCapability::TabletTool)
        })
    }

    pub fn set(&mut self, settings: &Settings) {
        self.settings = settings.clone();
        let mut list = std::mem::take(&mut self.list);
        for device in &mut list {
            self.tune(device);
        }
        self.list = list;
    }

    pub fn set_leds(&mut self, leds: LedState) {
        self.leds = leds;
        for device in &mut self.list {
            if device.has_capability(DeviceCapability::Keyboard) {
                device.led_update(Led::from(leds));
            }
        }
    }

    fn tune(&self, device: &mut Device) {
        if !device.has_capability(DeviceCapability::Pointer) {
            return;
        }
        // Only a touchpad can tell a tap from a touch.
        let touchpad = device.config_tap_finger_count() > 0;
        for tweak in self.settings.tweaks(touchpad) {
            if let Err(error) = apply(device, tweak) {
                tracing::warn!("{} can't be set to {tweak:?}: {error:?}", device.name());
            }
        }
    }
}

/// A device without the setting is left alone.
fn apply(device: &mut Device, tweak: Tweak) -> DeviceConfigResult {
    match tweak {
        Tweak::Speed(speed) if device.config_accel_is_available() => {
            device.config_accel_set_speed(speed)
        }
        Tweak::Natural(on) if device.config_scroll_has_natural_scroll() => {
            device.config_scroll_set_natural_scroll_enabled(on)
        }
        Tweak::LeftHanded(on) if device.config_left_handed_is_available() => {
            device.config_left_handed_set(on)
        }
        Tweak::Tap(on) => device.config_tap_set_enabled(on),
        Tweak::QuietWhileTyping(on) if device.config_dwt_is_available() => {
            device.config_dwt_set_enabled(on)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_touchpad_scrolls_like_paper_and_a_wheel_does_not() {
        let settings = Settings::default();
        assert!(settings.tweaks(true).contains(&Tweak::Natural(true)));
        assert!(settings.tweaks(false).contains(&Tweak::Natural(false)));
        let mouse = settings.tweaks(false);
        assert!(!mouse.iter().any(|tweak| matches!(tweak, Tweak::Tap(_))));
    }

    #[test]
    fn a_speed_from_a_broken_file_stays_possible() {
        for (speed, wanted) in [(9.0, 1.0), (-9.0, -1.0), (f64::NAN, 0.0), (0.25, 0.25)] {
            let settings = Settings {
                mouse_speed: speed,
                ..Settings::default()
            };
            assert!(settings.tweaks(false).contains(&Tweak::Speed(wanted)));
        }
    }
}
