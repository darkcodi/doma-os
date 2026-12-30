//! Takes the keys out of a file, for each kind of file in its own way. Nothing here touches the disk: from the bytes of a file comes
//! what goes into Doma Keys, and what stays.

mod files;
mod lines;
mod servers;
mod tables;

pub(crate) use files::is_google_service;
pub(crate) use lines::aws_settings;
pub(crate) use servers::{docker_answer, git_settings};

use crate::outside::Entry;
use crate::{Secret, Way, words};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The file that somebody wants to take the keys out of.
#[derive(Debug, Clone, Copy)]
pub struct At<'a> {
    pub home: &'a Path,
    /// As seen from the home folder.
    pub path: &'a str,
    /// The kind of key, as in the list.
    pub what: &'a str,
}

impl At<'_> {
    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }

    fn whole(&self) -> PathBuf {
        self.home.join(self.path)
    }

    /// The name of the folder around it. For a `.env`, that is the project.
    fn folder(&self) -> &str {
        self.path.rsplit('/').nth(1).unwrap_or("Home")
    }

    /// For the entry, so that everybody knows later where it came from.
    fn note(&self) -> String {
        format!(
            "Was in {} until {}.",
            words::place(self.path),
            words::today()
        )
    }
}

/// Why nothing can be taken out of this file. The words are for a window.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Odd(pub String);

fn odd<T>(why: &str) -> Result<T, Odd> {
    Err(Odd(why.into()))
}

/// The key is gone already, or the file is another one now.
const NOTHING: &str = "There is no key in the file any more.";
const UNREADABLE: &str = "The file isn't written as its program writes it.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    pub entries: Vec<Entry>,
    pub left: Left,
    pub needs: Needs,
}

/// What becomes of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    /// Other text in its place.
    Text(String),
    /// The same, for a text that isn't plain everywhere, such as the history of a shell.
    Bytes(Vec<u8>),
    /// The same, with references to the values of the one entry. What a reference looks like is up to Doma Keys.
    References(String, Vec<Cut>),
    /// It goes away. The public half of an SSH key has to be there first.
    Gone(Beside),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Beside {
    Nothing,
    /// `id_ed25519.pub`, or SSH wouldn't find the key any more. Doma Keys may know the text better.
    Public(PathBuf),
    /// A short text for people.
    Note(PathBuf, String),
}

/// A place in a text for the value of this name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    pub range: Range<usize>,
    pub name: String,
}

/// What has to be in the settings of a program before its key goes away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    /// Doma Keys does it.
    Vault(Way),
    /// These profiles in `~/.aws/config`.
    Aws(Vec<String>),
    /// These servers in Git's settings, such as `https://github.com`.
    Git(Vec<String>),
}

/// The keys in a file of a known shape, or nothing where the finder has to look.
pub(crate) fn values(way: Way, bytes: &[u8]) -> Option<Vec<Secret>> {
    let at = At {
        home: Path::new("/"),
        path: "",
        what: "",
    };
    let is_known = matches!(
        way,
        Way::Cargo
            | Way::Aws
            | Way::Docker
            | Way::Git
            | Way::GitHub
            | Way::Npm
            | Way::PyPi
            | Way::Hetzner
    );
    // One that is written in another way is still looked at by the finder.
    let entries = is_known.then(|| read(way, &at, bytes).ok())??.entries;
    let is_name = |name: &str| name.ends_with("_USERNAME");
    Some(
        entries
            .into_iter()
            .flat_map(|entry| entry.values)
            .filter(|(name, _)| !is_name(name))
            .map(|(_, value)| value)
            .collect(),
    )
}

/// Takes the keys out of the bytes of a file.
pub fn take(way: Way, at: &At, bytes: &[u8]) -> Result<Taken, Odd> {
    let taken = read(way, at, bytes)?;
    match taken.entries.is_empty() {
        true => odd(NOTHING),
        false => Ok(taken),
    }
}

/// The same, also if there is no key in it.
fn read(way: Way, at: &At, bytes: &[u8]) -> Result<Taken, Odd> {
    if matches!(way, Way::History | Way::Note) {
        return files::notes(way, at, bytes);
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return odd("There is more than text in the file.");
    };
    match way {
        Way::Cargo => tables::cargo(at, text),
        Way::Hetzner => tables::hetzner(at, text),
        Way::Aws => lines::aws(at, text),
        Way::Npm => lines::npm(at, text),
        Way::PyPi => lines::pypi(at, text),
        Way::GitHub => lines::github(at, text),
        Way::Docker => servers::docker(at, text),
        Way::Git => servers::git(at, text),
        Way::GitAddress => servers::git_address(at, text),
        Way::Ssh => files::ssh(at, text),
        Way::Whole => files::whole(at, text),
        Way::Env => files::env(at, text),
        Way::History | Way::Note | Way::Stays(_) => odd("This key can't move."),
    }
}

/// The line that stays in the place of a key.
fn went(sign: &str, what: &str) -> String {
    format!(
        "{sign} {what} has been in Doma Keys since {}.",
        words::today()
    )
}
