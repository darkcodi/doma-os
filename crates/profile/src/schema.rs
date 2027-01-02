//! What may be in a profile: every key, what its value looks like, and how the setting behaves.
//!
//! The schema is data. The same checks therefore work for the schema of this build and for the one that came with
//! another build, whose code never runs.

use crate::{
    Activation, DOUBLE_CLICKS, MiddleButton, PointerSize, Portrait, PowerAction, PowerMode,
    Problem, Projection, RightButton, SCHEMA, SPEEDS, Scene, Scope, SoundEvent, Storage,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::net::IpAddr;
use std::sync::LazyLock;

#[path = "app_settings.rs"]
mod app_settings;

/// Everything a build understands in a profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Schema {
    /// The number that a profile names as `schema`.
    #[serde(rename = "schema")]
    pub version: u32,
    /// What can be in `doma.toml`, its imports and the files of single computers.
    #[serde(rename = "settings")]
    pub profile: Vec<Entry>,
    /// What can be in `hosts/<name>/hardware.toml`.
    pub hardware: Vec<Entry>,
}

/// One setting (docs/PROFILES.md, "Three questions about every setting").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Entry {
    /// Dotted, such as `appearance.wallpaper`.
    pub key: String,
    pub scope: Scope,
    pub storage: Storage,
    pub activation: Activation,
    /// Reviews list it first.
    #[serde(default)]
    pub sensitive: bool,
    /// For a key at the top of the file: always. For one in a section: as soon as the section sets anything.
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub place: Place,
    /// What counts if nobody sets it. Lists start empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Json>,
    pub value: Kind,
}

/// The files a setting can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    /// Any file, for all computers or for one of them.
    #[default]
    Anywhere,
    /// The entry point alone, because it is about the whole profile.
    Entry,
}

/// What a value looks like.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "kebab-case")]
pub enum Kind {
    Text {
        #[serde(default)]
        format: Format,
    },
    Choice {
        of: Vec<String>,
    },
    /// Only the listed sizes or limits are available in the app.
    IntegerChoice {
        of: Vec<i64>,
    },
    /// Fixed numbers of components, such as the four bytes of a color.
    Array {
        length: usize,
        of: Box<Kind>,
    },
    /// `true` or `false`.
    Switch,
    Integer {
        min: i64,
        max: i64,
        /// The distance between two allowed values, counted from `min`.
        #[serde(default = "one")]
        step: i64,
    },
    /// A number of minutes from 1 to `max`, or `never`.
    Minutes {
        max: i64,
    },
    /// A whole number of percent from 1 to `max`, or `never`.
    Percent {
        max: i64,
    },
    Number {
        min: f64,
        max: f64,
    },
    /// Lists from several files add up.
    List {
        of: Box<Kind>,
        /// The field that tells two items apart, such as `keys` for shortcuts. Without one, only equal items are the same.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        identity: Option<String>,
        /// Whether the order means something. Otherwise the result is sorted, so that it doesn't matter which file an
        /// item is in.
        #[serde(default)]
        ordered: bool,
    },
    Table {
        fields: Vec<Field>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        exactly_one_of: Vec<String>,
    },
    /// A table whose keys are the owner's, such as paths. Adds up like a list.
    Map {
        keys: Format,
        of: Box<Kind>,
    },
    /// A kind that a newer build has and this one doesn't know. Not checked.
    #[serde(other)]
    Anything,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Field {
    pub key: String,
    #[serde(default)]
    pub required: bool,
    /// A field that must be present (and on if it is a switch) before this switch can be on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_with: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Json>,
    pub value: Kind,
}

/// What a text has to look like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    /// Anything that fits on one line.
    #[default]
    Line,
    ProfileName,
    MailAddress,
    BuildAddress,
    BuildProject,
    /// A shell command, which may have several lines.
    Command,
    /// A package by its name in nixpkgs, or one of Doma's own apps.
    App,
    /// Keys that are pressed together. See [`canonical_keys`].
    Keys,
    /// A folder to keep. See [`check_folder`](crate::check_folder).
    Folder,
    /// A file or folder in the home folder.
    HomePath,
    RegularFile,
    /// A file in the profile, relative to the file that names it.
    Asset,
    /// The same, or the name of a picture that every Doma has: `doma:harbor`.
    Picture,
    /// A sound file in the profile, or `doma` for the one that comes with Doma, or `none`.
    Sound,
    /// A release or the address of a fork.
    Build,
    /// `20:00`.
    Clock,
    LoginName,
    PersonName,
    Locale,
    Keyboard,
    TimeZone,
    /// An IP address, optionally with the name of its certificate: `9.9.9.9#dns.quad9.net`.
    DnsServer,
    Proxy,
    CacheAddress,
    /// The public key of a package cache, such as `cache.example.org-1:…`.
    CacheKey,
    GitAddress,
    /// The name of a Wi-Fi network.
    Wifi,
    /// A file in `secrets/`, without `.age`.
    Secret,
    /// A folder in the Start menu, such as `Work/Drawing`. Empty for none.
    MenuFolder,
    /// A kind of file by its MIME type, such as `text/plain`, or of address as `x-scheme-handler/https`.
    FileKind,
    /// Which version of an app from Flathub: the checksum that names it there.
    Commit,
    /// An app from a file, by its ID without `download.`: a short name, a dot and 32 digits.
    FileApp,
    /// Where such a file is. https only, and without a name or password in it.
    FileAddress,
    /// The SHA-256 of a file.
    Sha256,
    /// A version of a Rust package, as Cargo writes it: `zbus@6.10.0`.
    CrateVersion,
    /// An app by the ID of its desktop file, without `.desktop`, or one of Doma's own.
    Opener,
    /// A service of systemd, without `.service`.
    ServiceName,
    Device,
    /// The name of a driver or kernel module.
    Module,
    /// A format that a newer build has and this one doesn't know. Checked like `line`.
    #[serde(other)]
    Unknown,
}

fn one() -> i64 {
    1
}

/// Switches under `[services]`: the name, whether it is on at first, and whether a review lists it first.
///
/// The NixOS modules of the same build have to offer exactly these. A switch that is missing here is an unknown key.
const SERVICES: &[(&str, bool, bool)] = &[
    ("printing", false, false),
    ("bluetooth", true, false),
    ("tailscale", false, false),
    // Whether other devices of that network may connect to this computer. Tailscale itself allows it, too.
    ("tailscale-incoming", true, true),
];

/// The drivers for printers under `printing.drivers`: those that are small and free, and bring no other language along.
///
/// `nix/modules/printing.nix` has their packages, and `crates/printing/data/models.tsv` says which printer needs which.
pub const PRINTER_DRIVERS: [&str; 4] = ["brlaser", "epson-escpr", "epson-escpr2", "splix"];

/// What Doma itself can do when a shortcut is pressed.
const ACTIONS: &[&str] = &[
    "close-window",
    "next-window",
    "minimize-window",
    "maximize-window",
    "other-display",
    "lock",
    "screenshot",
    // Goes on to the next of `Projection`.
    "project",
    // Turns off a shortcut that Doma has from the start.
    "nothing",
];

/// The present name of an app or an action that earlier versions of Doma called something else, or that is gone. Old
/// profiles have it in a shortcut or at sign-in, so it is read forever and never written.
pub(crate) fn renamed(key: &str, name: &str) -> Option<&'static str> {
    Some(match (key, name) {
        ("open", "files") => "explorer",
        ("open", "tray") => "changes",
        ("open", "share") => "changes",
        ("do", "hide-window") => "minimize-window",
        ("do", "zoom-window") => "maximize-window",
        ("do", _) if matches!(name.strip_prefix("workspace-")?.as_bytes(), [b'1'..=b'9']) => {
            "nothing"
        }
        _ => return None,
    })
}

/// Settings that earlier versions of Doma had and this one hasn't. Old profiles have them, and so have the setups of old
/// systems. So they are read forever, do nothing and are never written.
const GONE: &[&str] = &["git.public", "services.remote-sign-in"];

pub(crate) fn gone(key: &str) -> bool {
    GONE.contains(&key)
}

/// Settings that are never in a TOML file of the profile. They are known here, because the docs say about each one where it is.
const ELSEWHERE: &[(&str, Scope, Storage, Activation)] = {
    use Activation::{Immediate, Live, Rebuild};
    use Scope::{Host, Private};
    use Storage::{Local, Secret};
    &[
        ("sound.volume", Host, Local, Immediate),
        ("display.brightness", Host, Local, Immediate),
        ("sessions", Private, Local, Immediate),
        ("bluetooth.devices", Private, Local, Immediate),
        ("tailscale.sign-in", Private, Local, Immediate),
        ("account.password", Private, Local, Immediate),
        ("git.key", Private, Local, Immediate),
        ("wifi.password", Private, Secret, Rebuild),
        ("files.encrypted", Private, Secret, Live),
    ]
};

/// How a setting behaves (docs/PROFILES.md, "Three questions about every setting").
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Setting {
    pub key: &'static str,
    pub scope: Scope,
    pub storage: Storage,
    pub activation: Activation,
    pub sensitive: bool,
}

/// Every setting there is. Those with [`Storage::Secret`] and [`Storage::Local`] aren't keys of a TOML file.
pub fn settings() -> &'static [Setting] {
    static SETTINGS: LazyLock<Vec<Setting>> = LazyLock::new(|| {
        let schema = Schema::current();
        let in_files = schema.profile.iter().chain(&schema.hardware);
        in_files
            .map(|e| Setting {
                key: e.key.as_str(),
                scope: e.scope,
                storage: e.storage,
                activation: e.activation,
                sensitive: e.sensitive,
            })
            .chain(
                ELSEWHERE
                    .iter()
                    .map(|&(key, scope, storage, activation)| Setting {
                        key,
                        scope,
                        storage,
                        activation,
                        sensitive: false,
                    }),
            )
            .collect()
    });
    &SETTINGS
}

/// The setting that a dotted key belongs to. `software.apps.blender` is an item of `software.apps`.
///
/// For when a change takes effect, ask [`activation_of`](crate::activation_of): not every app is like the others.
pub fn setting_for(key: &str) -> Option<&'static Setting> {
    settings()
        .iter()
        .filter(|s| {
            key.strip_prefix(s.key)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
        .max_by_key(|s| s.key.len())
}

/// The schema as data, so that another build's profile can be checked without running that build.
/// [`Schema::from_json`] reads it.
pub fn schema_json() -> serde_json::Value {
    // Only strings, numbers and lists of them: there is nothing in a schema that JSON can't say.
    serde_json::to_value(Schema::current()).unwrap_or_default()
}

impl Schema {
    /// What this build understands.
    pub fn current() -> &'static Schema {
        static CURRENT: LazyLock<Schema> = LazyLock::new(current);
        &CURRENT
    }

    /// Reads the schema of another build. Kinds and formats that this build doesn't know are let through unchecked.
    pub fn from_json(json: &serde_json::Value) -> Result<Schema, Problem> {
        Schema::deserialize(json).map_err(|e| Problem {
            code: "bad-schema".into(),
            file: None,
            line: None,
            message: format!(
                "The schema of that Doma build can't be read: {}. Update Doma, or ask for a profile made with a release.",
                shown(&e.to_string())
            ),
        })
    }
}

