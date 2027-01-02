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
    pub screen_saver: ScreenSaver,
    #[serde(default)]
    pub sounds: crate::Sounds,
    #[serde(default)]
    pub power: Power,
    #[serde(default)]
    pub power_on_battery: PowerOnBattery,

    #[serde(default)]
    pub mouse: crate::Mouse,
    #[serde(default)]
    pub touchpad: crate::Touchpad,
    #[serde(default)]
    pub trackpoint: crate::TrackPoint,
    #[serde(default)]
    pub keyboard: crate::Keyboard,
    #[serde(default)]
    pub software: Software,
    #[serde(default)]
    pub packages: Packages,
    /// Where an app is in the Start menu, by the ID of its desktop file: `Work/Drawing`, or empty for no folder. Doma sorts
    /// the others.
    #[serde(default)]
    pub start_menu: BTreeMap<String, String>,
    /// Absent keeps the usual shortcuts. An empty list deliberately removes them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taskbar: Option<Taskbar>,
    /// Where each icon goes, independently of which apps are pinned beside Start.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tray_icons: BTreeMap<String, TrayPlace>,
    /// Which app opens files of a kind: `text/plain` and the ID of its desktop file. Doma finds one for the others.
    #[serde(default)]
    pub open_with: BTreeMap<String, String>,
    /// Switches that the Doma build offers, such as `printing`.
    #[serde(default)]
    pub services: BTreeMap<String, bool>,
    /// How a service of systemd starts, if it isn't as it comes: `docker` and `never`.
    #[serde(default)]
    pub service_start: BTreeMap<String, String>,
    /// Not a switch, so it can't be among those.
    #[serde(default)]
    pub printing: Printing,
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
    /// Left out as long as it says nothing new, because an older Doma refuses what it doesn't know.
    #[serde(default, skip_serializing_if = "Security::is_default")]
    pub security: Security,
    /// The same.
    #[serde(default, skip_serializing_if = "Keys::is_default")]
    pub keys: Keys,
    /// Only the choices explicitly present in [preferences.<app>]. The schema
    /// checks every field. An app supplies its own defaults for missing ones.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub preferences: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<crate::MailSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_monitor: Option<crate::BuildMonitorSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_server: Option<crate::BuildServerSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_tools: Option<crate::BuildToolsSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Account {
    /// The login name.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    /// Stands beside the name at the sign-in and on the lock screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Portrait>,
}

/// The pictures that Doma has for somebody. Their drawings are in `crates/look/assets/glyphs`, as `person-<name>.svg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Portrait {
    SailingBoat,
    Cat,
    Mountain,
    Duck,
    Tree,
    Mug,
    Flower,
    Rocket,
    Fish,
    Guitar,
    Lighthouse,
    Balloon,
}

impl Portrait {
    /// In rows of four, as in the window where one is chosen.
    pub const ALL: [Portrait; 12] = [
        Portrait::SailingBoat,
        Portrait::Cat,
        Portrait::Mountain,
        Portrait::Duck,
        Portrait::Tree,
        Portrait::Mug,
        Portrait::Flower,
        Portrait::Rocket,
        Portrait::Fish,
        Portrait::Guitar,
        Portrait::Lighthouse,
        Portrait::Balloon,
    ];

    /// As it is written in the profile.
    pub fn name(self) -> &'static str {
        match self {
            Portrait::SailingBoat => "sailing-boat",
            Portrait::Cat => "cat",
            Portrait::Mountain => "mountain",
            Portrait::Duck => "duck",
            Portrait::Tree => "tree",
            Portrait::Mug => "mug",
            Portrait::Flower => "flower",
            Portrait::Rocket => "rocket",
            Portrait::Fish => "fish",
            Portrait::Guitar => "guitar",
            Portrait::Lighthouse => "lighthouse",
            Portrait::Balloon => "balloon",
        }
    }

    /// `None` for one that only a newer Doma has.
    pub fn named(name: &str) -> Option<Portrait> {
        Portrait::ALL.into_iter().find(|one| one.name() == name)
    }

    /// For people: `Sailing boat`.
    pub fn title(self) -> String {
        let words = self.name().replace('-', " ");
        let (first, rest) = words.split_at(1);
        first.to_uppercase() + rest
    }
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
            displays_off: Minutes::After(10),
            sleep: Minutes::After(20),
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

