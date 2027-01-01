//! What the tray shows: network, Bluetooth, sound, night light, battery, and the icons of third-party apps.

use super::apps::Icon;
pub use super::battery::Battery;
use doma_bus::types::{PowerNow, StaysAwake};
pub use doma_platform::backlight::{DARKEST, next_brightness};
pub use doma_platform::keyboard_light::Light;
use doma_profile::PowerMode;
pub use doma_profile::TrayPlace as Place;
use std::sync::Arc;

/// A live build, with no log or untrusted program arguments in the taskbar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub id: String,
    pub project: String,
    pub command: String,
    pub stage: String,
    pub progress: Option<(u64, u64)>,
    pub queued: bool,
}

pub fn build_count(jobs: &[Build]) -> String {
    let queued = jobs.iter().filter(|job| job.queued).count();
    let running = jobs.len() - queued;
    match (running, queued) {
        (0, 0) => "Idle".into(),
        (0, _) => format!("{queued} queued"),
        (_, 0) => format!("{running} running"),
        _ => format!("{running} running, {queued} queued"),
    }
}

/// The state of the computer, as far as it is known. `None` is something this computer doesn't have, or a service that isn't
/// running. It then has no place in the tray.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct System {
    pub network: Option<Network>,
    pub bluetooth: Option<Bluetooth>,
    /// The private network. `None` while it is off.
    pub tailscale: Option<Tailscale>,
    /// While something is printed or waits for a printer.
    pub printing: Option<Printing>,
    pub sound: Option<Sound>,
    pub battery: Option<Battery>,
    pub has_lid: bool,
    /// What the session manager does with power. Empty while it hasn't said anything.
    pub power: PowerNow,
    pub night: Option<Night>,
    /// Of the built-in screen, in percent. `None`: it can't be changed from here.
    pub brightness: Option<u8>,
    /// Whether the microphone hears. `None`: there is none. The tray has no sign for it.
    pub microphone: Option<bool>,
    pub keyboard_light: Option<Light>,
    pub layouts: super::layouts::Layouts,
}

/// What a printer does, for the sign and its menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Printing {
    /// The printer, as the print service calls it, and as people do.
    pub id: String,
    pub name: String,
    /// The number of the document.
    pub document: i32,
    /// `“Shot list.pdf”, page 2 of 5`
    pub line: String,
    /// `Printing page 2 of 5`, or what is wrong.
    pub does: String,
    pub needs_somebody: bool,
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Network {
    /// Connected by cable.
    pub wired: bool,
    pub internet: Internet,
    /// `None`: this computer has no Wi-Fi.
    pub wifi: Option<Wifi>,
}

/// Whether the connection leads to the internet, as far as the computer knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Internet {
    #[default]
    Yes,
    /// A web page wants a sign-in first, as in a hotel.
    SignIn,
    No,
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
    /// Nobody can join it without a password or a user name.
    pub secured: bool,
    /// It was in reach when the menu opened, and isn't any more.
    pub gone: bool,
    /// 0 to 3 waves above the dot, by how well it can be received.
    pub waves: u8,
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
pub struct Tailscale {
    pub link: Link,
    /// The other devices that are online.
    pub devices: Vec<Peer>,
    /// Whatever offers itself as an exit node: what to ask for, and its name.
    pub exits: Vec<(String, String)>,
    /// The device through which everything goes to the internet.
    pub exit: Option<Exit>,
}