fn entry(key: &str, scope: Scope, storage: Storage, activation: Activation, value: Kind) -> Entry {
    Entry {
        key: key.into(),
        scope,
        storage,
        activation,
        sensitive: false,
        required: false,
        place: Place::Anywhere,
        default: None,
        value,
    }
}

impl Entry {
    fn sensitive(mut self) -> Self {
        self.sensitive = true;
        self
    }
    fn required(mut self) -> Self {
        self.required = true;
        self
    }
    fn at_the_entry(mut self) -> Self {
        self.place = Place::Entry;
        self
    }
    fn starts_as(mut self, default: impl Into<Json>) -> Self {
        self.default = Some(default.into());
        self
    }
}

impl Field {
    fn starts_as(mut self, default: impl Into<Json>) -> Self {
        self.default = Some(default.into());
        self
    }
}

fn text(format: Format) -> Kind {
    Kind::Text { format }
}
fn choice(of: &[&str]) -> Kind {
    Kind::Choice {
        of: of.iter().map(|s| s.to_string()).collect(),
    }
}
fn integer(min: i64, max: i64) -> Kind {
    Kind::Integer { min, max, step: 1 }
}
/// Up to a day.
fn minutes() -> Kind {
    Kind::Minutes { max: 1440 }
}
/// A choice that is an enum in the model, by the names that it has in a file.
fn one_of_all<T: Serialize>(of: &[T]) -> Kind {
    Kind::Choice {
        of: of.iter().filter_map(name_of).collect(),
    }
}
fn name_of<T: Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value)
        .ok()?
        .as_str()
        .map(str::to_owned)
}
fn list(of: Kind) -> Kind {
    Kind::List {
        of: Box::new(of),
        identity: None,
        ordered: false,
    }
}
fn ordered_list(of: Kind) -> Kind {
    Kind::List {
        of: Box::new(of),
        identity: None,
        ordered: true,
    }
}
fn list_by(identity: &str, of: Kind) -> Kind {
    Kind::List {
        of: Box::new(of),
        identity: Some(identity.into()),
        ordered: false,
    }
}
fn table(fields: Vec<Field>) -> Kind {
    Kind::Table {
        fields,
        exactly_one_of: Vec::new(),
    }
}
fn one_of(first: Vec<Field>, exactly_one_of: Vec<Field>) -> Kind {
    let names = exactly_one_of.iter().map(|f| f.key.clone()).collect();
    Kind::Table {
        fields: first.into_iter().chain(exactly_one_of).collect(),
        exactly_one_of: names,
    }
}
fn may_have(key: &str, value: Kind) -> Field {
    Field {
        key: key.into(),
        required: false,
        only_with: None,
        default: None,
        value,
    }
}
fn needs(key: &str, value: Kind) -> Field {
    Field {
        required: true,
        ..may_have(key, value)
    }
}

/// Mice, touchpads and TrackPoints. What depends on the device belongs to one computer, and what the owner is used to is the same on
/// all of them.
fn pointing() -> Vec<Entry> {
    let entry = |key: &str, scope, value, default: Json| {
        entry(key, scope, Storage::Profile, Activation::Live, value).starts_as(default)
    };
    let mine = |key: &str, value, default: Json| entry(key, Scope::Private, value, default);
    let each = |key: &str, value, default: Json| entry(key, Scope::Host, value, default);
    let speed = || integer((*SPEEDS.start()).into(), (*SPEEDS.end()).into());
    let pause = integer(
        (*DOUBLE_CLICKS.start()).into(),
        (*DOUBLE_CLICKS.end()).into(),
    );
    let mouse = crate::Mouse::default();
    let touchpad = crate::Touchpad::default();
    let trackpoint = crate::TrackPoint::default();
    vec![
        mine("mouse.left-handed", Kind::Switch, mouse.left_handed.into()),
        entry(
            "mouse.one-click",
            Scope::System,
            Kind::Switch,
            mouse.one_click.into(),
        ),
        mine("mouse.double-click", pause, mouse.double_click.into()),
        each("mouse.speed", speed(), mouse.speed.into()),
        mine(
            "mouse.acceleration",
            Kind::Switch,
            mouse.acceleration.into(),
        ),
        mine(
            "mouse.reverse-wheel",
            Kind::Switch,
            mouse.reverse_wheel.into(),
        ),
        mine(
            "mouse.pointer-size",
            one_of_all(&PointerSize::ALL),
            name_of(&mouse.pointer_size).into(),
        ),
        mine(
            "mouse.ctrl-shows-pointer",
            Kind::Switch,
            mouse.ctrl_shows_pointer.into(),
        ),
        each("touchpad.on", Kind::Switch, touchpad.on.into()),
        each(
            "touchpad.off-with-mouse",
            Kind::Switch,
            touchpad.off_with_mouse.into(),
        ),
        each(
            "touchpad.ignore-while-typing",
            Kind::Switch,
            touchpad.ignore_while_typing.into(),
        ),
        each("touchpad.speed", speed(), touchpad.speed.into()),
        each("touchpad.tap", Kind::Switch, touchpad.tap.into()),
        each(
            "touchpad.right-button",
            one_of_all(&RightButton::ALL),
            name_of(&touchpad.right_button).into(),
        ),
        each(
            "touchpad.page-follows-fingers",
            Kind::Switch,
            touchpad.page_follows_fingers.into(),
        ),
        each("trackpoint.on", Kind::Switch, trackpoint.on.into()),
        each("trackpoint.speed", speed(), trackpoint.speed.into()),
        each(
            "trackpoint.middle-button",
            one_of_all(&MiddleButton::ALL),
            name_of(&trackpoint.middle_button).into(),
        ),
    ]
}