/// `10`, or `"never"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "serde_json::Value", try_from = "serde_json::Value")]
pub enum Percent {
    At(u8),
    Never,
}

impl From<Percent> for serde_json::Value {
    fn from(percent: Percent) -> Self {
        match percent {
            Percent::At(percent) => percent.into(),
            Percent::Never => "never".into(),
        }
    }
}

impl TryFrom<serde_json::Value> for Percent {
    type Error = String;

    fn try_from(value: serde_json::Value) -> Result<Self, String> {
        let number = value.as_u64().filter(|percent| (1..=100).contains(percent));
        match number.and_then(|percent| percent.try_into().ok()) {
            Some(percent) => Ok(Percent::At(percent)),
            None if value == "never" => Ok(Percent::Never),
            None => Err(format!("{value} is neither a percentage nor \"never\"")),
        }
    }
}

/// What covers the displays when nobody is there. When it comes is in [`Away`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct ScreenSaver {
    pub shows: Scene,
    /// A picture, or a folder with pictures, that starts with `~/`. Only for [`Scene::Photos`]. If it is missing, gone or has
    /// no pictures in it, the displays are plain blue.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photos: Option<String>,
    /// After how many seconds another photo comes.
    pub next_photo: u32,
    /// Also the photos in the folders inside of that folder.
    pub folders_below: bool,
    pub random: bool,
}

impl Default for ScreenSaver {
    fn default() -> Self {
        ScreenSaver {
            shows: Scene::default(),
            photos: None,
            // Together with the clock, so that nothing wakes up more often than it does anyway.
            next_photo: 60,
            folders_below: true,
            random: false,
        }
    }
}

/// What the screen saver shows. [`Scene::title`] is its name for people.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scene {
    /// A street at night, with lights in the windows.
    #[default]
    DomaStreet,
    Village,
    Lighthouse,
    /// The blue of the desktop, and what time it is.
    Blue,
    Photos,
    /// Nothing comes when nobody is there. The dialog for the password then stands on plain blue.
    None,
}

impl Scene {
    /// In the order of the list in Display Properties.
    pub const ALL: [Scene; 6] = [
        Scene::None,
        Scene::DomaStreet,
        Scene::Village,
        Scene::Lighthouse,
        Scene::Photos,
        Scene::Blue,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Scene::DomaStreet => "Doma at night",
            Scene::Village => "Village",
            Scene::Lighthouse => "Lighthouse",
            Scene::Blue => "Plain blue",
            Scene::Photos => "My photos",
            Scene::None => "None",
        }
    }
}

/// What the buttons do, what happens when the battery runs out, and how fast the computer is while it is plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Power {
    /// Never [`PowerAction::Ask`]: nobody sees a question behind a closed lid.
    pub lid: PowerAction,
    pub mode: PowerMode,
    pub power_button: PowerAction,
    pub moon_key: PowerAction,
    /// A balloon says that the battery is low.
    pub low_battery: Percent,
    /// [`PowerAction::Nothing`], [`PowerAction::Sleep`] or [`PowerAction::ShutDown`], as in `when_nearly_empty`.
    pub when_low: PowerAction,
    /// A question in front of everything, and a minute later `when_nearly_empty`.
    pub nearly_empty: Percent,
    pub when_nearly_empty: PowerAction,
    pub stop_charging_at_80: bool,
}

impl Default for Power {
    fn default() -> Self {
        Power {
            lid: PowerAction::Sleep,
            mode: PowerMode::Balanced,
            power_button: PowerAction::Ask,
            moon_key: PowerAction::Sleep,
            low_battery: Percent::At(10),
            when_low: PowerAction::Nothing,
            nearly_empty: Percent::At(5),
            when_nearly_empty: PowerAction::Sleep,
            // Whoever leaves the house with it would miss a fifth, and wouldn't know why.
            stop_charging_at_80: false,
        }
    }
}

/// What is different from [`Power`] while the computer isn't plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct PowerOnBattery {
    pub lid: PowerAction,
    pub mode: PowerMode,
    /// The display is a little darker than somebody has set it.
    pub darker: bool,
}