/// How far this computer is on its way into the private network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Link {
    #[default]
    SignedOut,
    /// For the person at the browser.
    SigningIn,
    /// For an admin of the network.
    Approval,
    Expired,
    Off,
    Connecting,
    On,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Peer {
    pub name: String,
    /// Such as `desktop.olive-heron.ts.net`.
    pub full_name: String,
    pub address: String,
    /// What SSH should connect to. `None` if there is nothing to sign in to, as on a phone.
    pub ssh: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Exit {
    pub id: String,
    pub name: String,
    /// If not, nothing reaches the internet.
    pub works: bool,
}

impl Tailscale {
    /// In one line.
    pub fn words(&self) -> String {
        let words = match (self.link, &self.exit) {
            (Link::SignedOut, _) => "Nobody has signed in",
            (Link::SigningIn, _) => "Waiting for your browser",
            (Link::Approval, _) => "Waiting for approval",
            (Link::Expired, _) => "Your sign-in has run out",
            (Link::Off, _) => "Not connected",
            (Link::Connecting, _) => "Connecting",
            (Link::On, None) => "Connected",
            (Link::On, Some(exit)) if exit.works => {
                return format!("Internet through {}", exit.name);
            }
            (Link::On, Some(exit)) => {
                return format!("No internet, because {} can't be reached", exit.name);
            }
        };
        words.into()
    }

    /// A small sign on the icon: everything goes through another device, or something is wrong.
    fn badge(&self) -> Option<&'static str> {
        match (self.link, &self.exit) {
            (Link::Expired, _) => Some("badge-problem"),
            (Link::On, Some(exit)) if exit.works => Some("badge-exit"),
            (Link::On, Some(_)) => Some("badge-problem"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sound {
    /// 100 is as loud as it gets without distortion. More is possible.
    pub volume: u8,
    pub muted: bool,
    pub outputs: Vec<Output>,
    /// Microphones.
    pub inputs: Vec<Output>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub chosen: bool,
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
    /// The key in the profile. Independent of the address and the words on the icon.
    pub preference: String,
    pub name: String,
    /// More about it, in one or two lines.
    pub hint: String,
    pub status: ItemStatus,
    /// Telegram says that every unread chat is muted through the icon, independently of the count.
    pub telegram_muted: bool,
    pub picture: Picture,
    /// It has nothing to do on a click but show its menu.
    pub only_menu: bool,
    pub menu: Vec<ItemEntry>,
}

impl Item {
    /// Telegram Desktop shortens the number in its picture, but gives the whole one in its tooltip.
    pub fn telegram_unread(&self) -> Option<u32> {
        if self.id != "telegramdesktop" {
            return None;
        }
        let rest = self.hint.strip_prefix("Telegram Desktop")?;
        if rest.is_empty() {
            return Some(0);
        }
        let count = rest.strip_prefix(" (")?.strip_suffix(')')?;
        if !count.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        count.parse().ok()
    }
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
    Brightest,
    Darkest,
    /// The light of the keyboard. `LightNext` is on keyboards with a single key for it.
    LightUp,
    LightDown,
    LightNext,
    /// The kernel has turned this radio, or is about to. There is nothing to do but to show it.
    Wifi,
    Bluetooth,
    Radios,
    /// The compositor has turned it on or off.
    Touchpad(bool),
    /// Opens the list of what was missed.
    Missed,
    /// Asks what the computer should do.
    Power,
    /// A list opens with what the displays can show: [`super::project`]. Whether something is held that takes the choice when it is
    /// let go.
    Project(bool),
    /// `Ctrl+Alt+Del`: a box with what helps when nothing else works.
    Box,
}

/// What shows for a moment after a key was pressed whose work can't be seen otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    Volume,
    Brightness,
    Light,
    Microphone,
    Touchpad(bool),
    Wifi,
    Bluetooth,
    Radios,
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
            "brightness-most" => Key::Brightest,
            "brightness-least" => Key::Darkest,
            "keyboard-light-up" => Key::LightUp,
            "keyboard-light-down" => Key::LightDown,
            "keyboard-light-next" => Key::LightNext,
            "show-wifi" => Key::Wifi,
            "show-bluetooth" => Key::Bluetooth,
            "show-radios" => Key::Radios,
            "touchpad-on" => Key::Touchpad(true),
            "touchpad-off" => Key::Touchpad(false),
            "notifications" => Key::Missed,
            "power-button" => Key::Power,
            "ctrl-alt-del" => Key::Box,
            "project" => Key::Project(true),
            "project-stays" => Key::Project(false),
            _ => return None,
        })
    }
}

/// For how many minutes the cup keeps the computer awake. `0` has no end.
pub const AWAKE: [(u32, &str); 5] = [
    (0, "Until I turn it off"),
    (15, "15 minutes"),
    (60, "1 hour"),
    (4 * 60, "4 hours"),
    (24 * 60, "1 day"),
];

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
    /// Lets the microphone hear, or mutes it.
    Microphone(bool),
    Brightness(u8),
    /// The light of the keyboard, in its own steps.
    Light(u32),
    Output(String),
    /// Listens to this microphone.
    Input(String),
    Night(Night),
    /// Connects to the private network, or disconnects.
    Tailscale(bool),
    /// Sends everything to the internet through this device, or through none.
    Exit(Option<String>),
    /// Something about a printer or a document.
    Print(doma_printing::Act),
    /// This power mode for now.
    Mode(PowerMode),
    /// **Stay on**, although the battery is nearly empty.
    StayOn,
    /// **Stay awake**, until then or until somebody ends it. `None`: not any longer.
    StayAwake(Option<StaysAwake>),
    /// **Even with the lid closed**, or not.
    ClosedLid(bool),
}