/// The keys have to be those of [`Setup`](crate::Setup) and [`Hardware`](crate::Hardware). A test compares them.
fn current() -> Schema {
    use Activation::{Live, Reboot, Rebuild};
    let system = |key: &str, activation, value| {
        entry(key, Scope::System, Storage::Profile, activation, value)
    };
    // Private: about the person and the network they are in, and of no use to anyone who gets the setup.
    let private = |key: &str, activation, value| {
        entry(key, Scope::Private, Storage::Profile, activation, value)
    };
    let host =
        |key: &str, activation, value| entry(key, Scope::Host, Storage::Host, activation, value);

    let defaults = crate::NightLight::default();
    let system_defaults = crate::System::default();
    let days = crate::Retention::default();
    let (away, away_on_battery) = (crate::Away::default(), crate::AwayOnBattery::default());
    let (saver, power) = (crate::ScreenSaver::default(), crate::Power::default());
    let power_on_battery = crate::PowerOnBattery::default();
    let sounds = crate::Sounds::default();
    let keys = crate::Keyboard::default();
    // Each computer decides for itself. With a single one, even this is in doma.toml.
    let each = |key: &str, value, default: Json| {
        entry(key, Scope::Host, Storage::Profile, Live, value).starts_as(default)
    };
    let action = |action: PowerAction| Json::from(name_of(&action));
    let modes = || one_of_all(&PowerMode::ALL);
    let mode = |mode: PowerMode| Json::from(name_of(&mode));
    let mut profile = vec![
        system("schema", Live, integer(1, u32::MAX.into()))
            .required()
            .at_the_entry(),
        system("name", Live, text(Format::ProfileName))
            .at_the_entry()
            .starts_as("My desktop"),
        // One flake.lock holds the versions for all computers, the Doma build included.
        system("build", Rebuild, text(Format::Build))
            .sensitive()
            .at_the_entry()
            .starts_as(env!("CARGO_PKG_VERSION")),
        system(
            "appearance.wallpaper",
            Live,
            table(vec![
                needs("file", text(Format::Picture)),
                may_have("fit", choice(&["fill", "fit", "stretch", "center", "tile"]))
                    .starts_as("fill"),
            ]),
        ),
        system("night-light.on", Live, Kind::Switch).starts_as(defaults.on),
        system("night-light.warmth", Live, integer(1000, 6500)).starts_as(defaults.warmth),
        system("night-light.from", Live, text(Format::Clock)).starts_as(defaults.from),
        system("night-light.to", Live, text(Format::Clock)).starts_as(defaults.to),
        system("away.picture", Live, minutes()).starts_as(away.picture),
        system("away.password", Live, minutes())
            .sensitive()
            .starts_as(away.password),
        each("away.displays-off", minutes(), away.displays_off.into()),
        each("away.sleep", minutes(), away.sleep.into()),
        system("away-on-battery.picture", Live, minutes()).starts_as(away_on_battery.picture),
        system("away-on-battery.password", Live, minutes())
            .sensitive()
            .starts_as(away_on_battery.password),
        each(
            "away-on-battery.displays-off",
            minutes(),
            away_on_battery.displays_off.into(),
        ),
        each(
            "away-on-battery.sleep",
            minutes(),
            away_on_battery.sleep.into(),
        ),
        system("screen-saver.shows", Live, one_of_all(&Scene::ALL))
            .starts_as(name_of(&saver.shows)),
        // Where somebody has their photos is nobody else's business, and nobody else's profile may show them.
        private("screen-saver.photos", Live, text(Format::HomePath)),
        system("screen-saver.next-photo", Live, integer(5, 86400)).starts_as(saver.next_photo),
        system("screen-saver.folders-below", Live, Kind::Switch).starts_as(saver.folders_below),
        system("screen-saver.random", Live, Kind::Switch).starts_as(saver.random),
        system("sounds.on", Live, Kind::Switch).starts_as(sounds.on),
        system("sounds.volume", Live, integer(1, 100)).starts_as(sounds.volume),
        each(
            "power.lid",
            one_of_all(&PowerAction::OF_LID),
            action(power.lid),
        )
        .sensitive(),
        each("power.mode", modes(), mode(power.mode)),
        each(
            "power.power-button",
            one_of_all(&PowerAction::OF_BUTTONS),
            action(power.power_button),
        ),
        each(
            "power.moon-key",
            one_of_all(&PowerAction::OF_BUTTONS),
            action(power.moon_key),
        ),
        each(
            "power.low-battery",
            Kind::Percent { max: 50 },
            power.low_battery.into(),
        ),
        each(
            "power.when-low",
            one_of_all(&PowerAction::OF_BATTERY),
            action(power.when_low),
        ),
        each(
            "power.nearly-empty",
            Kind::Percent { max: 20 },
            power.nearly_empty.into(),
        ),
        each(
            "power.when-nearly-empty",
            one_of_all(&PowerAction::OF_BATTERY),
            action(power.when_nearly_empty),
        ),
        each(
            "power.stop-charging-at-80",
            Kind::Switch,
            power.stop_charging_at_80.into(),
        ),
        each(
            "power-on-battery.lid",
            one_of_all(&PowerAction::OF_LID),
            action(power_on_battery.lid),
        )
        .sensitive(),
        each(
            "power-on-battery.mode",
            modes(),
            mode(power_on_battery.mode),
        ),
        each(
            "power-on-battery.darker",
            Kind::Switch,
            power_on_battery.darker.into(),
        ),
        // Which layouts there are is in `system.keyboard`.
        system("keyboard.repeat-after", Live, integer(100, 2000)).starts_as(keys.repeat_after),
        system("keyboard.repeats-per-second", Live, integer(1, 60))
            .starts_as(keys.repeats_per_second),
        system("keyboard.num-lock", Live, Kind::Switch).starts_as(keys.num_lock),
        system(
            "keyboard.caps-lock",
            Live,
            one_of_all(&crate::CapsLock::ALL),
        )
        .starts_as(name_of(&keys.caps_lock)),
        system(
            "keyboard.next-layout",
            Live,
            one_of_all(&crate::NextLayout::ALL),
        )
        .starts_as(name_of(&keys.next_layout)),
        system("keyboard.show-layout", Live, Kind::Switch).starts_as(keys.show_layout),
        // Links in the set of apps. Some apps need a build all the same: `activation_of` knows which.
        system("software.apps", Live, list(text(Format::App))),
        // `nix/modules/packages.nix` tells the package tools. Zero turns it off.
        system("packages.minimum-days", Rebuild, integer(0, 365))
            .starts_as(crate::Packages::default().minimum_days)
            .sensitive(),
        // The launcher of Cargo reads them when it needs them, so they need no build.
        system(
            "packages.exceptions",
            Live,
            Kind::Map {
                keys: Format::CrateVersion,
                of: Box::new(text(Format::Line)),
            },
        ),
        // Beside the set of apps. The profile service gets them.
        system(
            "software.flathub",
            Live,
            Kind::Map {
                keys: Format::App,
                of: Box::new(text(Format::Commit)),
            },
        ),
        // The same. Whoever can change an address chooses what runs here, so a review has it first.
        system(
            "software.files",
            Live,
            Kind::Map {
                keys: Format::FileApp,
                of: Box::new(table(vec![
                    needs("title", text(Format::Line)),
                    may_have("version", text(Format::Line)),
                    needs("address", text(Format::FileAddress)),
                    needs("sha256", text(Format::Sha256)),
                ])),
            },
        )
        .sensitive(),
        system(
            "taskbar",
            Live,
            table(vec![needs("pins", ordered_list(text(Format::Line)))]),
        ),
        system(
            "tray-icons",
            Live,
            Kind::Map {
                keys: Format::Line,
                of: Box::new(choice(&["tray", "arrow", "hidden"])),
            },
        ),
        // An app by the ID of its desktop file, which is any name that a file can have.
        system(
            "start-menu",
            Live,
            Kind::Map {
                keys: Format::Line,
                of: Box::new(text(Format::MenuFolder)),
            },
        ),
        system(
            "open-with",
            Live,
            Kind::Map {
                keys: Format::FileKind,
                of: Box::new(text(Format::Opener)),
            },
        )
        .sensitive(),
    ];
    profile.extend(pointing());
    let map = |of| Kind::Map {
        keys: Format::Line,
        of: Box::new(of),
    };
    let projects = |of| Kind::Map {
        keys: Format::BuildProject,
        of: Box::new(of),
    };
    let width = || Kind::Number {
        min: 0.0,
        max: 65535.0,
    };
    let tools = || {
        table(vec![
            may_have(
                "backend",
                choice(&["llvm", "cranelift", "cranelift-workspace", "project"]),
            ),
            may_have("linker", choice(&["mold", "wild", "project"])),
            may_have("packages", map(choice(&["llvm", "cranelift"]))),
        ])
    };
    profile.extend([
        private(
            "mail",
            Live,
            table(vec![
                may_have("accounts", ordered_list(text(Format::MailAddress))),
                may_have("selected", text(Format::MailAddress)),
                may_have("width", width()),
                may_have("logos", list(text(Format::MailAddress))),
                may_have(
                    "render",
                    Kind::Map {
                        keys: Format::MailAddress,
                        of: Box::new(list(text(Format::MailAddress))),
                    },
                ),
                may_have(
                    "pictures",
                    Kind::Map {
                        keys: Format::MailAddress,
                        of: Box::new(list(text(Format::MailAddress))),
                    },
                ),
            ]),
        )
        .sensitive(),
        private(
            "build-monitor",
            Live,
            table(vec![
                may_have("split", width()),
                may_have("wrap", Kind::Switch),
                may_have("columns", app_settings::columns()),
                may_have("live-columns", app_settings::columns()),
            ]),
        ),
        entry(
            "build-server",
            Scope::Host,
            Storage::Profile,
            Live,
            table(vec![
                may_have("enabled", Kind::Switch),
                may_have("mode", choice(&["local", "remote", "normal"])),
                may_have("incoming", Kind::Switch),
                may_have("remote", text(Format::BuildAddress)),
                may_have(
                    "limits",
                    table(vec![
                        may_have("parallel", integer(0, 1024)),
                        may_have("cpu-percent", integer(1, 100)),
                        may_have("memory-percent", integer(1, 100)),
                        may_have("history", integer(1, 100_000)),
                        may_have("cache-gib", integer(0, 65536)),
                    ]),
                ),
                may_have(
                    "projects",
                    projects(table(vec![
                        may_have("network", Kind::Switch),
                        may_have("kvm", Kind::Switch),
                        may_have("fuse", Kind::Switch),
                    ])),
                ),
            ]),
        )
        .sensitive(),
        private(
            "build-tools",
            Live,
            table(vec![
                may_have("defaults", tools()),
                may_have("projects", projects(tools())),
            ]),
        )
        .sensitive(),
    ]);
    profile.extend(app_settings::entries());
    for event in SoundEvent::ALL {
        let key = format!("sounds.{}", event.name());
        profile.push(system(&key, Live, text(Format::Sound)).starts_as("doma"));
    }
    profile.extend(SERVICES.iter().map(|&(name, on, sensitive)| Entry {
        sensitive,
        ..system(&format!("services.{name}"), Rebuild, Kind::Switch).starts_as(on)
    }));
    profile.push(system(
        "printing.drivers",
        Rebuild,
        list(choice(&PRINTER_DRIVERS)),
    ));
    profile.extend([
        // Which ones the computer can't do without is in `crates/units/services.toml`, and `nix/modules/services.nix` refuses them.
        system(
            "service-start",
            Rebuild,
            Kind::Map {
                keys: Format::ServiceName,
                of: Box::new(choice(&["never", "when-needed", "by-itself"])),
            },
        ),
        system("system.kernel", Reboot, choice(&["default", "latest"])).starts_as("default"),
        private("system.language", Rebuild, text(Format::Locale))
            .starts_as(system_defaults.language),
        private("system.formats", Rebuild, text(Format::Locale)),
        private("system.keyboard", Rebuild, text(Format::Keyboard))
            .starts_as(system_defaults.keyboard),
        // The session manager follows both.
        private("system.time-zone", Live, text(Format::TimeZone))
            .starts_as(system_defaults.time_zone),
        private("system.automatic-time", Live, Kind::Switch)
            .starts_as(system_defaults.automatic_time),
        system("network.open-ports", Rebuild, list(integer(1, 65535))).sensitive(),
        // The first server is asked first.
        system(
            "network.dns",
            Rebuild,
            ordered_list(text(Format::DnsServer)),
        )
        .sensitive(),
        system("network.proxy", Rebuild, text(Format::Proxy)).sensitive(),
        system("network.certificates", Rebuild, list(text(Format::Asset))).sensitive(),
        system(
            "nix.caches",
            Rebuild,
            list_by(
                "url",
                table(vec![
                    needs("url", text(Format::CacheAddress)),
                    needs("key", text(Format::CacheKey)),
                ]),
            ),
        )
        .sensitive(),
        system(
            "shortcut",
            Live,
            list_by(
                "keys",
                one_of(
                    vec![needs("keys", text(Format::Keys))],
                    vec![
                        may_have("open", text(Format::App)),
                        may_have("run", text(Format::Command)),
                        may_have("do", choice(ACTIONS)),
                    ],
                ),
            ),
        )
        .sensitive(),
        system(
            "startup",
            Live,
            ordered_list(one_of(
                Vec::new(),
                vec![
                    may_have("open", text(Format::App)),
                    may_have("run", text(Format::Command)),
                ],
            )),
        )
        .sensitive(),
        system("keep.folders", Live, list(text(Format::Folder))),
        system("keep.files", Live, list(text(Format::RegularFile))),
        // Nobody else has to know what the owner doesn't mind losing.
        private("keep.temporary", Live, list(text(Format::HomePath))),
        system(
            "files",
            Live,
            Kind::Map {
                keys: Format::HomePath,
                of: Box::new(table(vec![
                    needs("include", Kind::Switch),
                    Field {
                        only_with: Some("include".into()),
                        ..may_have("encrypted", Kind::Switch).starts_as(false)
                    },
                ])),
            },
        ),
        private("storage.versions-days", Live, integer(0, 3650)).starts_as(days.versions_days),
        private("storage.cleared-days", Live, integer(0, 3650)).starts_as(days.cleared_days),
        private("account.name", Rebuild, text(Format::LoginName))
            .required()
            .sensitive(),
        private("account.full-name", Rebuild, text(Format::PersonName)),
        private("account.picture", Live, one_of_all(&Portrait::ALL)),
        private("git.private", Live, text(Format::GitAddress)),
        private(
            "wifi",
            Rebuild,
            list_by(
                "name",
                table(vec![
                    needs("name", text(Format::Wifi)),
                    may_have("password", text(Format::Secret)),
                    Field {
                        only_with: Some("password".into()),
                        ..may_have("account", Kind::Switch)
                    },
                ]),
            ),
        ),
        each("changes.automatic", Kind::Switch, false.into()),
        each("changes.auto-commit", Kind::Switch, true.into()),
        each("changes.auto-push", Kind::Switch, true.into()),
        system("security.known-holes", Live, Kind::Switch)
            .starts_as(crate::Security::default().known_holes),
        system("security.keys-in-files", Live, Kind::Switch)
            .starts_as(crate::Security::default().keys_in_files),
        // A part of the system, so that no program can turn it off by changing a file.
        system("security.nothing-by-itself", Rebuild, Kind::Switch)
            .starts_as(crate::Security::default().nothing_by_itself)
            .sensitive(),
        // `nix/modules/guard.nix` puts it into the system.
        system("security.ask-for-root", Rebuild, Kind::Switch)
            .starts_as(crate::Security::default().ask_for_root)
            .sensitive(),
        system("security.keys-in-pushes", Live, Kind::Switch)
            .starts_as(crate::Security::default().keys_in_pushes)
            .sensitive(),
        system("security.new-projects", Rebuild, Kind::Switch)
            .starts_as(crate::Security::default().new_projects)
            .sensitive(),
        // The session manager asks, and reads it from the profile.
        system("security.default-apps", Live, Kind::Switch)
            .starts_as(crate::Security::default().default_apps)
            .sensitive(),
        // `nix/modules/doma-keys.nix` puts these three into the system.
        system("security.doma-keys", Rebuild, Kind::Switch)
            .starts_as(crate::Security::default().doma_keys)
            .sensitive(),
        system("keys.firefox", Rebuild, Kind::Switch).starts_as(crate::Keys::default().firefox),
        system("keys.close-with-screen", Rebuild, Kind::Switch)
            .starts_as(crate::Keys::default().close_with_screen)
            .sensitive(),
    ]);

    let hardware = vec![
        host(
            "platform",
            Reboot,
            choice(&["x86_64-linux", "aarch64-linux"]),
        ),
        host("firmware", Reboot, Kind::Switch),
        host("microcode", Reboot, choice(&["amd", "intel"])),
        host("kernel-modules", Reboot, list(text(Format::Module))),
        host("initrd-modules", Reboot, list(text(Format::Module))),
        host("graphics", Reboot, list(text(Format::Module))),
        host(
            "disk",
            Reboot,
            list_by(
                "device",
                table(vec![
                    needs("device", text(Format::Device)),
                    may_have("encrypted", Kind::Switch).starts_as(false),
                    may_have("boot", text(Format::Line)),
                ]),
            ),
        ),
        host(
            "display",
            Live,
            list_by(
                "name",
                table(vec![
                    needs("name", text(Format::Line)),
                    may_have("on", Kind::Switch).starts_as(true),
                    may_have("main", Kind::Switch).starts_as(false),
                    needs("x", integer(i32::MIN.into(), i32::MAX.into())),
                    needs("y", integer(i32::MIN.into(), i32::MAX.into())),
                    needs("width", integer(1, 65535)),
                    needs("height", integer(1, 65535)),
                    needs("refresh", integer(1, 10_000_000)),
                    may_have(
                        "scale",
                        Kind::Number {
                            min: 0.25,
                            max: 10.0,
                        },
                    )
                    .starts_as(1.0),
                    may_have(
                        "rotation",
                        Kind::Integer {
                            min: 0,
                            max: 270,
                            step: 90,
                        },
                    )
                    .starts_as(0),
                ]),
            ),
        ),
        // The names of the displays that are plugged in together.
        host(
            "projection",
            Live,
            Kind::Map {
                keys: Format::Line,
                of: Box::new(choice(&Projection::ALL.map(Projection::name))),
            },
        ),
    ];
    Schema {
        version: SCHEMA,
        profile,
        hardware,
    }
}

