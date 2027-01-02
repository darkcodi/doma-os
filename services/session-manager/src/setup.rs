//! What the session needs from the profile: shortcuts, what to start at sign-in, the keyboard, displays, the night light,
//! power and the clock.
//!
//! Only these are read, and anything else is ignored. So a session manager goes on working with the profile service of a
//! version that knows more settings.

use crate::clock::Clock;
use crate::names;
use crate::night::NightLight;
use anyhow::{Context, Result};
use doma_profile::{Percent, Pointing, PowerAction, PowerMode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Something the owner wants to start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    /// An app by name.
    Open(String),
    /// A shell command.
    Run(String),
    /// Something Doma does itself, such as `lock` or `close-window`. Only for shortcuts.
    Do(String),
}

/// Shortcuts that Doma has from the start. One of the owner's on the same keys comes first, and `nothing` turns one off.
/// Control Panel lists the same ones, except for the keys that have a picture on them of what they do, and has names for those
/// (`pages/shortcuts/pictures.rs`). The compositor has a few more, see its `seat/shortcuts.rs`.
///
/// What belongs to an app isn't here: back, reload, copy, zoom and so on go to the one that has the keyboard. logind acts on the
/// power button and on the key with the moon by itself. The session holds the first one, and the second one if it should do something
/// else than sleep.
const BUILT_IN: &[(&str, &str)] = &[
    ("Super+Q", "close-window"),
    ("Super+L", "lock"),
    ("Print", "screenshot"),
    ("Shift+Print", "snip"),
    ("Alt+Shift+3", "screenshot"),
    ("Alt+Shift+4", "snip"),
    ("Super+P", "project"),
    ("XF86PowerOff", "power-button"),
    ("XF86Sleep", "moon-key"),
    // The compositor lets it through to nobody else, like the one for Task Manager below.
    ("Ctrl+Alt+Delete", "ctrl-alt-del"),
    ("XF86AudioRaiseVolume", "volume-up"),
    ("XF86AudioLowerVolume", "volume-down"),
    ("XF86AudioMute", "mute"),
    ("XF86AudioMicMute", "mute-microphone"),
    ("XF86AudioPlay", "play"),
    ("XF86AudioPause", "pause"),
    ("XF86AudioStop", "stop"),
    ("XF86AudioNext", "next-track"),
    ("XF86AudioPrev", "previous-track"),
    ("XF86AudioForward", "fast-forward"),
    ("XF86AudioRewind", "rewind"),
    ("XF86MonBrightnessUp", "brightness-up"),
    ("XF86MonBrightnessDown", "brightness-down"),
    ("XF86BrightnessMin", "brightness-least"),
    ("XF86BrightnessMax", "brightness-most"),
    ("XF86KbdBrightnessUp", "keyboard-light-up"),
    ("XF86KbdBrightnessDown", "keyboard-light-down"),
    ("XF86KbdLightOnOff", "keyboard-light-next"),
    // The kernel turns the radios itself. This only shows what has happened.
    ("XF86WLAN", "show-wifi"),
    ("XF86Bluetooth", "show-bluetooth"),
    ("XF86RFKill", "show-radios"),
    ("XF86TouchpadToggle", "touchpad"),
    ("XF86TouchpadOn", "touchpad-on"),
    ("XF86TouchpadOff", "touchpad-off"),
    ("XF86ScreenSaver", "lock"),
    ("XF86Screensaver", "lock"),
    ("XF86SelectiveScreenshot", "screenshot"),
    ("XF86Close", "close-window"),
    ("XF86NotificationCenter", "notifications"),
    ("XF86Display", "project"),
    ("XF86DisplayToggle", "settings/displays"),
    ("XF86Keyboard", "settings/shortcuts"),
    ("XF86WWW", "browser"),
    ("XF86Mail", "mail"),
    ("XF86AudioMedia", "music"),
    ("XF86Calendar", "calendar"),
    ("XF86Calculator", "calculator"),
    ("XF86Eject", "eject"),
];

