//! What the tray shows: network, Bluetooth, sound, night light, battery, and the icons of third-party apps.

use super::apps::Icon;
use std::sync::Arc;

/// The state of the computer, as far as it is known. `None` is something this computer doesn't have, or a service that isn't
/// running. It then has no place in the tray.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct System {
    pub network: Option<Network>,
    pub bluetooth: Option<Bluetooth>,
    pub sound: Option<Sound>,
    pub battery: Option<Battery>,
    pub night: Option<Night>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Network {
    /// Connected by cable.
    pub wired: bool,
    /// `None`: this computer has no Wi-Fi.
    pub wifi: Option<Wifi>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wifi {
    pub on: bool,
    /// In sight or known, the one in use first and then the strongest.
    pub networks: Vec<Wireless>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wireless {
    /// What to ask for when joining it.
    pub id: String,
    pub name: String,
    pub used: Use,
    /// Its password is stored, or it doesn't need one.
    pub ready: bool,
    /// 0 to 4 bars.
    pub bars: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Use {
    #[default]
    No,
    Connecting,
    Yes,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bluetooth {
    pub on: bool,
    /// The paired ones.
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub used: Use,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sound {
    /// 100 is as loud as it gets without distortion. More is possible.
    pub volume: u8,
    pub muted: bool,
    pub outputs: Vec<Output>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub chosen: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    /// Until it is empty, or full while it charges.
    pub minutes: Option<u32>,
}

impl Battery {
    /// Ten percent or less, and going down.
    pub fn low(&self) -> bool {
        self.percent <= 10 && !self.charging
    }

    /// `82%`, and how long that lasts.
    pub fn words(&self) -> (String, Option<String>) {
        let time = |minutes: u32| match (minutes / 60, minutes % 60) {
            (0, 1) => "1 minute".to_owned(),
            (0, minutes) => format!("{minutes} minutes"),
            (1, 0) => "1 hour".into(),
            (hours, 0) => format!("{hours} hours"),
            (hours, minutes) => format!("{hours}:{minutes:02} hours"),
        };
        let more = match (
            self.charging,
            self.minutes.filter(|m| (1..6000).contains(m)),
        ) {
            (true, _) if self.percent >= 100 => Some("Full".into()),
            (true, Some(minutes)) => Some(format!("Full in {}", time(minutes))),
            (true, None) => Some("Charging".into()),
            (false, Some(minutes)) => Some(format!("{} left", time(minutes))),
            (false, None) => None,
        };
        (format!("{}%", self.percent.min(100)), more)
    }
}

/// How warm the screen is in the evening. The profile has a temperature, and three of them have a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Night {
    Off,
    Warm,
    Warmer,
}

impl Night {
    pub const ALL: [Night; 3] = [Night::Off, Night::Warm, Night::Warmer];

    pub fn name(self) -> &'static str {
        match self {
            Night::Off => "Off",
            Night::Warm => "Warm",
            Night::Warmer => "Warmer",
        }
    }

    /// Kelvin.
    pub fn warmth(self) -> Option<u32> {
        match self {
            Night::Off => None,
            Night::Warm => Some(3400),
            Night::Warmer => Some(2700),
        }
    }

    pub fn of(setting: &doma_profile::NightLight) -> Night {
        if !setting.on {
            Night::Off
        } else if setting.warmth > 3050 {
            Night::Warm
        } else {
            Night::Warmer
        }
    }
}

/// An icon that a third-party app has put into the tray.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Its address on the bus.
    pub key: String,
    /// What the app calls it, such as `signal`. Two can have the same.
    pub id: String,
    pub name: String,
    /// More about it, in one or two lines.
    pub hint: String,
    pub status: ItemStatus,
    pub picture: Picture,
    /// It has nothing to do on a click but show its menu.
    pub only_menu: bool,
    pub menu: Vec<ItemEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemStatus {
    /// Nothing to say, so it isn't shown.
    Passive,
    #[default]
    Active,
    NeedsAttention,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    Icon(Icon),
    Pixels(Arc<Pixels>),
}

/// A picture from another program, checked: `rgba` has exactly the right length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// Not multiplied by alpha.
    pub rgba: Vec<u8>,
}

/// One line in the menu of an item.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ItemEntry {
    pub id: i32,
    pub text: String,
    pub separator: bool,
    pub enabled: bool,
    /// For lines that can be ticked.
    pub checked: Option<bool>,
    /// One of several, of which only one can be ticked.
    pub radio: bool,
    pub children: Vec<ItemEntry>,
}

impl Sound {
    /// The volume one step up or down.
    pub fn beside(&self, up: bool) -> u8 {
        match up {
            true => self.volume.saturating_add(5).min(100.max(self.volume)),
            false => self.volume.saturating_sub(5),
        }
    }
}

/// What is on some keys of a keyboard, wherever the keyboard goes at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Louder,
    Quieter,
    Mute,
    Microphone,
    Brighter,
    Darker,
}