/// A text from a file, safe to print and never long.
pub(crate) fn shown(text: &str) -> String {
    const LONGEST: usize = 60;
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => printable(&text[..end]) + "…",
        None => printable(text),
    }
}

/// A text without control characters, which a terminal would act on.
pub(crate) fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || reorders_text(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Characters that make a line read differently from what it says. They could hide a command from a review.
fn reorders_text(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

impl Kind {
    /// Fits after "has to be".
    pub(crate) fn expected(&self) -> String {
        match self {
            Kind::Text { format } => format.expected().into(),
            Kind::Choice { .. } => "text in quotes".into(),
            Kind::IntegerChoice { .. } => "a whole number".into(),
            Kind::Array { length, .. } => format!("a list of {length} items"),
            Kind::Switch => "true or false".into(),
            Kind::Integer { .. } => "a whole number".into(),
            Kind::Minutes { .. } => "a number of minutes, or \"never\"".into(),
            Kind::Percent { .. } => "a number of percent, or \"never\"".into(),
            Kind::Number { .. } => "a number".into(),
            Kind::List { of, .. } => match &**of {
                Kind::Text { .. } | Kind::Choice { .. } => "a list of text".into(),
                Kind::Integer { .. } => "a list of whole numbers".into(),
                Kind::Table { .. } => "a list of tables".into(),
                _ => "a list".into(),
            },
            Kind::Table { fields, .. } => {
                let example: Vec<String> = fields
                    .iter()
                    .filter(|f| f.required)
                    .map(|f| format!("{} = …", f.key))
                    .collect();
                if example.is_empty() {
                    "a table".into()
                } else {
                    format!("a table such as {{ {} }}", example.join(", "))
                }
            }
            Kind::Map { .. } => "a section".into(),
            Kind::Anything => "something else".into(),
        }
    }
}

/// `"open", "run" or "do"`.
pub(crate) fn one_of_these<S: AsRef<str>>(names: &[S], or: &str) -> String {
    let quoted: Vec<String> = names
        .iter()
        .map(|name| format!("\"{}\"", shown(name.as_ref())))
        .collect();
    match quoted.as_slice() {
        [] => "nothing".into(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} {or} {last}", first.join(", ")),
    }
}

/// Why a text doesn't fit its format.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Misfit {
    /// The setting "has to be" what [`Format::expected`] says. With a code.
    Expected(&'static str),
    /// A code and a whole sentence that says it better.
    Sentence(String, String),
}

const FROM_DOMA: &str = "doma:";

/// `harbor` for `doma:harbor`: a picture that comes with Doma, so that no file goes along with the profile.
pub fn from_doma(file: &str) -> Option<&str> {
    let name = file.strip_prefix(FROM_DOMA)?;
    let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    (!name.is_empty() && name.chars().all(fits)).then_some(name)
}

impl Format {
    /// Whether a text of this format is the path of a file in the profile, which goes wherever the profile goes.
    pub fn names_file(self, text: &str) -> bool {
        match self {
            Format::Asset => true,
            Format::Picture => from_doma(text).is_none(),
            Format::Sound => !matches!(text, "doma" | "none"),
            _ => false,
        }
    }

    /// Fits after "has to be".
    fn expected(self) -> &'static str {
        match self {
            Format::Line | Format::Unknown | Format::ProfileName => "text in quotes, on one line",
            Format::MailAddress => "one email address",
            Format::BuildAddress => "an IP address and port",
            Format::BuildProject => "a build project identifier",
            Format::Command => "a command such as \"notify-send hello\"",
            Format::App => "the name of an app such as \"blender\"",
            Format::Keys => "keys such as \"Super+B\"",
            Format::Folder => "a folder such as \"~/Documents\"",
            Format::RegularFile => "a file such as \"~/notes.txt\"",
            Format::HomePath => "a path such as \"~/test.txt\"",
            Format::Asset => "a file in the profile such as \"assets/harbor.jpg\"",
            Format::Picture => {
                "a file in the profile such as \"assets/beach.jpg\", or one of Doma's pictures such as \"doma:harbor\""
            }
            Format::Sound => {
                "a sound file in the profile such as \"assets/ding.wav\", or \"doma\", or \"none\""
            }
            Format::Build => {
                "a release such as \"1.0\" or an address such as \"https://example.org/doma#main\""
            }
            Format::Clock => "a time such as \"20:00\"",
            Format::LoginName => {
                "a login name such as \"alex\", with up to 32 small letters, digits, \"-\" and \"_\""
            }
            Format::PersonName => "a name of up to 80 characters, without a colon",
            Format::Locale => "a language such as \"en_US.UTF-8\"",
            Format::Keyboard => "a keyboard layout such as \"us\" or \"us(intl)\"",
            Format::TimeZone => "a time zone such as \"Europe/Berlin\"",
            Format::DnsServer => "an IP address such as \"9.9.9.9\"",
            Format::Proxy => "an address such as \"http://proxy.example.org:8080\"",
            Format::CacheAddress => "an address such as \"https://cache.example.org\"",
            Format::CacheKey => {
                "a public key: a name, a colon and 44 characters, such as \"cache.example.org-1:…=\""
            }
            Format::GitAddress => "an address such as \"git@example.org:me/doma.git\"",
            Format::Wifi => "the name of a network, up to 32 bytes long",
            Format::Secret => "the name of a file in secrets/, without the folder and without .age",
            Format::Device => "a path such as \"/dev/disk/by-id/…\"",
            Format::Module => "the name of a driver such as \"amdgpu\"",
            Format::MenuFolder => {
                "a folder of the Start menu such as \"Work\" or \"Work/Drawing\", or \"\" for none"
            }
            Format::Commit => "the commit of an app on Flathub, which has 64 digits",
            Format::FileApp => {
                "an app from a file, such as \"zcode.\" and the first 32 digits of its SHA-256"
            }
            Format::FileAddress => {
                "an address that starts with https:// and has no name or password in it"
            }
            Format::Sha256 => "the SHA-256 of a file, which has 64 digits",
            Format::CrateVersion => "a Rust package and its version, such as \"zbus@6.10.0\"",
            Format::FileKind => "a kind of file such as \"text/plain\" or \"image/png\"",
            Format::Opener => "the name of an app such as \"gimp\" or \"org.inkscape.Inkscape\"",
            Format::ServiceName => "the name of a service such as \"docker\"",
        }
    }

    /// The canonical form of a text, or why it doesn't fit. Whether a file is there is checked elsewhere, because that
    /// needs the disk.
    pub(crate) fn check(self, text: &str) -> Result<String, Misfit> {
        let own_words = |p: Problem| Misfit::Sentence(p.code, p.message);
        match self {
            Format::Folder => return crate::check_folder(text).map_err(own_words),
            Format::Keys => return canonical_keys(text).map_err(own_words),
            Format::RegularFile => {
                let path = crate::check_folder(text).map_err(own_words)?;
                if path == "~/" {
                    return Err(Misfit::Sentence(
                        "bad-path".into(),
                        "Choose a file inside Home.".into(),
                    ));
                }
                return Ok(path);
            }
            Format::HomePath => {
                return crate::check_folder(text).map_err(|_| {
                    let message = format!(
                        "\"{}\" can't be in [files]. Write a path that starts with \"~/\" and has no \"..\", such as \"~/test.txt\".",
                        shown(text)
                    );
                    Misfit::Sentence("bad-path".into(), message)
                });
            }
            _ => {}
        }
        if self.fits(text) {
            return Ok(text.to_owned());
        }
        let sentence = |code: &str, rest: &str| {
            Misfit::Sentence(code.into(), format!("\"{}\" {rest}", shown(text)))
        };
        Err(match self {
            Format::ProfileName => sentence(
                "bad-name",
                "can't be the name of a profile. Use 1 to 80 characters.",
            ),
            Format::App => sentence("bad-package", "can't be the name of a package"),
            Format::Proxy => sentence(
                "bad-address",
                "isn't an address. It has to start with http:// or https://.",
            ),
            Format::CacheAddress => sentence(
                "bad-address",
                "isn't an address. It has to start with https://.",
            ),
            Format::GitAddress => sentence(
                "bad-address",
                "isn't an address. It has to start with https:// or ssh://, or look like git@example.org:me/doma.git.",
            ),
            Format::Build => Misfit::Expected("bad-build"),
            Format::Clock => Misfit::Expected("wrong-type"),
            _ => Misfit::Expected("bad-value"),
        })
    }

    fn fits(self, text: &str) -> bool {
        if self == Format::Command {
            let odd = |c: char| (c.is_control() && c != '\n' && c != '\t') || reorders_text(c);
            return !text.trim().is_empty() && !text.contains(odd);
        }
        if self == Format::MenuFolder && text.is_empty() {
            return true;
        }
        if text.trim().is_empty() || text.contains(|c: char| c.is_control() || reorders_text(c)) {
            return false;
        }
        match self {
            // Each of them is one more menu, and they have to fit beside each other.
            Format::MenuFolder => {
                text.split('/').count() <= 3
                    && text.split('/').all(|name| {
                        !name.is_empty() && name.trim() == name && name.chars().count() <= 40
                    })
            }
            Format::Line | Format::Asset | Format::Unknown => true,
            Format::MailAddress => {
                text.len() <= 254
                    && text.is_ascii()
                    && !text.contains([' ', '<', '>', ',', ';'])
                    && text.split_once('@').is_some_and(|(name, domain)| {
                        !name.is_empty() && !domain.is_empty() && !domain.contains('@')
                    })
            }
            Format::BuildAddress => text.parse::<std::net::SocketAddr>().is_ok_and(|addr| {
                addr.port() != 0 && !addr.ip().is_multicast() && !addr.ip().is_unspecified()
            }),
            Format::BuildProject => text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()),
            Format::Commit | Format::Sha256 => text.len() == 64 && is_hex(text),
            // It becomes the name of a folder.
            Format::FileApp => text.split_once('.').is_some_and(|(name, digits)| {
                name.len() <= 40
                    && name.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && !name.contains(|c: char| c.is_ascii_uppercase())
                    && only(name, "-")
                    && digits.len() == 32
                    && is_hex(digits)
            }),
            // The same as `doma_downloads::origin::is_address`. Some programs take a `\` for a `/`, and then another computer
            // than the one that is shown.
            Format::FileAddress => {
                let rest = text.strip_prefix("https://").unwrap_or_default();
                let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
                text.len() <= 2048
                    && is_address(text, &["https"])
                    && !text.contains(|c: char| c == '\\' || c.is_control())
                    && !host.contains('@')
            }
            Format::FileKind => text.split_once('/').is_some_and(|(group, name)| {
                let is_part = |part: &str| {
                    part.starts_with(|c: char| c.is_ascii_alphanumeric())
                        && !part.contains(|c: char| c.is_ascii_uppercase())
                        && only(part, "!#$&-^_.+")
                };
                text.len() <= 255 && is_part(group) && is_part(name)
            }),
            // Both go on the command line of Cargo.
            Format::CrateVersion => text.split_once('@').is_some_and(|(name, version)| {
                name.len() <= 64
                    && name.starts_with(|c: char| c.is_ascii_alphabetic())
                    && only(name, "-_")
                    && version.len() <= 64
                    && version.starts_with(|c: char| c.is_ascii_digit())
                    && version.split('.').count() >= 3
                    && only(version, ".-+")
            }),
            // The same as `doma_units::is_name`. It becomes a name in a NixOS module.
            Format::ServiceName => {
                let kinds = [
                    ".service", ".socket", ".target", ".mount", ".timer", ".slice", ".scope",
                ];
                text.len() <= 200
                    && !text.starts_with(['-', '.', '@'])
                    && !text.ends_with('@')
                    && !kinds.iter().any(|kind| text.ends_with(kind))
                    && only(text, ":-_.\\@")
            }
            // It goes into a list of other programs, where these have a meaning, and names a file.
            Format::Opener => {
                text.len() <= 247
                    && text.trim() == text
                    && !text.starts_with('.')
                    && !text.contains(['/', ';', '=', '[', '\\'])
            }
            Format::Picture => !text.starts_with(FROM_DOMA) || from_doma(text).is_some(),
            Format::Sound => !self.names_file(text) || text.to_ascii_lowercase().ends_with(".wav"),
            // These have checks of their own.
            Format::Command
            | Format::Folder
            | Format::RegularFile
            | Format::HomePath
            | Format::Keys => true,
            Format::ProfileName => text.chars().count() <= 80,
            Format::App => text.split('.').all(|part| {
                part.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                    && only(part, "_-+'")
            }),
            Format::Build => is_release(text) || is_address(text, &["https", "ssh"]),
            Format::Clock => is_clock(text),
            Format::LoginName => {
                text.len() <= 32
                    && text != "root"
                    && text.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
                    && !text.contains(|c: char| c.is_ascii_uppercase())
                    && only(text, "_-")
            }
            // A colon separates the fields of /etc/passwd.
            Format::PersonName => text.chars().count() <= 80 && !text.contains(':'),
            Format::Locale => is_locale(text),
            Format::Keyboard => {
                text.starts_with(|c: char| c.is_ascii_alphabetic()) && only(text, "_-,()+")
            }
            Format::TimeZone => text.split('/').all(|part| {
                part.starts_with(|c: char| c.is_ascii_alphabetic()) && only(part, "_-+")
            }),
            Format::DnsServer => {
                let (address, name) = match text.split_once('#') {
                    Some((address, name)) => (address, Some(name)),
                    None => (text, None),
                };
                address.parse::<IpAddr>().is_ok()
                    && name.is_none_or(|n| !n.is_empty() && only(n, ".-"))
            }
            Format::Proxy => is_address(text, &["http", "https"]),
            Format::CacheAddress => {
                is_address(text, &["https", "http", "s3", "ssh", "ssh-ng"])
                    || text
                        .strip_prefix("file:///")
                        .is_some_and(|path| !path.contains(char::is_whitespace))
            }
            Format::CacheKey => is_cache_key(text),
            Format::GitAddress => is_git_address(text),
            Format::Wifi => text.len() <= 32,
            Format::Secret => !text.contains('/') && !text.starts_with(['.', '-']),
            // Virtual machines have no names under /dev/disk/by-id, so any device will do.
            Format::Device => text.strip_prefix("/dev/").is_some_and(|rest| {
                rest.split('/').all(|part| {
                    !matches!(part, "" | "." | "..") && !part.contains(char::is_whitespace)
                })
            }),
            Format::Module => only(text, "_-"),
        }
    }
}