impl Default for PowerOnBattery {
    fn default() -> Self {
        PowerOnBattery {
            lid: PowerAction::Sleep,
            mode: PowerMode::PowerSaver,
            darker: true,
        }
    }
}

/// What a button, the lid or an empty battery leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerAction {
    /// A box with everything to choose from.
    Ask,
    Sleep,
    /// Asks for the password from now on, also if it is turned off otherwise.
    Lock,
    ShutDown,
    Nothing,
}

impl PowerAction {
    /// For the power button and the key with the moon.
    pub const OF_BUTTONS: [PowerAction; 5] = [
        PowerAction::Ask,
        PowerAction::Sleep,
        PowerAction::Lock,
        PowerAction::ShutDown,
        PowerAction::Nothing,
    ];
    pub const OF_LID: [PowerAction; 4] = [
        PowerAction::Sleep,
        PowerAction::Lock,
        PowerAction::ShutDown,
        PowerAction::Nothing,
    ];
    pub const OF_BATTERY: [PowerAction; 3] = [
        PowerAction::Nothing,
        PowerAction::Sleep,
        PowerAction::ShutDown,
    ];

    pub fn title(self) -> &'static str {
        match self {
            PowerAction::Ask => "Ask me what to do",
            PowerAction::Sleep => "Sleep",
            PowerAction::Lock => "Lock",
            PowerAction::ShutDown => "Shut down",
            PowerAction::Nothing => "Do nothing",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerMode {
    /// Big jobs take longer.
    PowerSaver,
    /// Fast when there is something to do.
    Balanced,
    /// Not every computer has it.
    Performance,
}

impl PowerMode {
    pub const ALL: [PowerMode; 3] = [
        PowerMode::PowerSaver,
        PowerMode::Balanced,
        PowerMode::Performance,
    ];

    /// As in a profile, in the IDs of controls and on the bus.
    pub fn name(self) -> &'static str {
        match self {
            PowerMode::PowerSaver => "power-saver",
            PowerMode::Balanced => "balanced",
            PowerMode::Performance => "performance",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            PowerMode::PowerSaver => "Power saver",
            PowerMode::Balanced => "Balanced",
            PowerMode::Performance => "Performance",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Software {
    /// Attribute names in nixpkgs.
    #[serde(default)]
    pub apps: Vec<String>,
    /// Apps from Flathub: their ID there, and the commit that pins the version, so that two computers get the same.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flathub: BTreeMap<String, String>,
    /// Apps from files that somebody has downloaded, by the ID of the app without `download.`. The digits in it are those of the
    /// first file, so an update keeps the ID, and with it the files and the permissions of the app.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, FileApp>,
}

/// Where the file of an app is, and which one it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct FileApp {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// https only.
    pub address: String,
    /// Of the whole file. Whatever else comes from the address is never installed.
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct System {
    pub kernel: Kernel,
    pub language: String,
    /// How numbers, times and dates look: another locale, or that of `language`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formats: Option<String>,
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
            formats: None,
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

/// Packages for programming, such as crates (docs/SECURITY.md, "No package younger than 7 days").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Packages {
    /// How long a version has to be public before a package tool may choose it. Zero turns that off.
    pub minimum_days: u16,
    /// Versions that may be younger, and why: `zbus@6.10.0` and `Fixes a known hole`.
    pub exceptions: BTreeMap<String, String>,
}

impl Default for Packages {
    fn default() -> Self {
        Self {
            minimum_days: 7,
            exceptions: BTreeMap::new(),
        }
    }
}

/// Drivers are part of the system. The computer's queues are under `preferences.printers`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Printing {
    /// Drivers for printers that need one, by the names of their packages.
    pub drivers: Vec<String>,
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
    /// Regular files brought over from the previous root, without putting their contents in Git.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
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

/// What looks after the owner's files by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Security {
    /// Compares the lock files of the projects with the public list of holes once a day.
    pub known_holes: bool,
    /// Looks for keys that lie around in the owner's files once a day.
    pub keys_in_files: bool,
    /// At the start of the computer, puts away what would start by itself from the home folder and that nobody has declared.
    pub nothing_by_itself: bool,
    /// Asks before a program becomes root.
    pub ask_for_root: bool,
    /// Asks before a push takes a key along.
    pub keys_in_pushes: bool,
    /// Asks before a project of somebody else starts something by itself.
    pub new_projects: bool,
    /// Asks before an app takes over a kind of link or file.
    pub default_apps: bool,
    /// Firefox, `ssh`, Git and `gh` get their passwords and keys from Doma Keys.
    pub doma_keys: bool,
}

impl Default for Security {
    fn default() -> Self {
        Security {
            known_holes: true,
            keys_in_files: true,
            nothing_by_itself: true,
            ask_for_root: true,
            keys_in_pushes: true,
            new_projects: true,
            default_apps: true,
            doma_keys: true,
        }
    }
}

impl Security {
    fn is_default(&self) -> bool {
        *self == Security::default()
    }
}

/// How Doma Keys behaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Keys {
    /// The add-on in Firefox.
    pub firefox: bool,
    /// It closes when the screen locks.
    pub close_with_screen: bool,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            firefox: true,
            close_with_screen: true,
        }
    }
}