/// The apps of Doma that open with a key, if the owner has nothing else on it.
const OPENS: &[(&str, &str)] = &[
    ("Super+E", "explorer"),
    ("Super+T", "terminal"),
    // The properties of this computer.
    ("Super+Pause", "about"),
    // The compositor lets it through to nobody else, see its `seat/keyboard.rs`: it has to work when an app is stuck.
    ("Ctrl+Shift+Escape", "tasks"),
    ("XF86Explorer", "explorer"),
    ("XF86MyComputer", "explorer"),
    ("XF86Documents", "explorer"),
    ("XF86Tools", "settings"),
    ("XF86ControlPanel", "settings"),
    ("XF86Search", "search"),
    // Windows opens its search with this one, too, where there is no assistant.
    ("XF86Assistant", "search"),
];

/// The present name of what earlier versions called something else. It can come from a system that was built then, or from
/// the session manager before this one. `None` for what is gone.
fn renamed(action: Action) -> Option<Action> {
    let new = match &action {
        Action::Open(app) => Action::Open(names::present(app).into()),
        Action::Do(what) if what == "hide-window" => Action::Do("minimize-window".into()),
        Action::Do(what) if what == "zoom-window" => Action::Do("maximize-window".into()),
        Action::Do(what) if what.starts_with("workspace-") => return None,
        _ => action,
    };
    Some(new)
}

/// Whether this is about the computer itself. The taskbar does it, because it knows the sound and the displays. A lock screen
/// doesn't stand in the way: nobody types a password on a screen that is too dark to see.
pub fn is_for_the_computer(action: &str) -> bool {
    matches!(
        action,
        "volume-up"
            | "volume-down"
            | "mute"
            | "mute-microphone"
            | "brightness-up"
            | "brightness-down"
            | "brightness-least"
            | "brightness-most"
            | "keyboard-light-up"
            | "keyboard-light-down"
            | "keyboard-light-next"
            | "show-wifi"
            | "show-bluetooth"
            | "show-radios"
    )
}

/// Whether something is held while the keys of a shortcut are pressed, so that it can be let go again: `Super+P`, and not the key
/// with the projector.
pub fn is_held(keys: &str) -> bool {
    ["Super+", "Ctrl+", "Alt+", "Shift+"]
        .iter()
        .any(|held| keys.contains(held))
}

/// Whether this also works behind the lock screen: it opens nothing and shows nothing private.
pub fn is_harmless(action: &str) -> bool {
    is_for_the_computer(action)
        || action.starts_with("touchpad")
        || crate::media::order(action).is_some()
}

/// After how many seconds without a touch each thing happens. `None`: never.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Away {
    pub picture: Option<u32>,
    pub password: Option<u32>,
    pub displays_off: Option<u32>,
    pub sleep: Option<u32>,
    /// The owner has turned the password off: it says `never`. `false` if it says nothing at all, or nothing that can be read.
    pub never_password: bool,
}

impl Away {
    /// Reads a section such as `away`, which has minutes or `never`.
    fn parse(section: &serde_json::Value) -> Away {
        let seconds = |key: &str| {
            let minutes: u32 = section.get(key)?.as_u64()?.try_into().ok()?;
            minutes.checked_mul(60).filter(|seconds| *seconds > 0)
        };
        Away {
            picture: seconds("picture"),
            password: seconds("password"),
            displays_off: seconds("displays-off"),
            sleep: seconds("sleep"),
            never_password: section.get("password").is_some_and(|when| when == "never"),
        }
    }
}

/// Reads the section `sounds`, key by key: a newer version may know more events, or something else than a file.
fn sounds(section: &serde_json::Value) -> doma_profile::Sounds {
    let mut sounds = serde_json::json!(doma_profile::Sounds::default());
    for (key, value) in section.as_object().into_iter().flatten() {
        let one = serde_json::json!({ key: value });
        if serde_json::from_value::<doma_profile::Sounds>(one).is_ok() {
            sounds[key] = value.clone();
        }
    }
    serde_json::from_value(sounds).unwrap_or_default()
}

