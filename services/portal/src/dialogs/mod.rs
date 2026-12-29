//! The windows behind xdg-desktop-portal: choosing files, allowing something, and sharing a screen.
//!
//! Every third-party app uses these. A [`Request`] says what an app wants, an [`Answer`] what the owner decided. [`ask`]
//! puts one window between the two, in a process of its own: a window that hangs or crashes ends one question and nothing
//! else, and closing the app's request ends the process.
//!
//! | Part | What it does |
//! | --- | --- |
//! | [`chooser`] | Opening and saving, with folders as Explorer shows them |
//! | [`access`] | A question with two answers |
//! | [`share`] | Which screen or window an app may see |
//! | [`folder`] | Reads folders and the profile's rules, beside the window |
//!
//! **Nothing in a request is trusted.** The titles, labels and names come from the app that asks. [`text`] takes out what
//! could break a line, turn text around or fill the window, and every window says which app is asking.

pub mod access;
mod ask;
pub mod chooser;
pub mod filter;
pub mod folder;
pub mod ids;
pub mod memory;
pub mod share;
pub mod text;
pub mod uri;
pub mod view;

pub use ask::{DIALOG, ask, read_request, write_answer};
pub use filter::{Filter, Pattern};

use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::PathBuf;

/// What an app asks the owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "dialog", rename_all = "kebab-case")]
pub enum Request {
    Files(FilesRequest),
    Access(AccessRequest),
    Share(ShareRequest),
}

impl Request {
    pub fn asking(&self) -> &Asking {
        match self {
            Request::Files(request) => &request.asking,
            Request::Access(request) => &request.asking,
            Request::Share(request) => &request.asking,
        }
    }
}

/// Who asks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Asking {
    /// The app's ID, such as `org.mozilla.firefox`. Empty if nobody knows.
    pub id: String,
    /// What people call it, from its desktop entry. Never what the app says about itself in the request.
    pub name: String,
    /// The window it asks from, as xdg-desktop-portal names it.
    pub window: String,
}

impl Asking {
    /// For a sentence: `Firefox`, or `An app`. A download calls itself whatever its maker likes, so it says that it is one, as in the
    /// questions of `doma-ask`.
    pub fn called(&self) -> String {
        let name = text::line(
            if self.name.trim().is_empty() {
                &self.id
            } else {
                &self.name
            },
            40,
        );
        if name.is_empty() {
            "An app".into()
        } else if self.id.starts_with("download.") {
            format!("{name} (downloaded)")
        } else {
            name
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct FilesRequest {
    #[serde(default)]
    pub asking: Asking,
    #[serde(default)]
    pub title: String,
    /// The label of the button that ends it.
    #[serde(default)]
    pub accept: Option<String>,
    pub purpose: Purpose,
    /// Where to begin.
    #[serde(default, with = "uri::maybe_path")]
    pub folder: Option<PathBuf>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    /// Which of the filters is on at first.
    #[serde(default)]
    pub filter: Option<usize>,
    /// Questions that the app adds, such as the encoding of a text.
    #[serde(default)]
    pub choices: Vec<Choice>,
    /// The app is in a room, so what the owner picks here is a right that it doesn't have yet. It could hope that somebody types or clicks
    /// on when the window comes up, or call the button **Cancel**.
    #[serde(default)]
    pub room: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    Open {
        /// Several at once.
        #[serde(default)]
        multiple: bool,
        /// Folders instead of files.
        #[serde(default)]
        folders: bool,
    },
    Save {
        /// The suggested name.
        #[serde(default)]
        name: String,
    },
    /// Several files with names of their own go into one folder.
    SaveAll {
        #[serde(with = "uri::names")]
        names: Vec<OsString>,
    },
}

impl Purpose {
    /// Whether a whole folder is chosen, and no single file.
    pub fn is_about_folders(&self) -> bool {
        matches!(
            self,
            Purpose::Open { folders: true, .. } | Purpose::SaveAll { .. }
        )
    }
}

/// A question that an app adds to a dialog. Without options it is a tick box, and its value is `true` or `false`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// ID and label.
    #[serde(default)]
    pub options: Vec<(String, String)>,
    #[serde(default)]
    pub value: String,
}

/// The app's own questions, with the owner's answers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choices(Vec<Choice>);

impl Choices {
    /// Puts sensible values in place of ones that don't exist.
    pub fn new(mut choices: Vec<Choice>) -> Choices {
        // More would fill the window, and no known app has that many.
        choices.truncate(6);
        for choice in &mut choices {
            choice.label = text::label(&choice.label, 60);
            if choice.options.is_empty() {
                choice.value = (choice.value == "true").to_string();
            } else {
                for (_, label) in &mut choice.options {
                    *label = text::label(label, 60);
                }
                if !choice.options.iter().any(|(id, _)| *id == choice.value) {
                    choice.value = choice.options[0].0.clone();
                }
            }
        }
        Choices(choices)
    }
    pub fn all(&self) -> &[Choice] {
        &self.0
    }
    /// `value` is `true` or `false` for a tick box, else the ID of an option.
    pub fn set(&mut self, id: &str, value: &str) {
        if let Some(choice) = self.0.iter_mut().find(|choice| choice.id == id)
            && match choice.options.as_slice() {
                [] => matches!(value, "true" | "false"),
                options => options.iter().any(|(id, _)| id == value),
            }
        {
            choice.value = value.into();
        }
    }
    pub fn answers(&self) -> Vec<(String, String)> {
        self.0
            .iter()
            .map(|choice| (choice.id.clone(), choice.value.clone()))
            .collect()
    }
}

/// A question with two answers, such as whether an app may use the camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct AccessRequest {
    #[serde(default)]
    pub asking: Asking,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub allow: Option<String>,
    #[serde(default)]
    pub deny: Option<String>,
    /// An icon name from the app, such as `camera-web-symbolic`.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ShareRequest {
    /// A single interactive screenshot, never a continuing stream.
    #[serde(default)]
    pub picture: bool,
    #[serde(default)]
    pub asking: Asking,
    #[serde(default)]
    pub screens: bool,
    #[serde(default)]
    pub windows: bool,
    #[serde(default)]
    pub multiple: bool,
    /// The app would like to share the same again later without asking.
    #[serde(default)]
    pub remember: bool,
    /// The app is in a room, and the owner can allow it to record the screen for good.
    #[serde(default)]
    pub always: bool,
}

/// What the owner decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "kebab-case")]
pub enum Answer {
    Files {
        #[serde(with = "uri::paths")]
        files: Vec<PathBuf>,
        filter: Option<usize>,
        choices: Vec<(String, String)>,
    },
    Allowed {
        choices: Vec<(String, String)>,
    },
    Shared {
        /// IDs of [`share::Source`]s.
        sources: Vec<String>,
        remember: bool,
    },
    /// Cancelled, denied or closed.
    No,
}