impl Keys {
    fn is_default(&self) -> bool {
        *self == Keys::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
// Not `deny_unknown_fields`: a system of version 0.2 has written down a public repository, too.
#[serde(rename_all = "kebab-case", default)]
pub struct Git {
    pub private: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Wifi {
    /// PEAP with MSCHAPv2. The same encrypted file holds both the user name and the password.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub account: bool,
    pub name: String,
    /// The name of a file in `secrets/`, without `.age`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

/// Incoming changes and the two independent choices for outgoing changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Changes {
    pub automatic: bool,
    pub auto_commit: bool,
    pub auto_push: bool,
}

impl Default for Changes {
    fn default() -> Self {
        Self {
            automatic: false,
            auto_commit: true,
            auto_push: true,
        }
    }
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
    /// What shows on several displays that are plugged in together, by [`Projection::of`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub projection: BTreeMap<String, Projection>,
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
    /// Preferred display for sign-in and unlocking. An absent display keeps its preference.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub main: bool,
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

impl Hardware {
    /// Remember Main even when off, so the greeter will use another display if possible.
    /// Moving a display should never require a build.
    pub fn for_startup(&mut self) {
        self.projection.clear();
        self.displays.retain(|display| display.main);
        self.displays.truncate(1);
        if let Some(main) = self.displays.first_mut() {
            main.x = 0;
            main.y = 0;
        }
    }
}

fn yes() -> bool {
    true
}
fn one() -> f64 {
    1.0
}

/// What shows on several displays that are plugged in together, chosen with `Super+P`. The first display is a laptop's own, and
/// otherwise the one with the taskbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Projection {
    /// All others are off.
    OnlyFirst,
    /// All show what the first one shows.
    Duplicate,
    /// Each one is another part of the desktop.
    Extend,
    /// All but the first. With two displays, that is the second one.
    OnlySecond,
}

impl Projection {
    /// In the order in which `Super+P` goes through them.
    pub const ALL: [Projection; 4] = [
        Projection::OnlyFirst,
        Projection::Duplicate,
        Projection::Extend,
        Projection::OnlySecond,
    ];

    /// As in the profile.
    pub fn name(self) -> &'static str {
        match self {
            Projection::OnlyFirst => "only-first",
            Projection::Duplicate => "duplicate",
            Projection::Extend => "extend",
            Projection::OnlySecond => "only-second",
        }
    }

    /// The one after this. After the last one comes the first.
    pub fn next(self) -> Projection {
        let at = Self::ALL.iter().position(|one| *one == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    /// The name of displays that are plugged in together, whatever order they are in: `Example 27 1 + eDP-1`.
    pub fn of<'a>(displays: impl IntoIterator<Item = &'a str>) -> String {
        const BETWEEN: &str = " + ";
        // Somebody may have written it in another order, or with a name that has the sign in it.
        let mut names: Vec<&str> = displays
            .into_iter()
            .flat_map(|name| name.split(BETWEEN))
            .collect();
        names.sort_unstable();
        names.join(BETWEEN)
    }
}

/// Pinned desktop file IDs, in the order they appear beside Start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Taskbar {
    pub pins: Vec<String>,
}

/// Applies whenever an app or a part of Doma has an icon to show.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrayPlace {
    #[default]
    Tray,
    Arrow,
    Hidden,
}