/// `1.0`, `1.0.2` or `1.0-rc1`.
fn is_release(text: &str) -> bool {
    let (numbers, kind) = match text.split_once('-') {
        Some((numbers, kind)) => (numbers, Some(kind)),
        None => (text, None),
    };
    let count = numbers.split('.').count();
    (2..=3).contains(&count)
        && numbers
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && kind.is_none_or(|k| !k.is_empty() && only(k, "."))
}

/// Only ASCII letters, digits and these characters.
fn only(text: &str, also: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_alphanumeric() || also.contains(c))
}

/// Whether a profile can name this address for the file of an app.
pub fn is_file_address(text: &str) -> bool {
    Format::FileAddress.check(text).is_ok()
}

/// With small letters only.
fn is_hex(text: &str) -> bool {
    text.bytes()
        .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_clock(text: &str) -> bool {
    let two_digits = |part: &str, below: u8| {
        part.len() == 2
            && part.bytes().all(|b| b.is_ascii_digit())
            && part.parse::<u8>().is_ok_and(|n| n < below)
    };
    text.split_once(':')
        .is_some_and(|(hour, minute)| two_digits(hour, 24) && two_digits(minute, 60))
}

/// `scheme://host…`, without spaces. Nix and the shell separate addresses by them.
fn is_address(text: &str, schemes: &[&str]) -> bool {
    text.split_once("://").is_some_and(|(scheme, rest)| {
        schemes.contains(&scheme)
            && rest.starts_with(|c: char| c.is_alphanumeric() || c == '[')
            && !rest.contains(char::is_whitespace)
    })
}

/// Nix refuses to do anything at all while one of its keys is malformed, so this is strict.
fn is_cache_key(text: &str) -> bool {
    text.split_once(':').is_some_and(|(name, key)| {
        !name.is_empty()
            && !name.contains(char::is_whitespace)
            && key.len() == 44
            && key.strip_suffix('=').is_some_and(|k| only(k, "+/"))
    })
}

/// `en_US.UTF-8`, `de_AT@euro` or `C.UTF-8`: a language, a country, an encoding and a variant. A name such as `german` or
/// `en-US` would only fail much later, when the system is built.
fn is_locale(text: &str) -> bool {
    let (text, variant) = match text.split_once('@') {
        Some((text, variant)) => (text, Some(variant)),
        None => (text, None),
    };
    let (text, encoding) = match text.split_once('.') {
        Some((text, encoding)) => (text, Some(encoding)),
        None => (text, None),
    };
    let (language, country) = match text.split_once('_') {
        Some((language, country)) => (language, Some(country)),
        None => (text, None),
    };
    let is_language =
        (2..=3).contains(&language.len()) && language.bytes().all(|b| b.is_ascii_lowercase());
    let is_country = |c: &str| {
        c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase())
            || c.len() == 3 && c.bytes().all(|b| b.is_ascii_digit())
    };
    let is_name = |text: &str| !text.is_empty() && only(text, "-");
    (is_language && country.is_none_or(is_country)
        || country.is_none() && matches!(language, "C" | "POSIX"))
        && encoding.is_none_or(is_name)
        && variant.is_none_or(is_name)
}

