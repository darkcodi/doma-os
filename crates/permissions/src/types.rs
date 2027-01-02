//! The answers, as they are kept and shown.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a right is about. These are the lines on the left of **App Permissions**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// The addresses of the internet.
    Internet,
    /// **Devices at home**: router, printer, TV and other computers at home.
    Home,
    /// The owner's files and folders.
    Folders,
    /// Programs that didn't come with the app, and other apps that it opens something in.
    Programs,
    /// Screenshots and recording.
    Screen,
    Camera,
    Microphone,
    /// Reading what another app has copied, without a key for pasting.
    Clipboard,
}

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::Internet,
        Kind::Home,
        Kind::Folders,
        Kind::Programs,
        Kind::Screen,
        Kind::Camera,
        Kind::Microphone,
        Kind::Clipboard,
    ];

    /// What a new app gets if the owner only clicks **Start**.
    pub fn at_first(self) -> Level {
        match self {
            Kind::Home | Kind::Camera | Kind::Microphone => Level::No,
            _ => Level::Ask,
        }
    }
}

/// The answer for everything of a kind that has no line of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Level {
    No,
    /// A question for each one.
    Ask,
    Yes,
}

/// Where an app is from. It is a part of its ID, so that a download can't take over the answers of another app with its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// The ID is that of the desktop file: `firefox`, `org.gimp.GIMP`.
    #[default]
    Nixpkgs,
    /// `flathub.org.gimp.GIMP`
    Flathub,
    /// An AppImage, a `.deb` or a `.rpm`: `download.<name>.<first 32 digits of its SHA-256>`
    Download,
}

impl Source {
    pub fn of(app: &str) -> Source {
        match app.split('.').next() {
            Some("flathub") => Source::Flathub,
            Some("download") => Source::Download,
            _ => Source::Nixpkgs,
        }
    }
}

/// One internet address or device at home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Address {
    /// `download.blender.org`, `*.blender.org` for any front part, `203.0.113.7` or `[2001:db8::1]`. In lower case.
    pub address: String,
    pub allow: bool,
    /// Seconds since 1970.
    #[serde(default)]
    pub last_used: Option<i64>,
    /// Ends with the app.
    #[serde(default)]
    pub until_closed: bool,
}

/// What an app may do with a file or folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum May {
    No,
    /// Sees an empty folder of its own in place of the owner's.
    EmptyFolder,
    Read,
    ReadAndChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct FileRule {
    /// `~/Pictures/sea.png`, or absolute outside of Home. Counts for everything below it. The longest one that fits counts.
    pub path: String,
    pub may: May,
    #[serde(default)]
    pub is_folder: bool,
    #[serde(default)]
    pub last_used: Option<i64>,
    #[serde(default)]
    pub until_closed: bool,
}

/// Where a program is from, as the tab **Programs** says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum From {
    /// It came with the app.
    #[default]
    App,
    /// **Your apps**: from outside of the room.
    YourApps,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Program {
    /// The name people know, `ffmpeg`. For another app that opens a link or file, its ID: `firefox`.
    pub program: String,
    pub from: From,
    /// `None`: it was started, and nobody has decided anything about it. What counts for its kind counts for it.
    #[serde(default)]
    pub answer: Option<Level>,
    #[serde(default)]
    pub last_started: Option<i64>,
    #[serde(default)]
    pub until_closed: bool,
}

/// Every answer about one app.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct App {
    /// See [`Source`].
    pub app: String,
    /// What people call it.
    pub name: String,
    /// The name of its icon in the icon theme, or a path.
    pub icon: String,
    pub source: Source,
    /// The owner has answered the window of the first start.
    pub decided: bool,
    /// An older Doma started this app with the owner's home. Only a local record can say so.
    /// Keep it separate from the answers until that data can move safely.
    pub everything: bool,
    /// What isn't in here is [`Kind::at_first`].
    pub levels: BTreeMap<Kind, Level>,
    /// **What came with it**, on the tab **Programs**. `None` is **Allow**.
    pub own_programs: Option<Level>,
    pub addresses: Vec<Address>,
    /// Devices at home, in the same form.
    pub at_home: Vec<Address>,
    pub files: Vec<FileRule>,
    pub programs: Vec<Program>,
    /// Opening a link or file in another app never authorizes starting a command with that name.
    /// Separate from `programs` so older readers ignore these grants.
    pub open_with: Vec<Program>,
    /// Answers for a whole kind that end with the app. They go before `levels`, which the windows show.
    pub for_now: BTreeMap<Kind, Level>,
    /// What the app may read, and the owner has said no to changing it. Nobody is asked about that again.
    pub only_read: Vec<FileRule>,
    /// What the owner has said no to, by what it is a part of: a folder, a site, a program. A second no there counts for all of it.
    pub noes: BTreeMap<String, String>,
    /// When the owner said each no, in seconds since 1970. See [`App::date_noes`].
    pub said_no: BTreeMap<String, i64>,
    /// When it was opened last. Seconds since 1970.
    pub last_opened: Option<i64>,
    /// It may do everything because it was there before there was isolation. Nobody has answered that. `None`: nobody knows.
    pub from_before: Option<bool>,
    /// Files in `files` that were chosen in a dialog, by path, with what the owner had answered about them before. Choosing a file is
    /// using the app, so the profile doesn't hear about it. A list from before this field has them as answers.
    pub from_dialogs: BTreeMap<String, Option<May>>,
}

impl App {
    pub fn level(&self, kind: Kind) -> Level {
        if self.everything {
            return Level::Yes;
        }
        let known = self.for_now.get(&kind).or(self.levels.get(&kind));
        known.copied().unwrap_or(kind.at_first())
    }

    pub fn own_programs(&self) -> Level {
        self.own_programs.unwrap_or(Level::Yes)
    }
}

/// What counts for all apps, whatever they are allowed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Everywhere {
    /// **No app may ask for this folder**: paths as in [`FileRule`]. An isolated app doesn't see them at all.
    pub closed_folders: Vec<String>,
    /// **No app may use the camera.** Apps get no picture.
    pub camera_off: bool,
    /// **No app may use the microphone.** Apps get silence.
    pub microphone_off: bool,
}

/// One change in a window with answers. The service applies a list of them together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "change")]
pub enum Change {
    Level {
        kind: Kind,
        level: Level,
    },
    OwnPrograms {
        level: Level,
    },
    /// Adds one, or replaces the one with the same address.
    Address {
        address: Address,
    },
    RemoveAddress {
        address: String,
    },
    DeviceAtHome {
        address: Address,
    },
    RemoveDeviceAtHome {
        address: String,
    },
    File {
        file: FileRule,
    },
    RemoveFile {
        path: String,
    },
    Program {
        program: Program,
    },
    RemoveProgram {
        program: String,
        from: From,
    },
    /// Opening a link or file in this app. None removes the exception.
    OpenWith {
        with: String,
        level: Option<Level>,
    },
    /// **Allow everything** in Properties. A separate message so an older service can't mistake it for leaving the room.
    AllowListed,
    /// Older windows send `on: true` for **Allow everything**. False ends the old use of the owner's home.
    Everything {
        on: bool,
    },
    /// **Forget all answers**: the next start asks as the first one did.
    Forget,
}