impl Wish {
    /// Whether it comes from a slider, which is faster than the computer.
    pub fn is_slid(&self) -> bool {
        matches!(self, Wish::Volume(_) | Wish::Brightness(_) | Wish::Light(_))
    }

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
            Wish::Microphone(on) => {
                if let Some(microphone) = &mut system.microphone {
                    *microphone = *on;
                }
            }
            Wish::Light(level) => {
                if let Some(light) = &mut system.keyboard_light {
                    light.level = *level;
                }
            }
            Wish::Brightness(percent) => {
                if let Some(brightness) = &mut system.brightness {
                    *brightness = *percent;
                }
            }
            Wish::Output(id) => {
                for output in system.sound.iter_mut().flat_map(|s| &mut s.outputs) {
                    output.chosen = output.id == *id;
                }
            }
            Wish::Input(id) => {
                for input in system.sound.iter_mut().flat_map(|s| &mut s.inputs) {
                    input.chosen = input.id == *id;
                }
            }
            Wish::Night(night) => system.night = Some(*night),
            Wish::Tailscale(on) => {
                if let Some(tailscale) = &mut system.tailscale {
                    tailscale.link = match (on, done) {
                        (false, _) => Link::Off,
                        (true, false) => Link::Connecting,
                        (true, true) => Link::On,
                    };
                }
            }
            Wish::Mode(mode) => system.power.mode = Some(*mode),
            Wish::StayAwake(awake) => system.power.awake = *awake,
            Wish::ClosedLid(on) => {
                system.power.awake = StaysAwake::with_closed_lid(system.power.awake, *on);
            }
            Wish::StayOn => {
                if let Some(warning) = &mut system.power.warning {
                    warning.answered = true;
                }
            }
            // The print service says so at once.
            Wish::Print(_) => {}
            Wish::Exit(id) => {
                if let Some(tailscale) = &mut system.tailscale {
                    let chosen = tailscale
                        .exits
                        .iter()
                        .find(|(one, _)| Some(one) == id.as_ref());
                    tailscale.exit = chosen.map(|(id, name)| Exit {
                        id: id.clone(),
                        name: name.clone(),
                        works: true,
                    });
                }
            }
        }
    }
}

/// One of the small signs in the tray.
#[derive(Debug, Clone, PartialEq)]
pub struct Sign {
    /// `tray.wifi`.
    pub id: &'static str,
    /// The name of its icon in the look.
    pub icon: String,
    pub name: String,
    /// What a test reads.
    pub value: String,
    /// What it says while the pointer rests on it.
    pub hint: String,
    /// Grey while it is off.
    pub on: bool,
    /// How far something is that goes on right now, in percent.
    pub percent: Option<u8>,
    /// A smaller icon on it.
    pub badge: Option<&'static str>,
    /// A short number on the icon. The full count is in `value`.
    pub number: Option<String>,
    pub opens: Opens,
}

/// What a click on a sign opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opens {
    Menu,
    /// A small panel, with a slider that the wheel moves as well.
    Slider,
    /// A panel with something else in it.
    Panel,
    /// A window.
    Window,
}

impl Sign {
    pub(super) fn new(id: &'static str, icon: &str, name: &str, value: String) -> Sign {
        Sign {
            id,
            icon: icon.into(),
            name: name.into(),
            hint: format!("{name}: {value}"),
            value,
            on: true,
            percent: None,
            badge: None,
            number: None,
            opens: Opens::Menu,
        }
    }
}

