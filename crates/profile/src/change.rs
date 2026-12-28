//! What can be asked of a profile. The GUI, the `doma` command and tests all send these.

use crate::model::{Display, Projection, Shortcut};
use serde::{Deserialize, Serialize};

/// Which computers a change is for.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Computers {
    /// `doma.toml`: what all computers have in common.
    #[default]
    All,
    /// Only these. Written to `hosts/<name>/doma.toml`, or to `doma.toml` if they are all there are.
    Only(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "do",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum Change {
    /// Any single value by its dotted key, such as `appearance.wallpaper` or `services.printing`.
    Set {
        key: String,
        value: serde_json::Value,
        #[serde(default)]
        computers: Computers,
    },
    /// Back to what the other computers have, or to the default.
    Unset {
        key: String,
        #[serde(default)]
        computers: Computers,
    },
    AddApp {
        app: String,
        #[serde(default)]
        computers: Computers,
    },
    RemoveApp {
        app: String,
        #[serde(default)]
        computers: Computers,
    },
    /// Adds the shortcut or replaces the one on the same keys.
    SetShortcut {
        shortcut: Shortcut,
        #[serde(default)]
        computers: Computers,
    },
    RemoveShortcut {
        keys: String,
        #[serde(default)]
        computers: Computers,
    },
    Keep {
        folder: String,
        #[serde(default)]
        computers: Computers,
    },
    /// A regular file brought over by name at boot. Its contents stay out of the repository.
    KeepFile {
        path: String,
        keep: bool,
        #[serde(default)]
        computers: Computers,
    },
    StopKeeping {
        folder: String,
        #[serde(default)]
        computers: Computers,
    },
    /// The file or folder may go at a restart, and nobody asks before that.
    LetGo {
        path: String,
        #[serde(default)]
        computers: Computers,
    },
    /// The opposite: Doma asks about it again.
    AskAgain {
        path: String,
        #[serde(default)]
        computers: Computers,
    },
    /// `None` for both switches removes the entry.
    SetFile {
        path: String,
        include: Option<bool>,
        encrypted: Option<bool>,
        #[serde(default)]
        computers: Computers,
    },
    /// Explorer was asked to rename or move something: entries and kept folders follow.
    Moved {
        from: String,
        to: String,
    },
    /// Writes `hosts/<computer>/hardware.toml`.
    SetDisplays {
        computer: String,
        displays: Vec<Display>,
    },
    /// The same file: what shows from now on whenever exactly these displays are plugged in.
    SetProjection {
        computer: String,
        displays: Vec<String>,
        show: Projection,
    },
    RenameComputer {
        from: String,
        to: String,
    },
    RemoveComputer {
        computer: String,
    },
}

/// When a change takes effect. Ordered from the cheapest to the most expensive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Activation {
    Immediate,
    Live,
    Rebuild,
    Reboot,
}

/// Who may receive a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
    System,
    Private,
    Host,
}

/// Where a setting is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Storage {
    Profile,
    Host,
    Secret,
    Local,
}

/// One difference between two setups, in plain words: "Blender installed", "Super + B opens Blender".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Difference {
    /// The dotted key, with the list item where there is one: `software.apps.blender`.
    pub key: String,
    pub text: String,
    pub activation: Activation,
    /// A setting that a review lists first (docs/SECURITY.md, "Sensitive settings").
    pub sensitive: bool,
    /// The computers it is for. Empty means all.
    #[serde(default)]
    pub computers: Vec<String>,
}