/// What the lid and the keys do, what an empty battery leads to, and how fast the computer is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Power {
    pub lid: PowerAction,
    pub lid_on_battery: PowerAction,
    pub mode: PowerMode,
    pub mode_on_battery: PowerMode,
    pub power_button: PowerAction,
    pub moon_key: PowerAction,
    pub low_battery: Percent,
    pub when_low: PowerAction,
    pub nearly_empty: Percent,
    pub when_nearly_empty: PowerAction,
    pub stop_charging_at_80: bool,
    /// A darker display on battery.
    pub darker: bool,
}

impl Default for Power {
    fn default() -> Power {
        Power::parse(&serde_json::Value::Null, &serde_json::Value::Null)
    }
}

impl Power {
    /// Reads the sections `power` and `power-on-battery`. What is missing or can't be read is as in a new profile.
    fn parse(power: &serde_json::Value, on_battery: &serde_json::Value) -> Power {
        fn read<T: serde::de::DeserializeOwned>(
            section: &serde_json::Value,
            key: &str,
            usual: T,
        ) -> T {
            let value = section.get(key).cloned();
            value
                .and_then(|value| serde_json::from_value(value).ok())
                .unwrap_or(usual)
        }
        let usual = doma_profile::Power::default();
        let usual_on_battery = doma_profile::PowerOnBattery::default();
        // Nobody sees a question behind a closed lid.
        let lid = |section, usual| match read(section, "lid", usual) {
            PowerAction::Ask => usual,
            action => action,
        };
        Power {
            lid: lid(power, usual.lid),
            lid_on_battery: lid(on_battery, usual_on_battery.lid),
            mode: read(power, "mode", usual.mode),
            mode_on_battery: read(on_battery, "mode", usual_on_battery.mode),
            power_button: read(power, "power-button", usual.power_button),
            moon_key: read(power, "moon-key", usual.moon_key),
            low_battery: read(power, "low-battery", usual.low_battery),
            when_low: read(power, "when-low", usual.when_low),
            nearly_empty: read(power, "nearly-empty", usual.nearly_empty),
            when_nearly_empty: read(power, "when-nearly-empty", usual.when_nearly_empty),
            stop_charging_at_80: read(power, "stop-charging-at-80", usual.stop_charging_at_80),
            darker: read(on_battery, "darker", usual_on_battery.darker),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Setup {
    /// Keys as in the profile, such as `Super+B`.
    pub shortcuts: Vec<(String, Action)>,
    pub startup: Vec<Action>,
    /// `None` if the profile says nothing that can be used.
    pub keyboard: Option<Keyboard>,
    /// `None` while it is off.
    pub night_light: Option<NightLight>,
    /// Without a profile nothing happens by itself. Nobody has a password yet while Doma is being installed.
    pub away: Away,
    pub away_on_battery: Away,
    /// `None` without a profile, for the same reason.
    pub power: Option<Power>,
    pub clock: Clock,
    /// Mice, touchpads and TrackPoints. `None` if nobody has said anything about them.
    pub pointing: Option<Pointing>,
    pub sounds: doma_profile::Sounds,
    /// Kinds of files and the ID of the app that opens them.
    pub open_with: BTreeMap<String, String>,
    /// `security.default-apps`: whether Doma asks before an app takes over a kind of link or file.
    pub default_apps: bool,
    /// `software.apps`
    pub apps: Vec<String>,
    /// The displays of this computer, as the profile service gives them. They aren't part of the setup itself, so `None` says
    /// that nobody has asked for them.
    pub displays: Option<Vec<serde_json::Value>>,
    /// What shows on several of them, in the same way.
    pub projection: Option<BTreeMap<String, serde_json::Value>>,
}

impl Default for Setup {
    /// What there is without a profile.
    fn default() -> Self {
        Setup::new(Vec::new(), Vec::new())
    }
}

impl Setup {
    fn new(shortcuts: Vec<(String, Action)>, startup: Vec<Action>) -> Self {
        let mut shortcuts: Vec<_> = shortcuts
            .into_iter()
            .filter_map(|(keys, action)| Some((keys, renamed(action)?)))
            .collect();
        let built_in = BUILT_IN
            .iter()
            .map(|(keys, what)| (*keys, Action::Do(what.to_string())));
        let opens = OPENS
            .iter()
            .map(|(keys, app)| (*keys, Action::Open(app.to_string())));
        for (keys, action) in built_in.chain(opens) {
            if !shortcuts.iter().any(|(own, _)| own == keys) {
                shortcuts.push((keys.to_owned(), action));
            }
        }
        Setup {
            shortcuts,
            startup: startup.into_iter().filter_map(renamed).collect(),
            keyboard: None,
            night_light: None,
            away: Away::default(),
            away_on_battery: Away::default(),
            power: None,
            clock: Clock::default(),
            pointing: None,
            sounds: doma_profile::Sounds::default(),
            open_with: BTreeMap::new(),
            default_apps: true,
            apps: Vec::new(),
            displays: None,
            projection: None,
        }
    }

    /// The displays that the running system was built with, for the first pictures: before the profile service answers, and for
    /// the greeter, which has none. So the sign-in is as large as the desktop after it.
    pub fn displays_of_system(system: &Path) -> Option<Vec<serde_json::Value>> {
        let text = std::fs::read_to_string(system.join("doma/hardware.json")).ok()?;
        let mut file: serde_json::Value = serde_json::from_str(&text).ok()?;
        serde_json::from_value(file["hardware"]["display"].take()).ok()
    }

    /// The setup that another session manager knew, with the shortcuts that only this one has from the start.
    pub fn carried(self) -> Setup {
        let new = Setup::new(self.shortcuts, Vec::new());
        Setup {
            shortcuts: new.shortcuts,
            ..self
        }
    }

    /// Reads the JSON of `doma_profile::Setup`.
    pub fn parse(json: &str) -> Result<Setup> {
        let setup: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(json).context("The setup can't be read.")?;
        let list = |key: &str| {
            setup
                .get(key)
                .and_then(|value| value.as_array())
                .into_iter()
                .flatten()
        };
        let text = |value: &serde_json::Value, key: &str| -> Option<String> {
            value.get(key)?.as_str().map(str::to_owned)
        };
        let action = |value: &serde_json::Value| match (text(value, "open"), text(value, "run")) {
            (Some(app), None) => Some(Action::Open(app)),
            (None, Some(command)) => Some(Action::Run(command)),
            // Something that only a newer version knows.
            _ => None,
        };
        let shortcut = |value: &serde_json::Value| {
            let action = match text(value, "do") {
                Some(what) if action(value).is_none() => Action::Do(what),
                _ => action(value)?,
            };
            Some((text(value, "keys")?, action))
        };
        let keyboard = setup.get("system").and_then(|system| {
            let layouts = system.get("keyboard")?.as_str()?;
            let keys = setup.get("keyboard").cloned();
            Some(Keyboard {
                keys,
                ..Keyboard::parse(layouts)?
            })
        });
        // With no screen saver at all, nothing covers the displays before the password is needed.
        let no_picture = setup
            .get("screen-saver")
            .and_then(|saver| saver.get("shows"))
            .is_some_and(|shows| shows == "none");
        let away = |key: &str| {
            let away = setup.get(key).map(Away::parse).unwrap_or_default();
            let picture = away.picture.filter(|_| !no_picture);
            Away { picture, ..away }
        };
        Ok(Setup {
            keyboard,
            night_light: setup.get("night-light").and_then(NightLight::parse),
            away: away("away"),
            away_on_battery: away("away-on-battery"),
            power: setup.get("power").map(|power| {
                let on_battery = setup.get("power-on-battery");
                Power::parse(power, on_battery.unwrap_or(&serde_json::Value::Null))
            }),
            clock: setup.get("system").map(Clock::parse).unwrap_or_default(),
            pointing: setup.contains_key("mouse").then(|| {
                let section = |name: &str| setup.get(name).unwrap_or(&serde_json::Value::Null);
                Pointing::of(
                    &known(section("mouse")),
                    &known(section("touchpad")),
                    &known(section("trackpoint")),
                )
            }),
            sounds: setup.get("sounds").map(sounds).unwrap_or_default(),
            open_with: setup
                .get("open-with")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default(),
            default_apps: setup
                .get("security")
                .and_then(|security| security.get("default-apps")?.as_bool())
                .unwrap_or(true),
            apps: setup
                .get("software")
                .and_then(|software| serde_json::from_value(software.get("apps")?.clone()).ok())
                .unwrap_or_default(),
            ..Setup::new(
                list("shortcut").filter_map(shortcut).collect(),
                list("startup").filter_map(action).collect(),
            )
        })
    }

    /// The copy in the running system, for when nobody can read the profile itself.
    pub fn recorded(system: &Path) -> Result<Setup> {
        let path = system.join("doma/setup.json");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("{} can't be read.", path.display()))?;
        Setup::parse(&text)
    }
}

/// Reads a section of the setup key by key. What is missing, or what only a newer version knows, is as in a new profile.
fn known<T: Default + Serialize + serde::de::DeserializeOwned>(section: &serde_json::Value) -> T {
    let usual = serde_json::to_value(T::default()).unwrap_or_default();
    let keys = usual.as_object().into_iter().flat_map(|usual| usual.keys());
    let read = keys.fold(usual.clone(), |read, key| {
        let mut with = read.clone();
        if let Some(value) = section.get(key) {
            with[key] = value.clone();
        }
        match serde_json::from_value::<T>(with.clone()) {
            Ok(_) => with,
            Err(_) => read,
        }
    });
    serde_json::from_value(read).unwrap_or_default()
}

/// Keyboard layouts the way the compositor takes them: a list, and a list of variants of the same length.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Keyboard {
    pub layouts: String,
    pub variants: String,
    /// How the keys behave, as the setup has it. Only the compositor has to understand it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<serde_json::Value>,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            layouts: "us".into(),
            variants: String::new(),
            keys: None,
        }
    }
}

