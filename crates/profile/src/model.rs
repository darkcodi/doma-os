//! What a checked profile says, for one computer, with every part already put together.
//!
//! This is also the JSON that Nix reads. Field names in TOML and JSON are the same, in kebab-case.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Setup {
    pub schema: u32,
    pub name: String,
    /// The Doma build the profile was made with: a release such as `1.0`, or the address of a fork.
    pub build: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub night_light: NightLight,
    #[serde(default)]
    pub away: Away,
    #[serde(default)]
    pub away_on_battery: AwayOnBattery,
    #[serde(default)]
    pub software: Software,
    /// Where an app is in the Start menu, by the ID of its desktop file: `Work/Drawing`, or empty for no folder. Doma sorts
    /// the others.
    #[serde(default)]
    pub start_menu: BTreeMap<String, String>,
    /// Which app opens files of a kind: `text/plain` and the ID of its desktop file. Doma finds one for the others.
    #[serde(default)]
    pub open_with: BTreeMap<String, String>,
    /// Switches that the Doma build offers, such as `printing`.
    #[serde(default)]
    pub services: BTreeMap<String, bool>,
    #[serde(default)]
    pub system: System,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub nix: Nix,
    #[serde(default)]
    pub keep: Keep,
    #[serde(default, rename = "shortcut")]
    pub shortcuts: Vec<Shortcut>,
    #[serde(default, rename = "startup")]
    pub startup: Vec<Startup>,
    #[serde(default)]
    pub files: BTreeMap<String, FileRule>,
    #[serde(default)]
    pub storage: Storage,
    #[serde(default)]
    pub git: Git,
    #[serde(default, rename = "wifi")]
    pub wifi: Vec<Wifi>,
    #[serde(default)]
    pub changes: Changes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Account {
    /// The login name.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Appearance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<Wallpaper>,
}