/// The names of the IANA time zone database, 2026f, by their areas. A newer one may have more, so a name that is missing
/// here is only worth a notice.
const TIME_ZONES: &[(&str, &str)] = &[
    (
        "",
        "CET CST6CDT Cuba EET EST EST5EDT Egypt Eire GB GB-Eire GMT GMT+0 GMT-0 GMT0 Greenwich HST Hongkong \
         Iceland Iran Israel Jamaica Japan Kwajalein Libya MET MST MST7MDT NZ NZ-CHAT Navajo PRC PST8PDT \
         Poland Portugal ROC ROK Singapore Turkey UCT UTC Universal W-SU WET Zulu",
    ),
    (
        "Africa",
        "Abidjan Accra Addis_Ababa Algiers Asmara Asmera Bamako Bangui Banjul Bissau Blantyre Brazzaville \
         Bujumbura Cairo Casablanca Ceuta Conakry Dakar Dar_es_Salaam Djibouti Douala El_Aaiun Freetown \
         Gaborone Harare Johannesburg Juba Kampala Khartoum Kigali Kinshasa Lagos Libreville Lome Luanda \
         Lubumbashi Lusaka Malabo Maputo Maseru Mbabane Mogadishu Monrovia Nairobi Ndjamena Niamey Nouakchott \
         Ouagadougou Porto-Novo Sao_Tome Timbuktu Tripoli Tunis Windhoek",
    ),
    (
        "America",
        "Adak Anchorage Anguilla Antigua Araguaina Aruba Asuncion Atikokan Atka Bahia Bahia_Banderas Barbados \
         Belem Belize Blanc-Sablon Boa_Vista Bogota Boise Buenos_Aires Cambridge_Bay Campo_Grande Cancun \
         Caracas Catamarca Cayenne Cayman Chicago Chihuahua Ciudad_Juarez Coral_Harbour Cordoba Costa_Rica \
         Coyhaique Creston Cuiaba Curacao Danmarkshavn Dawson Dawson_Creek Denver Detroit Dominica Edmonton \
         Eirunepe El_Salvador Ensenada Fort_Nelson Fort_Wayne Fortaleza Glace_Bay Godthab Goose_Bay \
         Grand_Turk Grenada Guadeloupe Guatemala Guayaquil Guyana Halifax Havana Hermosillo Indianapolis \
         Inuvik Iqaluit Jamaica Jujuy Juneau Knox_IN Kralendijk La_Paz Lima Los_Angeles Louisville \
         Lower_Princes Maceio Managua Manaus Marigot Martinique Matamoros Mazatlan Mendoza Menominee Merida \
         Metlakatla Mexico_City Miquelon Moncton Monterrey Montevideo Montreal Montserrat Nassau New_York \
         Nipigon Nome Noronha Nuuk Ojinaga Panama Pangnirtung Paramaribo Phoenix Port-au-Prince Port_of_Spain \
         Porto_Acre Porto_Velho Puerto_Rico Punta_Arenas Rainy_River Rankin_Inlet Recife Regina Resolute \
         Rio_Branco Rosario Santa_Isabel Santarem Santiago Santo_Domingo Sao_Paulo Scoresbysund Shiprock \
         Sitka St_Barthelemy St_Johns St_Kitts St_Lucia St_Thomas St_Vincent Swift_Current Tegucigalpa Thule \
         Thunder_Bay Tijuana Toronto Tortola Vancouver Virgin Whitehorse Winnipeg Yakutat Yellowknife",
    ),
    (
        "America/Argentina",
        "Buenos_Aires Catamarca ComodRivadavia Cordoba Jujuy La_Rioja Mendoza Rio_Gallegos Salta San_Juan \
         San_Luis Tucuman Ushuaia",
    ),
    (
        "America/Indiana",
        "Indianapolis Knox Marengo Petersburg Tell_City Vevay Vincennes Winamac",
    ),
    ("America/Kentucky", "Louisville Monticello"),
    ("America/North_Dakota", "Beulah Center New_Salem"),
    (
        "Antarctica",
        "Casey Davis DumontDUrville Macquarie Mawson McMurdo Palmer Rothera South_Pole Syowa Troll Vostok",
    ),
    ("Arctic", "Longyearbyen"),
    (
        "Asia",
        "Aden Almaty Amman Anadyr Aqtau Aqtobe Ashgabat Ashkhabad Atyrau Baghdad Bahrain Baku Bangkok Barnaul \
         Beirut Bishkek Brunei Calcutta Chita Choibalsan Chongqing Chungking Colombo Dacca Damascus Dhaka \
         Dili Dubai Dushanbe Famagusta Gaza Harbin Hebron Ho_Chi_Minh Hong_Kong Hovd Irkutsk Istanbul Jakarta \
         Jayapura Jerusalem Kabul Kamchatka Karachi Kashgar Kathmandu Katmandu Khandyga Kolkata Krasnoyarsk \
         Kuala_Lumpur Kuching Kuwait Macao Macau Magadan Makassar Manila Muscat Nicosia Novokuznetsk \
         Novosibirsk Omsk Oral Phnom_Penh Pontianak Pyongyang Qatar Qostanay Qyzylorda Rangoon Riyadh Saigon \
         Sakhalin Samarkand Seoul Shanghai Singapore Srednekolymsk Taipei Tashkent Tbilisi Tehran Tel_Aviv \
         Thimbu Thimphu Tokyo Tomsk Ujung_Pandang Ulaanbaatar Ulan_Bator Urumqi Ust-Nera Vientiane \
         Vladivostok Yakutsk Yangon Yekaterinburg Yerevan",
    ),
    (
        "Atlantic",
        "Azores Bermuda Canary Cape_Verde Faeroe Faroe Jan_Mayen Madeira Reykjavik South_Georgia St_Helena \
         Stanley",
    ),
    (
        "Australia",
        "ACT Adelaide Brisbane Broken_Hill Canberra Currie Darwin Eucla Hobart LHI Lindeman Lord_Howe \
         Melbourne NSW North Perth Queensland South Sydney Tasmania Victoria West Yancowinna",
    ),
    ("Brazil", "Acre DeNoronha East West"),
    (
        "Canada",
        "Atlantic Central Eastern Mountain Newfoundland Pacific Saskatchewan Yukon",
    ),
    ("Chile", "Continental EasterIsland"),
    (
        "Etc",
        "GMT GMT+0 GMT+1 GMT+10 GMT+11 GMT+12 GMT+2 GMT+3 GMT+4 GMT+5 GMT+6 GMT+7 GMT+8 GMT+9 GMT-0 GMT-1 \
         GMT-10 GMT-11 GMT-12 GMT-13 GMT-14 GMT-2 GMT-3 GMT-4 GMT-5 GMT-6 GMT-7 GMT-8 GMT-9 GMT0 Greenwich \
         UCT UTC Universal Zulu",
    ),
    (
        "Europe",
        "Amsterdam Andorra Astrakhan Athens Belfast Belgrade Berlin Bratislava Brussels Bucharest Budapest \
         Busingen Chisinau Copenhagen Dublin Gibraltar Guernsey Helsinki Isle_of_Man Istanbul Jersey \
         Kaliningrad Kiev Kirov Kyiv Lisbon Ljubljana London Luxembourg Madrid Malta Mariehamn Minsk Monaco \
         Moscow Nicosia Oslo Paris Podgorica Prague Riga Rome Samara San_Marino Sarajevo Saratov Simferopol \
         Skopje Sofia Stockholm Tallinn Tirane Tiraspol Ulyanovsk Uzhgorod Vaduz Vatican Vienna Vilnius \
         Volgograd Warsaw Zagreb Zaporozhye Zurich",
    ),
    (
        "Indian",
        "Antananarivo Chagos Christmas Cocos Comoro Kerguelen Mahe Maldives Mauritius Mayotte Reunion",
    ),
    ("Mexico", "BajaNorte BajaSur General"),
    (
        "Pacific",
        "Apia Auckland Bougainville Chatham Chuuk Easter Efate Enderbury Fakaofo Fiji Funafuti Galapagos \
         Gambier Guadalcanal Guam Honolulu Johnston Kanton Kiritimati Kosrae Kwajalein Majuro Marquesas \
         Midway Nauru Niue Norfolk Noumea Pago_Pago Palau Pitcairn Pohnpei Ponape Port_Moresby Rarotonga \
         Saipan Samoa Tahiti Tarawa Tongatapu Truk Wake Wallis Yap",
    ),
    (
        "US",
        "Alaska Aleutian Arizona Central East-Indiana Eastern Hawaii Indiana-Starke Michigan Mountain Pacific \
         Samoa",
    ),
];

/// Whether a time zone is in the database, or else the name that was probably meant.
pub(crate) fn known_time_zone(name: &str) -> Result<(), Option<String>> {
    let names: Vec<String> = TIME_ZONES
        .iter()
        .flat_map(|(area, cities)| {
            cities.split_whitespace().map(move |city| match *area {
                "" => city.to_owned(),
                area => format!("{area}/{city}"),
            })
        })
        .collect();
    if names.iter().any(|known| known == name) {
        return Ok(());
    }
    Err(closest(name, names.iter().map(String::as_str)).map(String::from))
}

/// What Git understands, without the forms that run a program (`ext::`) or look like an option.
fn is_git_address(text: &str) -> bool {
    if text.starts_with('-') || text.contains("::") && !text.contains('[') {
        return false;
    }
    if text.contains("://") {
        return is_address(text, &["https", "http", "ssh", "git"])
            || text.strip_prefix("file:///").is_some_and(|p| !p.is_empty());
    }
    if text.starts_with('/') {
        return true;
    }
    // git@example.org:me/doma.git
    text.split_once(':').is_some_and(|(host, path)| {
        !host.is_empty()
            && !host.contains(['/', '[', ']'])
            && !path.is_empty()
            && !path.starts_with(['-', ':'])
            && !text.contains(char::is_whitespace)
    })
}

/// The names of keys, as xkb has them, with other spellings of each. The first one is canonical. Letters, digits, the
/// keys `F1` to `F24` and media keys aren't in this list.
const KEYS: &[&[&str]] = &[
    &["Return", "Enter"],
    &["Escape", "Esc"],
    &["Tab"],
    &["space", "Spacebar"],
    &["BackSpace"],
    &["Insert", "Ins"],
    &["Delete", "Del"],
    &["Home"],
    &["End"],
    &["Page_Up", "PageUp", "PgUp", "Prior"],
    &["Page_Down", "PageDown", "PgDown", "PgDn", "Next"],
    &["Left", "ArrowLeft"],
    &["Right", "ArrowRight"],
    &["Up", "ArrowUp"],
    &["Down", "ArrowDown"],
    &["Print", "PrintScreen", "PrtSc"],
    &["Pause"],
    &["Menu"],
    &["Caps_Lock", "CapsLock"],
    &["Num_Lock", "NumLock"],
    &["Scroll_Lock", "ScrollLock"],
    &["minus", "-"],
    &["equal", "="],
    &["comma", ","],
    &["period", "."],
    &["slash", "/"],
    &["backslash", "\\"],
    &["semicolon", ";"],
    &["apostrophe", "'"],
    &["grave", "`"],
    &["bracketleft", "["],
    &["bracketright", "]"],
    // Keys of their own on other layouts.
    &["plus", "+"],
    &["less", "<"],
    &["greater", ">"],
    &["numbersign", "#"],
    &["asterisk", "*"],
    &["exclam", "!"],
    &["quotedbl", "\""],
    &["dollar", "$"],
    &["percent", "%"],
    &["ampersand", "&"],
    &["parenleft", "("],
    &["parenright", ")"],
    &["colon", ":"],
    &["question", "?"],
    &["at", "@"],
    &["asciicircum", "^"],
    &["underscore", "_"],
    &["braceleft", "{"],
    &["bar", "|"],
    &["braceright", "}"],
    &["asciitilde", "~"],
];

/// Modifiers in the order of the canonical form, with other names for each.
const MODIFIERS: &[&[&str]] = &[
    &["Ctrl", "Control"],
    &["Alt", "Option"],
    &["Shift"],
    &[
        "Super", "Win", "Windows", "Logo", "Meta", "Cmd", "Command", "Mod4",
    ],
];