impl Keyboard {
    /// The one that the running system was built with.
    pub fn of_system(system: &Path) -> Keyboard {
        Self::from_file(
            &system.join("doma/setup.json"),
            "/system/keyboard",
            "/keyboard",
        )
        .unwrap_or_default()
    }

    /// The one for signing in. The profile service writes it down for the greeter, which can't read a profile. Before the first
    /// sign-in nobody has done that, and the installer has asked for a password with the layout of the system.
    pub fn of_greeter(persistent: &Path, system: &Path) -> Keyboard {
        Self::from_file(
            &persistent.join("doma/greeter/greeter.json"),
            "/keyboard",
            "/keys",
        )
        .unwrap_or_else(|| Self::of_system(system))
    }

    /// Where the layouts and the behavior of the keys are in a file.
    fn from_file(path: &Path, layouts: &str, keys: &str) -> Option<Keyboard> {
        let text = std::fs::read_to_string(path).ok()?;
        let file = serde_json::from_str::<serde_json::Value>(&text).ok()?;
        let keyboard = Keyboard::parse(file.pointer(layouts)?.as_str()?)?;
        let keys = file.pointer(keys).cloned();
        Some(Keyboard { keys, ..keyboard })
    }

    /// Reads `us(intl),de`, the way the profile writes it. Anything unusual could keep the keyboard from working at all, so
    /// that is `None`.
    fn parse(text: &str) -> Option<Keyboard> {
        let plain = |part: &str| {
            part.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        };
        let (mut layouts, mut variants) = (Vec::new(), Vec::new());
        for one in text.split(',').map(str::trim) {
            let (layout, variant) = match one.split_once('(') {
                Some((layout, rest)) => (layout, rest.strip_suffix(')')?),
                None => (one, ""),
            };
            if layout.is_empty() || !plain(layout) || !plain(variant) {
                return None;
            }
            layouts.push(layout);
            variants.push(variant);
        }
        let variants = if variants.iter().all(|variant| variant.is_empty()) {
            String::new()
        } else {
            variants.join(",")
        };
        Some(Keyboard {
            layouts: layouts.join(","),
            variants,
            keys: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_needed_is_read() {
        let setup = Setup::parse(
            r#"{"schema":7,"name":"Studio","new":{"a":1},
                "shortcut":[{"keys":"Super+B","open":"blender"},{"keys":"Super+T","run":"echo hi","label":"x"},
                            {"keys":"Super+L","do":"lock"},{"open":"no keys"},{"keys":"Super+N","beep":true}],
                "startup":[{"open":"explorer"},{"run":"syncthing"},{},{"open":"a","run":"b"}]}"#,
        )
        .unwrap();
        assert_eq!(
            setup.shortcuts[..3],
            [
                ("Super+B".into(), Action::Open("blender".into())),
                ("Super+T".into(), Action::Run("echo hi".into())),
                ("Super+L".into(), Action::Do("lock".into())),
            ]
        );
        assert_eq!(
            setup.startup,
            [
                Action::Open("explorer".into()),
                Action::Run("syncthing".into())
            ]
        );
        assert_eq!(Setup::parse("{}").unwrap(), Setup::default());
        assert!(Setup::parse("[]").is_err());
    }

    #[test]
    fn a_password_is_only_off_if_the_profile_says_so() {
        let away = |json: &str| Setup::parse(json).unwrap().away;
        assert!(away(r#"{"away":{"picture":5,"password":"never"}}"#).never_password);
        for other in [
            "{}",
            r#"{"away":{}}"#,
            r#"{"away":{"password":0}}"#,
            r#"{"away":{"password":[]}}"#,
        ] {
            assert!(!away(other).never_password, "{other}");
        }
        let nothing_shows =
            away(r#"{"away":{"picture":5,"password":10},"screen-saver":{"shows":"none"}}"#);
        assert_eq!(
            (nothing_shows.picture, nothing_shows.password),
            (None, Some(600))
        );
    }

    #[test]
    fn what_a_newer_profile_says_about_power_doesnt_spoil_the_rest() {
        assert_eq!(Setup::parse("{}").unwrap().power, None);
        let power = |json: &str| Setup::parse(json).unwrap().power.unwrap();
        assert_eq!(power(r#"{"power":{}}"#), Power::default());
        let read = power(
            r#"{"power":{"lid":"nothing","moon-key":"dance","low-battery":"never","nearly-empty":7,"new":1},
                "power-on-battery":{"lid":"ask","mode":"performance","darker":false}}"#,
        );
        assert_eq!(
            (read.lid, read.lid_on_battery),
            (PowerAction::Nothing, PowerAction::Sleep)
        );
        assert_eq!(read.moon_key, PowerAction::Sleep);
        assert_eq!(
            (read.low_battery, read.nearly_empty),
            (Percent::Never, Percent::At(7))
        );
        assert_eq!(
            (read.mode, read.mode_on_battery),
            (PowerMode::Balanced, PowerMode::Performance)
        );
        assert!(!read.darker && !read.stop_charging_at_80);
    }

    #[test]
    fn the_owners_shortcuts_come_before_the_ones_doma_has() {
        let does = |setup: &Setup, keys: &str| {
            let found: Vec<_> = setup.shortcuts.iter().filter(|(k, _)| k == keys).collect();
            assert_eq!(found.len(), 1, "{keys}");
            found[0].1.clone()
        };
        let setup = Setup::parse(
            r#"{"shortcut":[{"keys":"Super+Q","do":"nothing"},{"keys":"Super+1","open":"explorer"}]}"#,
        )
        .unwrap();
        assert_eq!(does(&setup, "Super+Q"), Action::Do("nothing".into()));
        assert_eq!(does(&setup, "Super+1"), Action::Open("explorer".into()));
        let without = Setup::default();
        assert_eq!(does(&without, "Super+Q"), Action::Do("close-window".into()));
        assert_eq!(does(&without, "Super+E"), Action::Open("explorer".into()));
        assert_eq!(does(&without, "Super+Pause"), Action::Open("about".into()));
        assert_eq!(does(&without, "Print"), Action::Do("screenshot".into()));
        assert_eq!(does(&without, "Shift+Print"), Action::Do("snip".into()));
        for (keys, original) in [("Alt+Shift+3", "Print"), ("Alt+Shift+4", "Shift+Print")] {
            assert_eq!(does(&without, keys), does(&without, original));
            let custom = Setup::parse(&format!(
                r#"{{"shortcut":[{{"keys":"{keys}","do":"nothing"}}]}}"#
            ))
            .unwrap();
            assert_eq!(does(&custom, keys), Action::Do("nothing".into()));
            assert_eq!(does(&custom, original), does(&without, original));
        }
        assert_eq!(
            does(&without, "Ctrl+Alt+Delete"),
            Action::Do("ctrl-alt-del".into())
        );
        assert_eq!(
            does(&without, "Ctrl+Shift+Escape"),
            Action::Open("tasks".into())
        );
    }

    /// Of a system that was built before the apps and the actions got their present names.
    #[test]
    fn an_older_setup_goes_on_working() {
        let setup = Setup::parse(
            r#"{"shortcut":[{"keys":"Super+F","open":"files"},{"keys":"Super+C","open":"tray"},
                            {"keys":"Super+H","do":"hide-window"},{"keys":"Super+Z","do":"zoom-window"},
                            {"keys":"Super+5","do":"workspace-5"}],
                "startup":[{"open":"files"}]}"#,
        )
        .unwrap();
        assert_eq!(
            setup.shortcuts[..4],
            [
                ("Super+F".into(), Action::Open("explorer".into())),
                ("Super+C".into(), Action::Open("changes".into())),
                ("Super+H".into(), Action::Do("minimize-window".into())),
                ("Super+Z".into(), Action::Do("maximize-window".into())),
            ]
        );
        assert!(!setup.shortcuts.iter().any(|(keys, _)| keys == "Super+5"));
        assert_eq!(setup.startup, [Action::Open("explorer".into())]);
        let old = Setup {
            shortcuts: vec![("Super+1".into(), Action::Do("workspace-1".into()))],
            ..setup
        };
        assert_eq!(old.carried().shortcuts, Setup::default().shortcuts);
    }

    #[test]
    fn keyboards() {
        for (text, layouts, variants) in [
            ("us", "us", ""),
            ("us,de", "us,de", ""),
            ("us(intl),de", "us,de", "intl,"),
            ("de, ch(fr)", "de,ch", ",fr"),
        ] {
            let keyboard = Keyboard::parse(text).unwrap();
            assert_eq!(
                (&*keyboard.layouts, &*keyboard.variants),
                (layouts, variants)
            );
        }
        for wrong in ["", "us,", "us(intl", "../us", "us --locked", "(intl)"] {
            assert_eq!(Keyboard::parse(wrong), None, "{wrong}");
        }
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(Keyboard::of_system(folder.path()), Keyboard::default());
        std::fs::create_dir_all(folder.path().join("doma/greeter")).unwrap();
        let write = |name: &str, text: &str| {
            std::fs::write(folder.path().join("doma").join(name), text).unwrap();
        };
        write(
            "setup.json",
            r#"{"system":{"keyboard":"de(neo)"},"keyboard":{"num-lock":true}}"#,
        );
        assert_eq!(Keyboard::of_system(folder.path()).variants, "neo");
        let keys = Keyboard::of_system(folder.path()).keys.unwrap();
        assert_eq!(keys["num-lock"], true);
        // The first sign-in after the installation: nobody has written anything for the greeter yet.
        let of_greeter = || Keyboard::of_greeter(folder.path(), folder.path());
        assert_eq!(of_greeter().variants, "neo");
        write("greeter/greeter.json", r#"{"keyboard":"fr"}"#);
        assert_eq!(of_greeter().layouts, "fr");

        assert_eq!(Setup::displays_of_system(folder.path()), None);
        write(
            "hardware.json",
            r#"{"computer":"thinkpad","hardware":{"display":[{"name":"eDP-1","scale":1.5}]}}"#,
        );
        let displays = Setup::displays_of_system(folder.path()).unwrap();
        assert_eq!(displays[0]["scale"], 1.5);
    }
}
