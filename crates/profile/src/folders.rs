//! Which folders survive a restart (docs/PROFILES.md, "Folders to keep").
//!
//! Everything here works on names alone. Whether a folder exists, or is reached through a symbolic link, only the disk
//! knows. The folder helper checks that when it opens the path, because the answer can change between a check and its use.

use crate::Problem;
use crate::words::plain;
use serde::{Deserialize, Serialize};

/// The longest name a file system takes, and the longest path the kernel does, in bytes.
const LONGEST_NAME: usize = 255;
const LONGEST_PATH: usize = 4096;

/// The profile repository, and what Doma remembers about this computer. They survive every restart, whatever the rules say.
pub(crate) const PROFILE: &str = "~/.config/doma";
const STATE: &str = "~/.local/state/doma";
pub(crate) const ALWAYS: [&str; 2] = [PROFILE, STATE];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum FolderState {
    Temporary,
    Persistent,
    /// Kept because of the rule on this folder above it, such as `~/Sample`.
    Inherited {
        from: String,
    },
}

impl FolderState {
    /// The value that tests check for: `temporary`, `persistent` or `inherited`.
    pub fn value(&self) -> &'static str {
        match self {
            FolderState::Temporary => "temporary",
            FolderState::Persistent => "persistent",
            FolderState::Inherited { .. } => "inherited",
        }
    }
}

/// The state of `folder` (such as `~/Sample/Projects`) under these rules. Whole names match, never prefixes.
///
/// With several rules above a folder, the closest one counts. A rule that [`check_folder`] refuses keeps nothing.
/// `~/.config/doma` holds the profile itself, and `~/.local/state/doma` the key that opens its passwords. They and what is
/// in them are always `persistent`, also without a rule.
pub fn folder_state(rules: &[String], folder: &str) -> FolderState {
    let Some(folder) = names(folder) else {
        return FolderState::Temporary;
    };
    if ALWAYS.iter().any(|own| is_in(&folder, own)) {
        return FolderState::Persistent;
    }
    let closest = rules
        .iter()
        .filter_map(|rule| parts(rule).ok())
        .filter(|rule| folder.starts_with(rule))
        .max_by_key(Vec::len);
    match closest {
        None => FolderState::Temporary,
        Some(rule) if rule.len() == folder.len() => FolderState::Persistent,
        Some(rule) => FolderState::Inherited { from: join(&rule) },
    }
}

/// Checks a path in the home folder and returns its canonical form: it starts with `~/`, and has no `..`, no `.`, no
/// empty name and no slash at the end. One slash at the end is accepted, because terminals add it.
///
/// `~/` alone is the whole home folder. Entries of `[files]` follow the same rules.
pub fn check_folder(folder: &str) -> Result<String, Problem> {
    parts(folder).map(|parts| join(&parts)).map_err(|why| {
        let message = format!("\"{}\" {}", shorten(folder), why.in_words(folder));
        Problem {
            code: "bad-folder".into(),
            file: None,
            line: None,
            message,
        }
    })
}

/// What a new profile keeps, so that nobody loses work to a clean start.
pub fn default_folders() -> Vec<String> {
    [
        "~/Desktop",
        "~/Documents",
        "~/Downloads",
        "~/Music",
        "~/Pictures",
        "~/Projects",
        "~/Videos",
        "~/.config",
        "~/.local/share",
        "~/.local/state",
        "~/.ssh",
        "~/.gnupg",
    ]
    .map(String::from)
    .to_vec()
}

/// What is wrong with a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BadPath {
    OutsideHome,
    DotDot,
    Dot,
    EmptyName,
    ControlCharacter,
    TooLong,
}

impl BadPath {
    /// Follows the path in quotes.
    fn in_words(self, path: &str) -> String {
        match self {
            BadPath::OutsideHome => {
                let start = "has to start with \"~/\"";
                match in_home(path) {
                    Some(meant) => format!("{start}. Did you mean \"{}\"?", shorten(&meant)),
                    None => format!("{start}, because it has to be in your home folder"),
                }
            }
            BadPath::DotDot => "can't contain \"..\". Write the path without it".into(),
            BadPath::Dot => "can't contain a \".\" between slashes. Leave it out".into(),
            BadPath::EmptyName => {
                "has an empty name in it. Write a single \"/\" between two names".into()
            }
            BadPath::ControlCharacter => {
                "contains a line break or another invisible character. Rename the folder first"
                    .into()
            }
            BadPath::TooLong => "is longer than any path on a disk can be".into(),
        }
    }
}

/// What somebody most likely meant by a path that doesn't start with `~/`.
fn in_home(path: &str) -> Option<String> {
    let rest = match path.strip_prefix("/home/") {
        Some(rest) => rest.split_once('/').map_or("", |(_, rest)| rest),
        None if path == "~" => "",
        None if path.is_empty() || path.starts_with(['/', '~', '$', '.']) => return None,
        None => path,
    };
    check_folder(&format!("~/{}", rest.trim())).ok()
}

/// The names in the path of a rule, which starts with `~/`. An empty list is the home folder itself.
pub(crate) fn parts(path: &str) -> Result<Vec<&str>, BadPath> {
    let rest = path.strip_prefix("~/").ok_or(BadPath::OutsideHome)?;
    if path.len() > LONGEST_PATH {
        return Err(BadPath::TooLong);
    }
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    rest.split('/')
        .map(|part| match part {
            "" => Err(BadPath::EmptyName),
            "." => Err(BadPath::Dot),
            ".." => Err(BadPath::DotDot),
            _ if part.len() > LONGEST_NAME => Err(BadPath::TooLong),
            _ if part.contains(char::is_control) => Err(BadPath::ControlCharacter),
            _ => Ok(part),
        })
        .collect()
}

/// The names in the path of something that is on the disk. Unlike a rule, it can have any name: a file with a line break
/// in its name is kept and included with its folder like any other. `None` if the path could leave the home folder.
pub(crate) fn names(path: &str) -> Option<Vec<&str>> {
    let names = path.strip_prefix("~/")?.split('/');
    let names = names.filter(|name| !matches!(*name, "" | "."));
    names.map(|name| (name != "..").then_some(name)).collect()
}

/// Whether a path is this folder or in it.
pub(crate) fn is_in(path: &[&str], folder: &str) -> bool {
    parts(folder).is_ok_and(|folder| path.starts_with(&folder))
}

fn join(parts: &[&str]) -> String {
    format!("~/{}", parts.join("/"))
}

/// An error has to stay readable, however long the name was.
fn shorten(name: &str) -> String {
    const LONGEST: usize = 60;
    let name = plain(name);
    match name.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name,
    }
}