impl Appearance {
    /// What the desktop shows: the wallpaper of the profile, or else the one that is there until somebody chooses.
    pub fn shown(&self) -> Wallpaper {
        self.wallpaper.clone().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Wallpaper {
    /// Relative to the profile's root once the parts are put together, such as `assets/harbor.jpg`.
    pub file: String,
    #[serde(default)]
    pub fit: Fit,
}

/// The one that is there until somebody chooses.
impl Default for Wallpaper {
    fn default() -> Wallpaper {
        Wallpaper {
            file: "doma:lake".into(),
            fit: Fit::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    #[default]
    Fill,
    Fit,
    Stretch,
    Center,
    Tile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct NightLight {
    pub on: bool,
    /// Color temperature in kelvin.
    pub warmth: u32,
    /// `HH:MM`, local time.
    pub from: String,
    pub to: String,
}

impl Default for NightLight {
    fn default() -> Self {
        NightLight {
            on: false,
            warmth: 3400,
            from: "20:00".into(),
            to: "07:00".into(),
        }
    }
}

/// What happens when nobody has touched the computer for this long. Each time counts from the last touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Away {
    /// A picture covers the displays. The first touch takes it away.
    pub picture: Minutes,
    /// From now on, nobody gets in without the password.
    pub password: Minutes,
    pub displays_off: Minutes,
    pub sleep: Minutes,
}

impl Default for Away {
    fn default() -> Self {
        Away {
            picture: Minutes::After(5),
            password: Minutes::After(10),
            displays_off: Minutes::After(15),
            sleep: Minutes::Never,
        }
    }
}

/// The same as [`Away`], while the computer isn't plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct AwayOnBattery {
    pub picture: Minutes,
    pub password: Minutes,
    pub displays_off: Minutes,
    pub sleep: Minutes,
}

impl Default for AwayOnBattery {
    fn default() -> Self {
        AwayOnBattery {
            picture: Minutes::After(5),
            password: Minutes::After(10),
            displays_off: Minutes::After(15),
            sleep: Minutes::After(30),
        }
    }
}

/// `15`, or `"never"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "serde_json::Value", try_from = "serde_json::Value")]
pub enum Minutes {
    After(u32),
    Never,
}

impl From<Minutes> for serde_json::Value {
    fn from(minutes: Minutes) -> Self {
        match minutes {
            Minutes::After(minutes) => minutes.into(),
            Minutes::Never => "never".into(),
        }
    }
}

impl TryFrom<serde_json::Value> for Minutes {
    type Error = String;

    fn try_from(value: serde_json::Value) -> Result<Self, String> {
        let number = value.as_u64().filter(|minutes| *minutes > 0);
        match number.and_then(|minutes| minutes.try_into().ok()) {
            Some(minutes) => Ok(Minutes::After(minutes)),
            None if value == "never" => Ok(Minutes::Never),
            None => Err(format!(
                "{value} is neither a number of minutes nor \"never\""
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Software {
    /// Attribute names in nixpkgs.
    #[serde(default)]
    pub apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct System {
    pub kernel: Kernel,
    pub language: String,
    pub keyboard: String,
    pub time_zone: String,
    /// Whether the time comes from the internet.
    pub automatic_time: bool,
}

impl Default for System {
    fn default() -> Self {
        System {
            kernel: Kernel::Default,
            language: "en_US.UTF-8".into(),
            keyboard: "us".into(),
            time_zone: "UTC".into(),
            automatic_time: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kernel {
    #[default]
    Default,
    Latest,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Network {
    pub open_ports: Vec<u16>,
    pub dns: Vec<String>,
    pub proxy: Option<String>,
    /// PEM files in the profile that become trusted certificates.
    pub certificates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Nix {
    pub caches: Vec<Cache>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Cache {
    pub url: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Keep {
    /// Paths that start with `~/`. What is kept without an entry isn't among them: see [`Keep::all`].
    #[serde(default)]
    pub folders: Vec<String>,
    /// Files and folders that may go at a restart, without a question before it.
    #[serde(default)]
    pub temporary: Vec<String>,
}

/// Exactly one of `open`, `do` and `run` is set. The keys are the identity of a shortcut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Shortcut {
    /// Canonical form: `Ctrl+Alt+Shift+Super+Key`, modifiers in that order.
    pub keys: String,
    /// An app by its name in `software.apps`, or one of Doma's own: `files`, `settings`, `software`, `search`…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// Something Doma does itself, such as `lock` or `close-window`.
    #[serde(default, rename = "do", skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// A shell command. Listed first in every review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Startup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct FileRule {
    pub include: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub encrypted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Storage {
    /// Days that earlier versions stay on the disk.
    pub versions_days: u32,
    /// Days that temporary files of earlier boots stay on the disk.
    pub cleared_days: u32,
}

impl Default for Storage {
    fn default() -> Self {
        Storage {
            versions_days: 7,
            cleared_days: 7,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Git {
    pub private: Option<String>,
    pub public: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Wifi {
    pub name: String,
    /// The name of a file in `secrets/`, without `.age`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

/// Whether this computer gets changes from the others without a click.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Changes {
    pub automatic: bool,
}

/// `hosts/<name>/hardware.toml`. Never shared.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Hardware {
    /// `x86_64-linux` or `aarch64-linux`.
    pub platform: String,
    pub firmware: bool,
    pub microcode: Option<String>,
    pub kernel_modules: Vec<String>,
    pub initrd_modules: Vec<String>,
    pub graphics: Vec<String>,
    #[serde(rename = "disk")]
    pub disks: Vec<Disk>,
    #[serde(rename = "display")]
    pub displays: Vec<Display>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Disk {
    /// A stable path under `/dev/disk/by-id` or `/dev/disk/by-uuid`.
    pub device: String,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Display {
    /// Maker, model and serial number, or the connector where a display has none.
    pub name: String,
    #[serde(default = "yes")]
    pub on: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Millihertz.
    pub refresh: u32,
    #[serde(default = "one")]
    pub scale: f64,
    /// Degrees, clockwise: 0, 90, 180 or 270.
    #[serde(default)]
    pub rotation: u16,
}

fn yes() -> bool {
    true
}
fn one() -> f64 {
    1.0
}