/// The canonical form of a shortcut's keys: `Ctrl+Alt+Shift+Super+Key`, with only the modifiers it has. Two shortcuts
/// are the same setting if this is the same.
///
/// The key has its xkb name, with ASCII letters in upper case: `B`, `7`, `F5`, `Return`, `Page_Up`, `minus`,
/// `XF86AudioMute`. Other letters stay themselves, such as `Ö`. Other spellings are read too: `super + b`, `Esc`, `-`.
pub fn canonical_keys(keys: &str) -> Result<String, Problem> {
    let problem = |message: String| Problem {
        code: "bad-keys".into(),
        file: None,
        line: None,
        message,
    };
    let whole = shown(keys);
    let nonsense = || {
        problem(format!(
            "\"{whole}\" isn't a shortcut. Write it like \"Super+B\"."
        ))
    };
    let trimmed = keys.trim();
    // "Ctrl++" is Ctrl and the plus key.
    let (rest, plus) = match trimmed.strip_suffix('+') {
        Some("") => (None, true),
        Some(rest) if rest.trim_end().ends_with('+') => (rest.trim_end().strip_suffix('+'), true),
        _ => (Some(trimmed), false),
    };
    let mut parts: Vec<&str> = rest
        .map(|r| r.split('+').map(str::trim).collect())
        .unwrap_or_default();
    if plus {
        parts.push("plus");
    }

    let mut held = [false; MODIFIERS.len()];
    let mut key: Option<String> = None;
    for part in parts {
        if part.is_empty() {
            return Err(nonsense());
        }
        if let Some(i) = MODIFIERS.iter().position(|names| is_named(names, part)) {
            held[i] = true;
            continue;
        }
        let name = canonical_key(part).ok_or_else(|| {
            let names = KEYS.iter().chain(MODIFIERS).flat_map(|names| names.iter());
            let hint = match closest(part, names.copied()) {
                Some(name) => format!("Did you mean \"{name}\"?"),
                None => "Write it like \"Super+B\" or \"Ctrl+Alt+Delete\".".into(),
            };
            problem(format!(
                "unknown key \"{}\" in \"{whole}\". {hint}",
                shown(part)
            ))
        })?;
        if key.replace(name).is_some() {
            return Err(problem(format!(
                "\"{whole}\" has more than one key besides Ctrl, Alt, Shift and Super. Use one."
            )));
        }
    }
    let Some(key) = key else {
        return Err(problem(format!(
            "\"{whole}\" needs another key with it, such as \"Super+B\"."
        )));
    };
    let mut out = String::new();
    for (names, held) in MODIFIERS.iter().zip(held) {
        if held {
            out.push_str(names[0]);
            out.push('+');
        }
    }
    out.push_str(&key);
    Ok(out)
}

/// Whether a shortcut takes a key away that types or edits something, because no modifier but Shift comes with it.
pub(crate) fn takes_a_typing_key(canonical: &str) -> bool {
    let (held, key) = canonical.rsplit_once('+').unwrap_or(("", canonical));
    let types = key.chars().count() == 1
        || ["Return", "Tab", "space", "BackSpace", "Delete"].contains(&key)
        // The names of characters start with small letters.
        || key.starts_with(|c: char| c.is_ascii_lowercase());
    types && (held.is_empty() || held == "Shift")
}

fn is_named(names: &[&str], part: &str) -> bool {
    names.iter().any(|name| name.eq_ignore_ascii_case(part))
}

fn canonical_key(part: &str) -> Option<String> {
    if let Some(names) = KEYS.iter().find(|names| is_named(names, part)) {
        return Some(names[0].into());
    }
    let mut chars = part.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if !c.is_alphanumeric() {
            return None;
        }
        // Some letters have no single capital, such as ß.
        let mut upper = c.to_uppercase();
        return Some(match (upper.next(), upper.next()) {
            (Some(upper), None) => upper.into(),
            _ => c.into(),
        });
    }
    if let Some(number) = part.strip_prefix(['F', 'f'])
        && !number.starts_with('0')
        && number.bytes().all(|b| b.is_ascii_digit())
        && number.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n))
    {
        return Some(format!("F{number}"));
    }
    // Media keys. There are hundreds, and a keyboard may have any of them.
    if let Some(name) = part.strip_prefix("XF86")
        && !name.is_empty()
        && only(name, "_")
    {
        return Some(part.into());
    }
    None
}

