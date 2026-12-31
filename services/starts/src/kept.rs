//! What this computer remembers: what may start, and what was put away. It belongs to root, so no program of the owner can add itself.
//!
//! `/persistent/doma/starts/state.json` has the list, and `texts/` beside it the last allowed version of each small file, by its
//! checksum. Without the list, nothing has been decided, and everything that is there counts as allowed, once
//! ([`crate::keeper`]).

use crate::look::{Below, Form, KEPT, Thing, print};
use crate::places::What;
use crate::settings::Name;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const LIST: &str = "state.json";
/// More than that is an attack or a mistake. The files stay, and only the oldest entries go.
const MOST_AWAY: usize = 500;
/// So many versions of one file stay allowed. Whoever goes back to an earlier one isn't asked again.
const VERSIONS: usize = 8;

/// Who said that something may start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum By {
    /// It was there before Doma looked for the first time.
    Before,
    /// The owner, with **Allow**.
    Owner,
    /// A window of Doma has written it for the owner.
    Doma,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Allowed {
    pub path: Below,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting: Option<Name>,
    pub what: What,
    /// The newest one is the last.
    pub prints: Vec<String>,
    /// The newest text, if it is in `texts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub mode: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// It only starts because this one names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<Below>,
    pub since: Timestamp,
    pub by: By,
    /// Which file it was then, see [`crate::look::stamp`]. The same text can have been another one in between.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stamp: String,
}

/// Something that the owner has changed, and says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Vouched {
    pub path: Below,
    /// The checksum of what they were asked about. What has come since isn't meant.
    pub print: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Away {
    pub id: String,
    pub path: Below,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting: Option<Name>,
    pub what: What,
    pub form: Form,
    pub print: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub mode: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// It only starts because this one names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<Below>,
    /// Where the file is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Below>,
    /// The text of the earlier version that took its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older: Option<String>,
    /// Whether there was an earlier version, so that this is a change and nothing new.
    #[serde(default)]
    pub changed: bool,
    pub when: Timestamp,
    /// Whether the owner has seen a balloon about it.
    #[serde(default)]
    pub told: bool,
    /// It is still in its place, and this is why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct State {
    pub allowed: Vec<Allowed>,
    pub away: Vec<Away>,
    /// Why nobody could look at this start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
}

impl State {
    pub fn allowed(&self, path: &Below, setting: Option<&Name>) -> Option<&Allowed> {
        let mut all = self.allowed.iter();
        all.find(|one| one.path == *path && one.setting.as_ref() == setting)
    }

    pub fn allows(&self, thing: &Thing) -> bool {
        self.allowed(&thing.path, thing.setting.as_ref())
            .is_some_and(|one| one.prints.contains(&thing.print))
    }

    pub fn allow(&mut self, thing: &Thing, by: By) {
        let at = self
            .allowed
            .iter()
            .position(|one| one.path == thing.path && one.setting == thing.setting);
        let at = at.unwrap_or_else(|| {
            self.allowed.push(Allowed {
                path: thing.path.clone(),
                setting: thing.setting.clone(),
                what: thing.what,
                prints: Vec::new(),
                text: None,
                mode: 0,
                value: None,
                because: None,
                since: Timestamp::now(),
                by,
                stamp: String::new(),
            });
            self.allowed.len() - 1
        });
        let one = &mut self.allowed[at];
        if one.prints.last() != Some(&thing.print) {
            one.prints.retain(|print| *print != thing.print);
            one.prints.push(thing.print.clone());
            let surplus = one.prints.len().saturating_sub(VERSIONS);
            one.prints.drain(..surplus);
        }
        one.text = thing.text.clone();
        one.mode = thing.mode;
        one.value = thing.value.clone();
        one.because = thing.because.clone();
        one.stamp = thing.stamp.clone();
    }

    pub fn put_away(&mut self, away: Away) {
        self.away.retain(|one| one.id != away.id);
        self.away.push(away);
        let surplus = self.away.len().saturating_sub(MOST_AWAY);
        self.away.drain(..surplus);
    }

    /// All texts that this list needs.
    pub fn texts(&self) -> BTreeSet<String> {
        self.allowed
            .iter()
            .filter_map(|one| one.text.clone())
            .collect()
    }
}

/// The folder with all of it.
#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: PathBuf) -> Store {
        Store { folder }
    }

    fn texts(&self) -> PathBuf {
        self.folder.join("texts")
    }

    /// `None` if nothing has been decided on this computer. A list that can't be read is put aside, and then that is so again: nobody
    /// loses a file because of a mistake in here.
    pub fn read(&self) -> io::Result<Option<State>> {
        let path = self.folder.join(LIST);
        let text = match fs::read(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        match serde_json::from_slice(&text) {
            Ok(state) => Ok(Some(state)),
            Err(error) => {
                tracing::error!("The list of what may start is broken, and begins anew: {error}");
                fs::rename(&path, self.folder.join("state.broken.json"))?;
                Ok(None)
            }
        }
    }

    /// Changes whenever the list does. Empty if there is none.
    pub fn stamp(&self) -> String {
        let stamp = crate::look::stamp(&self.folder.join(LIST));
        stamp.map(|(stamp, _)| stamp).unwrap_or_default()
    }

    /// The list for somebody who only reads it. None if there is none, or a broken one.
    pub fn peek(&self) -> Option<State> {
        serde_json::from_slice(&fs::read(self.folder.join(LIST)).ok()?).ok()
    }

    pub fn write(&self, state: &State) -> io::Result<()> {
        self.make()?;
        let mut text = serde_json::to_vec_pretty(state)?;
        text.push(b'\n');
        write_whole(&self.folder, LIST, &text)
    }

    /// Nothing is watched on this computer. If that changes, everything that is there then counts as allowed.
    pub fn forget(&self) -> io::Result<()> {
        match fs::remove_file(self.folder.join(LIST)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn make(&self) -> io::Result<()> {
        let mut folder = fs::DirBuilder::new();
        folder.recursive(true).mode(0o700).create(self.texts())
    }

    /// Keeps a text, unless it isn't what its checksum says.
    pub fn keep(&self, name: &str, content: &str) -> io::Result<()> {
        let text = hex::decode(content).map_err(io::Error::other)?;
        if print(&[&text]) != name || text.len() as u64 > KEPT {
            return Err(io::Error::other("A text isn't what it says it is."));
        }
        self.make()?;
        write_whole(&self.texts(), name, &text)
    }

    /// In hexadecimal digits. `None` if it isn't there, or not any more what it was.
    pub fn text(&self, name: &str) -> Option<String> {
        let is_name = name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit());
        let file = File::open(self.texts().join(is_name.then_some(name)?)).ok()?;
        let mut text = Vec::new();
        file.take(KEPT + 1).read_to_end(&mut text).ok()?;
        (print(&[&text]) == name).then(|| hex::encode(text))
    }

    /// The texts that are there.
    pub fn known(&self) -> BTreeSet<String> {
        let entries = fs::read_dir(self.texts()).into_iter().flatten().flatten();
        entries
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.len() == 64)
            .collect()
    }

    /// Erases the texts that nobody needs any more.
    pub fn tidy(&self, state: &State) {
        let needed = state.texts();
        for name in self.known().difference(&needed) {
            let _ = fs::remove_file(self.texts().join(name));
        }
    }
}

/// A crash leaves the old file or the new one.
fn write_whole(folder: &Path, name: &str, text: &[u8]) -> io::Result<()> {
    let new = folder.join(format!(".{name}.new"));
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text)?;
    file.sync_all()?;
    fs::rename(&new, folder.join(name))?;
    File::open(folder)?.sync_all()
}
