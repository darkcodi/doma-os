//! What travels between a room, the service and the window with the question.

use crate::types::{App, From, Kind, Level, May, Source};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Something that an app wants to do right now.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "wants")]
pub enum Request {
    /// It opens a file or folder of the owner by itself.
    File {
        /// As in [`crate::FileRule::path`].
        path: String,
        is_folder: bool,
        /// It wants to write, delete, rename or make something, and not only read.
        change: bool,
    },
    Internet {
        /// The name that the app has looked up. `None`: it uses the number.
        name: Option<String>,
        /// The number, if it is known already. While a name is looked up, it isn't.
        ip: Option<std::net::IpAddr>,
        port: Option<u16>,
    },
    /// A device at home.
    Home {
        name: Option<String>,
        ip: Option<std::net::IpAddr>,
        port: Option<u16>,
    },
    /// It starts a program.
    Program {
        program: String,
        from: From,
        /// The whole command, for people to read.
        command: String,
    },
    /// It opens a link or a file in another app.
    Open {
        /// The ID of the other app, and what people call it.
        with: String,
        name: String,
        /// The address or the path.
        target: String,
    },
    Screen,
    Camera,
    Microphone,
    Clipboard,
}

impl Request {
    pub fn kind(&self) -> Kind {
        match self {
            Request::File { .. } => Kind::Folders,
            Request::Internet { .. } => Kind::Internet,
            Request::Home { .. } => Kind::Home,
            Request::Program { .. } | Request::Open { .. } => Kind::Programs,
            Request::Screen => Kind::Screen,
            Request::Camera => Kind::Camera,
            Request::Microphone => Kind::Microphone,
            Request::Clipboard => Kind::Clipboard,
        }
    }
}

/// What comes of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    No,
    /// Nobody has decided. Only [`crate::Gate::look`] says this.
    Ask,
    Yes,
    /// For a folder: an empty one of the app's own.
    EmptyFolder,
}

/// A question for `doma-ask`, from the service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Question {
    pub app: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    pub request: Request,
}

/// What the owner has clicked.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Answer {
    pub allow: bool,
    /// Counts for more than what was asked: the folder around a file, `*.blender.org` instead of `download.blender.org`, all of the
    /// internet. It is in the form of that kind's rule: `~/Pictures`, `*.blender.org`, or `*` for everything of the kind.
    pub wider: Option<String>,
    /// **It may also change it**
    pub change: bool,
    /// **Only until GIMP is closed**
    pub until_closed: bool,
    /// Counts for this one time. The next one is a question again: closing the window, and links without **Don't ask again**.
    pub once: bool,
}

/// What a room says when an app is about to start.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Start {
    pub app: String,
    pub name: String,
    pub icon: String,
    pub source: Source,
    /// What to show in the window of the first start in place of [`Kind::at_first`], for example from Flathub's list.
    pub at_first: BTreeMap<Kind, Level>,
    /// Files that the owner opens with it. That is a yes for them.
    pub files: Vec<String>,
}

/// What the service says to that.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Started {
    /// `false`: the owner has clicked **Cancel**.
    pub start: bool,
    /// This run of the app, for [`Request`]s. It ends when the room's connection to the bus does.
    pub run: String,
    pub app: App,
    pub everywhere: crate::Everywhere,
}

/// The window of the first start, from the service to `doma-ask`. The same comes back with what the owner has chosen.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct FirstStart {
    pub app: String,
    pub name: String,
    pub icon: String,
    pub source: Source,
    pub levels: BTreeMap<Kind, Level>,
    /// In the answer: **Start** and not **Cancel**.
    pub start: bool,
}

impl Answer {
    /// What a yes about a file allows.
    pub fn may(&self) -> May {
        match (self.allow, self.change) {
            (false, _) => May::No,
            (true, false) => May::Read,
            (true, true) => May::ReadAndChange,
        }
    }
}