/// The name that somebody most likely meant. A tie goes to the first one.
pub(crate) fn closest<'a>(
    typed: &str,
    names: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let plain = |s: &str| s.to_lowercase().replace(['_', ' '], "-");
    let typed = plain(typed);
    // Comparing takes the product of both lengths, and nobody means a name with something this long.
    if typed.chars().count() > 100 {
        return None;
    }
    // A longer name may have more typos in it.
    let allowed = typed.chars().count().max(3) / 3;
    names
        .into_iter()
        .map(|name| (strsim::osa_distance(&typed, &plain(name)), name))
        .filter(|(distance, _)| *distance <= allowed)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> String {
        canonical_keys(text).unwrap_or_else(|p| panic!("{p}"))
    }

    #[test]
    fn shortcuts_have_one_spelling() {
        for (typed, canonical) in [
            ("Super+B", "Super+B"),
            ("super + b", "Super+B"),
            ("Shift+Ctrl+T", "Ctrl+Shift+T"),
            ("Super+Shift+Alt+Ctrl+x", "Ctrl+Alt+Shift+Super+X"),
            ("control+option+del", "Ctrl+Alt+Delete"),
            ("Win+Enter", "Super+Return"),
            ("Super+Esc", "Super+Escape"),
            ("Super+PageUp", "Super+Page_Up"),
            ("Super+Space", "Super+space"),
            ("backspace", "BackSpace"),
            ("B+Super", "Super+B"),
            ("f5", "F5"),
            ("Shift+F24", "Shift+F24"),
            ("Print", "Print"),
            ("7", "7"),
            ("Ctrl++", "Ctrl+plus"),
            ("Ctrl + +", "Ctrl+plus"),
            ("Ctrl+Plus", "Ctrl+plus"),
            ("+", "plus"),
            ("Super+-", "Super+minus"),
            ("Super+,", "Super+comma"),
            ("Super+/", "Super+slash"),
            ("super+ö", "Super+Ö"),
            ("Super+ß", "Super+ß"),
            ("XF86AudioMute", "XF86AudioMute"),
            ("Ctrl+Ctrl+A", "Ctrl+A"),
        ] {
            assert_eq!(keys(typed), canonical, "{typed}");
            assert_eq!(keys(canonical), canonical, "canonical stays: {canonical}");
        }
    }

    #[test]
    fn every_named_key_has_one_canonical_name() {
        for names in KEYS {
            for name in *names {
                assert_eq!(keys(name), names[0]);
                assert_eq!(
                    keys(&format!("Super+{name}")),
                    format!("Super+{}", names[0])
                );
            }
        }
    }

    #[test]
    fn shortcuts_that_make_no_sense() {
        for (typed, says) in [
            (
                "Super+",
                "\"Super+\" isn't a shortcut. Write it like \"Super+B\".",
            ),
            ("", "\"\" isn't a shortcut. Write it like \"Super+B\"."),
            (
                "Super++B",
                "\"Super++B\" isn't a shortcut. Write it like \"Super+B\".",
            ),
            ("+B", "\"+B\" isn't a shortcut. Write it like \"Super+B\"."),
            (
                "Super",
                "\"Super\" needs another key with it, such as \"Super+B\".",
            ),
            (
                "Ctrl+Alt",
                "\"Ctrl+Alt\" needs another key with it, such as \"Super+B\".",
            ),
            (
                "Super+A+B",
                "\"Super+A+B\" has more than one key besides Ctrl, Alt, Shift and Super. Use one.",
            ),
            (
                "Supr+B",
                "unknown key \"Supr\" in \"Supr+B\". Did you mean \"Super\"?",
            ),
            (
                "Super+Retrun",
                "unknown key \"Retrun\" in \"Super+Retrun\". Did you mean \"Return\"?",
            ),
            (
                "Super+F25",
                "unknown key \"F25\" in \"Super+F25\". Write it like \"Super+B\" or \"Ctrl+Alt+Delete\".",
            ),
        ] {
            let problem = canonical_keys(typed).expect_err(typed);
            assert_eq!(problem.message, says);
            assert_eq!(problem.code, "bad-keys");
        }
        for typed in [
            "Super+F0",
            "Super+F05",
            "Super+XF86",
            "Super+\u{1b}",
            "\u{202e}",
            "Super+B B",
        ] {
            let problem = canonical_keys(typed).expect_err(typed);
            assert!(
                !problem.message.contains(['\u{1b}', '\u{202e}']),
                "{problem}"
            );
        }
    }

    #[test]
    fn keys_that_type_need_a_modifier() {
        for keys in [
            "B",
            "7",
            "Shift+B",
            "Return",
            "space",
            "comma",
            "Shift+minus",
            "Ö",
        ] {
            assert!(takes_a_typing_key(keys), "{keys}");
        }
        for keys in [
            "Super+B",
            "Ctrl+B",
            "Alt+Shift+space",
            "F5",
            "Shift+F5",
            "Print",
            "XF86AudioMute",
        ] {
            assert!(!takes_a_typing_key(keys), "{keys}");
        }
    }

    #[test]
    fn formats() {
        use Format::*;
        let key = format!("cache.example.org-1:{}=", "A".repeat(43));
        let good = [
            (App, "blender"),
            (App, "_1password-gui"),
            (App, "0ad"),
            (App, "python3Packages.numpy"),
            (Build, "1.0"),
            (Build, "1.0.2"),
            (Build, "1.1-rc1"),
            (Build, "https://example.org/someone/doma#warm-tabs"),
            (Build, "ssh://git@example.org/someone/doma"),
            (Clock, "00:00"),
            (Clock, "23:59"),
            (LoginName, "alex"),
            (LoginName, "_x-1"),
            (PersonName, "Zoë O'Neil, Jr."),
            (Locale, "en_US.UTF-8"),
            (Locale, "de_DE@euro"),
            (Locale, "zh_CN.GB18030"),
            (Locale, "sr_RS.UTF-8@latin"),
            (Locale, "eo.UTF-8"),
            (Locale, "C.UTF-8"),
            (Locale, "C"),
            (Keyboard, "us(intl)"),
            (TimeZone, "UTC"),
            (TimeZone, "America/Argentina/Buenos_Aires"),
            (TimeZone, "Etc/GMT+3"),
            (DnsServer, "9.9.9.9"),
            (DnsServer, "2620:fe::fe#dns.quad9.net"),
            (Proxy, "http://user:pass@proxy.example.org:8080"),
            (CacheAddress, "https://cache.example.org"),
            (CacheAddress, "file:///srv/cache"),
            (CacheKey, key.as_str()),
            (GitAddress, "git@example.org:me/doma.git"),
            (GitAddress, "ssh://git@example.org:2222/me/doma.git"),
            (GitAddress, "ssh://git@[2001:db8::1]/me/doma.git"),
            (GitAddress, "https://example.org/me/doma.git"),
            (GitAddress, "/srv/git/doma.git"),
            (Wifi, "Café Central"),
            (Secret, "home-wifi"),
            (Device, "/dev/disk/by-id/nvme-X_1"),
            (Command, "notify-send 'hi'\nsleep 1"),
            (ProfileName, "Zoë's desktop"),
        ];
        for (format, text) in good {
            assert_eq!(format.check(text).as_deref(), Ok(text), "{format:?}");
        }
        let long = "x".repeat(81);
        let bad = [
            (Line, ""),
            (Line, "  "),
            (Line, "two\nlines"),
            (Line, "nul\0"),
            (App, ""),
            (App, "a b"),
            (App, "a..b"),
            (App, "-rf"),
            (App, "../x"),
            (App, "a;b"),
            (Build, "--impure"),
            (Build, "latest"),
            (Build, "1"),
            (Build, "1.0.0.0"),
            (Build, "1..0"),
            (Build, "/home/someone/src/doma"),
            (Build, "https://"),
            (ProfileName, ""),
            (ProfileName, &long),
            (Clock, "24:00"),
            (Clock, "20:60"),
            (Clock, "8:00"),
            (Clock, "+8:00"),
            (Clock, "20:00:00"),
            (LoginName, "root"),
            (LoginName, "Alex"),
            (LoginName, "../alex"),
            (LoginName, "1alex"),
            (LoginName, "a23456789012345678901234567890123"),
            (PersonName, "a:0:0"),
            (Locale, "en US"),
            (Locale, "en-US"),
            (Locale, "klingon"),
            (Locale, "en_us.UTF-8"),
            (Locale, "en_US."),
            (Locale, "en_US.UTF-8@"),
            (Locale, "c"),
            (Keyboard, "us\""),
            (TimeZone, "../../etc/passwd"),
            (TimeZone, "/etc/passwd"),
            (TimeZone, "Europe/"),
            (DnsServer, "example.org"),
            (DnsServer, "9.9.9.9#"),
            (Proxy, "proxy.example.org"),
            (Proxy, "http://a b"),
            (CacheAddress, "https://a https://b"),
            (CacheAddress, "http://"),
            (CacheKey, "cache:short="),
            (CacheKey, "nocolon"),
            (GitAddress, "ext::sh -c touch% /tmp/x"),
            (GitAddress, "--upload-pack=x"),
            (GitAddress, "host:-x"),
            (GitAddress, "doma"),
            (GitAddress, "file:///"),
            (Wifi, "a name that is longer than 32 bytes"),
            (Secret, "../key"),
            (Secret, ".key"),
            (Device, "/dev/../etc/passwd"),
            (Device, "/etc/passwd"),
            (Device, "/dev/"),
            (Module, "a b"),
            (Command, "\u{1b}[2J"),
            (Command, "rm x # \u{202e}olleh"),
        ];
        for (format, text) in bad {
            assert!(format.check(text).is_err(), "{format:?} took {text:?}");
        }
    }

    #[test]
    fn suggestions_are_close_or_absent() {
        let names = ["wallpaper", "apps", "on", "from", "to", "folders"];
        assert_eq!(closest("wallpapper", names), Some("wallpaper"));
        assert_eq!(closest("app", names), Some("apps"));
        assert_eq!(closest("Folder", names), Some("folders"));
        assert_eq!(closest("form", names), Some("from"));
        assert_eq!(closest("xy", names), None);
        assert_eq!(closest("volume", names), None);
        assert_eq!(closest("", names), None);
        // A tie goes to the first one.
        assert_eq!(closest("abd", ["abc", "abe"]), Some("abc"));
        assert_eq!(closest(&"x".repeat(1_000_000), names), None);
    }

    #[test]
    fn time_zones_and_their_typos() {
        for good in [
            "UTC",
            "Europe/Berlin",
            "America/Argentina/Buenos_Aires",
            "Etc/GMT+3",
            "US/Eastern",
            crate::System::default().time_zone.as_str(),
        ] {
            assert_eq!(known_time_zone(good), Ok(()), "{good}");
        }
        for (typed, meant) in [
            ("Europe/Berln", Some("Europe/Berlin")),
            // The system tells them apart.
            ("europe/berlin", Some("Europe/Berlin")),
            ("America/New York", Some("America/New_York")),
            ("Middle-earth/The_Shire", None),
        ] {
            let near = known_time_zone(typed).expect_err(typed);
            assert_eq!(near.as_deref(), meant, "{typed}");
        }
        for (area, cities) in TIME_ZONES {
            for city in cities.split_whitespace() {
                let name = [*area, city].join("/");
                let name = name.trim_start_matches('/');
                assert!(Format::TimeZone.check(name).is_ok(), "{name}");
            }
        }
    }

    #[test]
    fn a_schema_survives_the_trip_through_json() {
        let json = schema_json();
        assert_eq!(json["schema"], SCHEMA);
        assert_eq!(Schema::from_json(&json).as_ref(), Ok(Schema::current()));
    }

    #[test]
    fn a_newer_schema_can_have_things_we_do_not_know() {
        let json = serde_json::json!({
            "schema": 2,
            "motto": "ignored",
            "settings": [{
                "key": "appearance.sparkle",
                "scope": "system",
                "storage": "profile",
                "activation": "live",
                "value": { "is": "gradient", "stops": 3 },
            }, {
                "key": "appearance.mood",
                "scope": "system",
                "storage": "profile",
                "activation": "live",
                "value": { "is": "text", "format": "emotion" },
            }],
            "hardware": [],
        });
        let schema = Schema::from_json(&json).unwrap_or_else(|p| panic!("{p}"));
        assert_eq!(schema.profile[0].value, Kind::Anything);
        assert_eq!(schema.profile[1].value, text(Format::Unknown));
        assert!(Schema::from_json(&serde_json::json!({ "schema": "x" })).is_err());
    }

    /// The table in docs/PROFILES.md, "Three questions about every setting".
    #[test]
    fn settings_answer_the_three_questions() {
        use Activation::*;
        let says = |key: &str| {
            let s = setting_for(key).unwrap_or_else(|| panic!("no setting {key}"));
            (s.scope, s.storage, s.activation)
        };
        for key in [
            "shortcut",
            "night-light.on",
            "night-light.warmth",
            "appearance.wallpaper",
            "software.apps",
        ] {
            assert_eq!(says(key), (Scope::System, Storage::Profile, Live), "{key}");
        }
        for key in ["services.printing", "printing.drivers"] {
            assert_eq!(
                says(key),
                (Scope::System, Storage::Profile, Rebuild),
                "{key}"
            );
        }
        assert_eq!(
            says("system.kernel"),
            (Scope::System, Storage::Profile, Reboot)
        );
        assert_eq!(
            says("keep.folders"),
            (Scope::System, Storage::Profile, Live)
        );
        assert_eq!(says("display"), (Scope::Host, Storage::Host, Live));
        for key in ["storage.versions-days", "storage.cleared-days"] {
            assert_eq!(says(key), (Scope::Private, Storage::Profile, Live), "{key}");
        }
        for key in ["sound.volume", "display.brightness"] {
            assert_eq!(says(key), (Scope::Host, Storage::Local, Immediate), "{key}");
        }
        assert_eq!(
            says("wifi.password"),
            (Scope::Private, Storage::Secret, Rebuild)
        );
        for key in [
            "sessions",
            "bluetooth.devices",
            "account.password",
            "git.key",
        ] {
            assert_eq!(
                says(key),
                (Scope::Private, Storage::Local, Immediate),
                "{key}"
            );
        }
        assert_eq!(says("files"), (Scope::System, Storage::Profile, Live));
        assert_eq!(
            says("files.encrypted"),
            (Scope::Private, Storage::Secret, Live)
        );
        assert_eq!(
            says("account.name"),
            (Scope::Private, Storage::Profile, Rebuild)
        );
    }

    /// docs/SECURITY.md, "Sensitive settings".
    #[test]
    fn a_review_lists_these_first() {
        let first: Vec<&str> = settings()
            .iter()
            .filter(|s| s.sensitive)
            .map(|s| s.key)
            .collect();
        assert_eq!(
            first,
            [
                "build",
                "away.password",
                "away-on-battery.password",
                "power.lid",
                "power-on-battery.lid",
                "packages.minimum-days",
                "software.files",
                "open-with",
                "mail",
                "build-server",
                "build-tools",
                "preferences.software",
                "services.tailscale-incoming",
                "network.open-ports",
                "network.dns",
                "network.proxy",
                "network.certificates",
                "nix.caches",
                "shortcut",
                "startup",
                "account.name",
                "security.nothing-by-itself",
                "security.ask-for-root",
                "security.keys-in-pushes",
                "security.new-projects",
                "security.default-apps",
                "security.doma-keys",
                "keys.close-with-screen",
            ]
        );
    }

    #[test]
    fn items_belong_to_their_setting() {
        let key = |k: &str| setting_for(k).map(|s| s.key);
        assert_eq!(key("software.apps.blender"), Some("software.apps"));
        assert_eq!(key("files.\"~/a.b\""), Some("files"));
        assert_eq!(key("shortcut.Super+B"), Some("shortcut"));
        assert_eq!(key("software.appsx"), None);
        assert_eq!(key("software"), None);
        assert_eq!(key(""), None);
    }

    #[test]
    fn a_file_has_no_setting_inside_of_another() {
        let schema = Schema::current();
        for entries in [&schema.profile, &schema.hardware] {
            for (i, a) in entries.iter().enumerate() {
                for b in &entries[i + 1..] {
                    assert_ne!(a.key, b.key);
                    assert!(!a.key.starts_with(&format!("{}.", b.key)), "{}", a.key);
                    assert!(!b.key.starts_with(&format!("{}.", a.key)), "{}", b.key);
                }
            }
        }
    }

    /// Kept for other builds to read, and to see in a diff when the format of profiles changes. Write it again with
    /// `DOMA_WRITE_SCHEMA=1 cargo test -p doma-profile`.
    #[test]
    fn schema_file_is_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/schema.json");
        let now = serde_json::to_string_pretty(&schema_json()).expect("a schema is JSON") + "\n";
        if std::env::var_os("DOMA_WRITE_SCHEMA").is_some() {
            std::fs::write(path, &now).expect("tests/data can be written");
        }
        let kept = std::fs::read_to_string(path).expect("tests/data/schema.json is there");
        assert!(kept == now, "tests/data/schema.json is out of date");
    }

    #[test]
    fn hostile_text_is_safe_to_print() {
        assert_eq!(shown("a\u{1b}[31mb"), "a\\u{1b}[31mb");
        assert_eq!(shown("\u{202e}x"), "\\u{202e}x");
        assert_eq!(shown(&"x".repeat(500)).chars().count(), 61);
    }
}