/// The drawing for a volume or a brightness: the first up to a third, the last above two thirds. GNOME counts the waves of its
/// speaker like this, too.
fn in_thirds(percent: u8, icons: [&'static str; 3]) -> &'static str {
    match percent {
        0..=33 => icons[0],
        34..=66 => icons[1],
        _ => icons[2],
    }
}

/// `None` while nothing waits for a printer.
pub fn printer_sign(system: &System) -> Option<Sign> {
    let printing = system.printing.as_ref()?;
    let does = super::uncapital(&printing.does);
    Some(Sign {
        badge: printing.needs_somebody.then_some("badge-warning"),
        ..Sign::new("tray.printer", "print", &printing.name, does)
    })
}

/// The signs in the order of the mock. The battery isn't in it, and comes last.
pub fn signs(system: &System) -> Vec<Sign> {
    let sign = Sign::new;
    let mut signs = Vec::new();
    if let Some(network) = &system.network {
        match &network.wifi {
            Some(wifi) => {
                let used = wifi.networks.iter().find(|n| n.used != Use::No);
                let value = match used {
                    _ if !wifi.on => "Off".into(),
                    Some(n) if n.used == Use::Connecting => format!("Connecting to {}", n.name),
                    Some(n) => match network.internet {
                        Internet::Yes => n.name.clone(),
                        Internet::SignIn => format!("{}, wants a sign-in", n.name),
                        Internet::No => format!("{}, no internet", n.name),
                    },
                    None if network.wired => "Connected by cable".into(),
                    None => "Not connected".into(),
                };
                let icon = match used {
                    // Grey as a whole, as Bluetooth is.
                    _ if !wifi.on => "tray-wifi-3",
                    None if network.wired => "tray-wired",
                    None => "tray-wifi-none",
                    Some(used) if used.used == Use::Connecting => "tray-wifi-connecting",
                    Some(used) => ["tray-wifi-0", "tray-wifi-1", "tray-wifi-2", "tray-wifi-3"]
                        [usize::from(used.waves.min(3))],
                };
                let stuck = wifi.on
                    && used.is_some_and(|used| used.used == Use::Yes)
                    && network.internet != Internet::Yes;
                signs.push(Sign {
                    on: wifi.on,
                    badge: stuck.then_some("badge-no-internet"),
                    ..sign("tray.wifi", icon, "Wi-Fi", value)
                });
            }
            None => {
                let (icon, value) = match network.wired {
                    true => ("tray-wired", "Connected by cable"),
                    false => ("tray-wired-off", "Not connected"),
                };
                signs.push(sign("tray.wifi", icon, "Network", value.into()));
            }
        }
    }
    if let Some(tailscale) = &system.tailscale {
        signs.push(Sign {
            on: tailscale.link == Link::On,
            badge: tailscale.badge(),
            ..sign(
                "tray.tailscale",
                "tray-tailscale",
                "Tailscale",
                tailscale.words(),
            )
        });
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
        signs.push(Sign {
            on: bluetooth.on,
            ..sign("tray.bluetooth", "tray-bluetooth", "Bluetooth", value)
        });
    }
    if let Some(sound) = &system.sound {
        let icon = match sound.volume {
            volume if sound.muted || volume == 0 => "tray-muted",
            volume => in_thirds(volume, ["tray-volume-1", "tray-volume-2", "tray-volume-3"]),
        };
        let value = if sound.muted {
            "Off".into()
        } else {
            format!("{}%", sound.volume)
        };
        signs.push(Sign {
            opens: Opens::Slider,
            ..sign("tray.volume", icon, "Volume", value)
        });
    }
    let night = system.night.unwrap_or(Night::Off);
    let icons = match night {
        Night::Off => ["tray-sun-1", "tray-sun-2", "tray-sun-3"],
        Night::Warm | Night::Warmer => ["tray-moon-1", "tray-moon-2", "tray-moon-3"],
    };
    if let Some(percent) = system.brightness {
        let value = match night {
            Night::Off => format!("{percent}%"),
            night => format!("{percent}%, night light {}", super::uncapital(night.name())),
        };
        let icon = in_thirds(percent, icons);
        signs.push(Sign {
            opens: Opens::Slider,
            ..sign("tray.night-light", icon, "Brightness", value)
        });
    } else if system.night.is_some() {
        let value = night.name().to_owned();
        signs.push(Sign {
            opens: Opens::Panel,
            ..sign("tray.night-light", icons[1], "Night light", value)
        });
    }
    if let Some(battery) = &system.battery {
        let (percent, more) = battery.words();
        let value = match more {
            Some(more) => format!("{percent}, {}", super::uncapital(&more)),
            None => percent,
        };
        signs.push(Sign {
            opens: Opens::Panel,
            ..sign("tray.battery", battery.icon(), "Battery", value)
        });
    }
    signs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_without_parts_has_no_signs_for_them() {
        assert!(signs(&System::default()).is_empty());
        let wired = System {
            network: Some(Network {
                wired: true,
                ..Network::default()
            }),
            ..System::default()
        };
        let signs = signs(&wired);
        assert_eq!(signs.len(), 1);
        assert_eq!(
            (signs[0].icon.as_str(), signs[0].value.as_str()),
            ("tray-wired", "Connected by cable")
        );
    }

    #[test]
    fn a_sign_is_grey_while_its_thing_is_off() {
        let system = System {
            network: Some(Network {
                wifi: Some(Wifi {
                    on: true,
                    networks: vec![Wireless {
                        id: "1".into(),
                        name: "Atelier".into(),
                        used: Use::Yes,
                        ready: true,
                        secured: true,
                        gone: false,
                        waves: 3,
                    }],
                }),
                ..Network::default()
            }),
            bluetooth: Some(Bluetooth::default()),
            sound: Some(Sound {
                volume: 62,
                ..Sound::default()
            }),
            night: Some(Night::Warm),
            tailscale: None,
            printing: None,
            brightness: None,
            microphone: None,
            keyboard_light: None,
            has_lid: false,
            battery: Some(Battery {
                percent: 8,
                ..Battery::default()
            }),
            power: PowerNow::default(),
            layouts: Default::default(),
        };
        let all: Vec<_> = signs(&system)
            .into_iter()
            .map(|s| format!("{} {} {}", s.icon, s.value, s.on))
            .collect();
        assert_eq!(
            all,
            [
                "tray-wifi-3 Atelier true",
                "tray-bluetooth Off false",
                "tray-volume-2 62% true",
                "tray-moon-2 Warm true",
                "tray-battery-empty 8% true",
            ]
        );
    }

    #[test]
    fn the_sign_of_wifi_shows_how_well_it_works() {
        let look = |on: bool, used: Use, waves: u8, internet: Internet| {
            let network = Wireless {
                name: "Atelier".into(),
                used,
                waves,
                ..Wireless::default()
            };
            let network = Network {
                internet,
                wifi: Some(Wifi {
                    on,
                    networks: vec![network],
                }),
                ..Network::default()
            };
            let system = System {
                network: Some(network),
                ..System::default()
            };
            let sign = signs(&system).remove(0);
            let badge = sign.badge.map(|badge| format!(" {badge}"));
            let grey = if sign.on { "" } else { " grey" };
            let badge = badge.unwrap_or_default();
            format!("{}{badge}{grey}: {}", sign.icon, sign.value)
        };
        for waves in 0..=3 {
            assert_eq!(
                look(true, Use::Yes, waves, Internet::Yes),
                format!("tray-wifi-{waves}: Atelier")
            );
        }
        assert_eq!(
            look(true, Use::Yes, 1, Internet::No),
            "tray-wifi-1 badge-no-internet: Atelier, no internet"
        );
        assert_eq!(
            look(true, Use::Yes, 3, Internet::SignIn),
            "tray-wifi-3 badge-no-internet: Atelier, wants a sign-in"
        );
        assert_eq!(
            look(true, Use::Connecting, 3, Internet::No),
            "tray-wifi-connecting: Connecting to Atelier"
        );
        assert_eq!(
            look(true, Use::No, 3, Internet::Yes),
            "tray-wifi-none: Not connected"
        );
        assert_eq!(
            look(false, Use::No, 3, Internet::Yes),
            "tray-wifi-3 grey: Off"
        );
    }

    #[test]
    fn volume_and_brightness_change_their_signs_twice_on_the_way_up() {
        let steps = |system: &dyn Fn(u8) -> System| {
            let mut steps: Vec<(u8, String)> = Vec::new();
            for percent in 0..=100 {
                let icon = signs(&system(percent)).remove(0).icon;
                if steps.last().is_none_or(|(_, last)| *last != icon) {
                    steps.push((percent, icon));
                }
            }
            let steps = steps.iter().map(|(from, icon)| format!("{from} {icon}"));
            steps.collect::<Vec<_>>().join(", ")
        };
        let volume = |volume| System {
            sound: Some(Sound {
                volume,
                ..Sound::default()
            }),
            ..System::default()
        };
        assert_eq!(
            steps(&volume),
            "0 tray-muted, 1 tray-volume-1, 34 tray-volume-2, 67 tray-volume-3"
        );
        let light = |night| {
            move |percent| System {
                brightness: Some(percent),
                night: Some(night),
                ..System::default()
            }
        };
        assert_eq!(
            steps(&light(Night::Off)),
            "0 tray-sun-1, 34 tray-sun-2, 67 tray-sun-3"
        );
        assert_eq!(
            steps(&light(Night::Warm)),
            "0 tray-moon-1, 34 tray-moon-2, 67 tray-moon-3"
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