impl Key {
    /// By the name that the session manager has for it (`services/session-manager/src/setup.rs`).
    pub fn named(name: &str) -> Option<Key> {
        Some(match name {
            "volume-up" => Key::Louder,
            "volume-down" => Key::Quieter,
            "mute" => Key::Mute,
            "mute-microphone" => Key::Microphone,
            "brightness-up" => Key::Brighter,
            "brightness-down" => Key::Darker,
            _ => return None,
        })
    }
}

/// Something the owner chose, shown at once and until the computer has answered.
#[derive(Debug, Clone, PartialEq)]
pub enum Wish {
    Wifi(bool),
    Join(String),
    Bluetooth(bool),
    Device {
        id: String,
        connect: bool,
    },
    Volume(u8),
    Mute(bool),
    /// Mutes the microphone, or lets it hear again.
    Microphone,
    /// Makes the screen of a laptop a step brighter, or darker.
    Light(bool),
    Output(String),
    Night(Night),
}

impl Wish {
    /// Whether both are about the same thing, so that the later one counts.
    pub fn same(&self, other: &Wish) -> bool {
        match (self, other) {
            (Wish::Device { id, .. }, Wish::Device { id: other, .. }) => id == other,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    /// What the tray looks like with this wish. `done`: it has come true. Before that, a connection is still being made.
    pub fn apply(&self, system: &mut System, done: bool) {
        match self {
            Wish::Wifi(on) => {
                if let Some(wifi) = system.network.as_mut().and_then(|n| n.wifi.as_mut()) {
                    wifi.on = *on;
                }
            }
            Wish::Join(id) => {
                if let Some(wifi) = system.network.as_mut().and_then(|n| n.wifi.as_mut()) {
                    for network in &mut wifi.networks {
                        network.used = match network.id == *id {
                            true if done => Use::Yes,
                            true => Use::Connecting,
                            false => Use::No,
                        };
                    }
                }
            }
            Wish::Bluetooth(on) => {
                if let Some(bluetooth) = &mut system.bluetooth {
                    bluetooth.on = *on;
                }
            }
            Wish::Device { id, connect } => {
                let devices = system.bluetooth.iter_mut().flat_map(|b| &mut b.devices);
                for device in devices.filter(|d| d.id == *id) {
                    device.used = match (connect, done) {
                        (true, true) => Use::Yes,
                        (true, false) => Use::Connecting,
                        (false, _) => Use::No,
                    };
                }
            }
            Wish::Volume(volume) => {
                if let Some(sound) = &mut system.sound {
                    sound.volume = *volume;
                    sound.muted = false;
                }
            }
            Wish::Mute(muted) => {
                if let Some(sound) = &mut system.sound {
                    sound.muted = *muted;
                }
            }
            // The tray doesn't show them.
            Wish::Microphone | Wish::Light(_) => {}
            Wish::Output(id) => {
                for output in system.sound.iter_mut().flat_map(|s| &mut s.outputs) {
                    output.chosen = output.id == *id;
                }
            }
            Wish::Night(night) => system.night = Some(*night),
        }
    }
}

/// One of the small signs in the tray.
#[derive(Debug, Clone, PartialEq)]
pub struct Sign {
    /// `tray.wifi`.
    pub id: &'static str,
    /// The name of its drawing among the look's glyphs.
    pub glyph: &'static str,
    pub name: &'static str,
    /// What a test reads, and what the pointer says when it rests here.
    pub value: String,
    /// Pale while it is off.
    pub on: bool,
    pub alarm: bool,
}

/// The signs in the order of the mock. The battery isn't in it, and comes last.
pub fn signs(system: &System) -> Vec<Sign> {
    let sign = |id, glyph, name, value: String, on| Sign {
        id,
        glyph,
        name,
        value,
        on,
        alarm: false,
    };
    let mut signs = Vec::new();
    if let Some(network) = &system.network {
        match &network.wifi {
            Some(wifi) => {
                let used = wifi.networks.iter().find(|n| n.used != Use::No);
                let value = match used {
                    _ if !wifi.on => "Off".into(),
                    Some(n) if n.used == Use::Connecting => format!("Connecting to {}", n.name),
                    Some(n) => n.name.clone(),
                    None if network.wired => "Connected by cable".into(),
                    None => "Not connected".into(),
                };
                signs.push(sign("tray.wifi", "wifi", "Wi-Fi", value, wifi.on));
            }
            None => {
                let value = if network.wired {
                    "Connected by cable"
                } else {
                    "Not connected"
                };
                signs.push(sign(
                    "tray.wifi",
                    "wired",
                    "Network",
                    value.into(),
                    network.wired,
                ));
            }
        }
    }
    if let Some(bluetooth) = &system.bluetooth {
        let used: Vec<&str> = bluetooth
            .devices
            .iter()
            .filter(|d| d.used == Use::Yes)
            .map(|d| d.name.as_str())
            .collect();
        let value = match (bluetooth.on, used.as_slice()) {
            (false, _) => "Off".into(),
            (true, []) => "On".into(),
            (true, used) => super::list(used),
        };
        signs.push(sign(
            "tray.bluetooth",
            "bluetooth",
            "Bluetooth",
            value,
            bluetooth.on,
        ));
    }
    if let Some(sound) = &system.sound {
        let glyph = match sound.volume {
            _ if sound.muted => "volume-muted",
            0 => "volume-muted",
            1..=33 => "volume-low",
            _ => "volume",
        };
        let value = if sound.muted {
            "Off".into()
        } else {
            format!("{}%", sound.volume)
        };
        signs.push(sign("tray.volume", glyph, "Volume", value, true));
    }
    if let Some(night) = system.night {
        let value = night.name().to_owned();
        signs.push(sign(
            "tray.night-light",
            "moon",
            "Night light",
            value,
            night != Night::Off,
        ));
    }
    if let Some(battery) = &system.battery {
        let (percent, more) = battery.words();
        let value = match more {
            Some(more) => format!("{percent}, {}", super::uncapital(&more)),
            None => percent,
        };
        let glyph = match battery.percent {
            _ if battery.charging => "battery-charging",
            0..=5 => "battery-empty",
            6..=25 => "battery-low",
            26..=60 => "battery-half",
            61..=90 => "battery-high",
            _ => "battery-full",
        };
        signs.push(Sign {
            alarm: battery.low(),
            ..sign("tray.battery", glyph, "Battery", value, true)
        });
    }
    signs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery(percent: u8, charging: bool, minutes: Option<u32>) -> String {
        let battery = Battery {
            percent,
            charging,
            minutes,
        };
        let (percent, more) = battery.words();
        more.map_or(percent.clone(), |more| format!("{percent} {more}"))
    }

    #[test]
    fn says_how_long_the_battery_lasts() {
        assert_eq!(battery(82, false, Some(192)), "82% 3:12 hours left");
        assert_eq!(battery(82, false, Some(120)), "82% 2 hours left");
        assert_eq!(battery(9, false, Some(1)), "9% 1 minute left");
        assert_eq!(battery(70, true, Some(40)), "70% Full in 40 minutes");
        assert_eq!(battery(70, true, None), "70% Charging");
        assert_eq!(battery(100, true, Some(3)), "100% Full");
        // Right after it was plugged out, nobody knows.
        assert_eq!(battery(100, false, Some(0)), "100%");
        assert_eq!(battery(50, false, Some(u32::MAX)), "50%");
    }

    #[test]
    fn a_computer_without_parts_has_no_signs_for_them() {
        assert!(signs(&System::default()).is_empty());
        let wired = System {
            network: Some(Network {
                wired: true,
                wifi: None,
            }),
            ..System::default()
        };
        let signs = signs(&wired);
        assert_eq!(signs.len(), 1);
        assert_eq!(
            (signs[0].glyph, signs[0].value.as_str()),
            ("wired", "Connected by cable")
        );
    }

    #[test]
    fn a_sign_is_pale_while_its_thing_is_off() {
        let system = System {
            network: Some(Network {
                wired: false,
                wifi: Some(Wifi {
                    on: true,
                    networks: vec![Wireless {
                        id: "1".into(),
                        name: "Atelier".into(),
                        used: Use::Yes,
                        ready: true,
                        bars: 4,
                    }],
                }),
            }),
            bluetooth: Some(Bluetooth::default()),
            sound: Some(Sound {
                volume: 62,
                ..Sound::default()
            }),
            night: Some(Night::Warm),
            battery: Some(Battery {
                percent: 8,
                charging: false,
                minutes: None,
            }),
        };
        let all: Vec<_> = signs(&system)
            .into_iter()
            .map(|s| {
                format!(
                    "{} {} {}{}",
                    s.id,
                    s.value,
                    s.on,
                    if s.alarm { " !" } else { "" }
                )
            })
            .collect();
        assert_eq!(
            all,
            [
                "tray.wifi Atelier true",
                "tray.bluetooth Off false",
                "tray.volume 62% true",
                "tray.night-light Warm true",
                "tray.battery 8% true !",
            ]
        );
    }

    #[test]
    fn night_light_has_three_names_for_every_temperature() {
        let of = |on, warmth| {
            Night::of(&doma_profile::NightLight {
                on,
                warmth,
                ..Default::default()
            })
        };
        assert_eq!(of(false, 2000), Night::Off);
        assert_eq!(of(true, 6500), Night::Warm);
        assert_eq!(of(true, 1000), Night::Warmer);
        for night in [Night::Warm, Night::Warmer] {
            assert_eq!(of(true, night.warmth().unwrap()), night);
        }
    }
}
