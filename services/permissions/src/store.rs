//! The answers on the disk, in `~/.local/state/doma/permissions/`:
//!
//! ```text
//! krita.json          every answer about one app
//! .everywhere.json    what counts for all apps
//! .begun.json         see `before.rs`
//! ```
//!
//! Each is written whole. One that can't be read is kept as `krita.json.unreadable`, and then the app is one that nobody has decided
//! about: what is broken never allows anything.

use crate::before::Begun;
use crate::places::{Places, write_whole};
use doma_permissions::{App, Everywhere, Source};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

const EVERYWHERE: &str = ".everywhere.json";
const BEGUN: &str = ".begun.json";

pub struct Store {
    folder: PathBuf,
    apps: BTreeMap<String, App>,
    everywhere: Everywhere,
    begun: Begun,
    /// Files that aren't what they should be on the disk yet.
    due: BTreeSet<String>,
}

enum Read<T> {
    Fine(T),
    /// There is none.
    None,
    Broken,
}

fn read<T: DeserializeOwned>(path: &Path) -> Read<T> {
    let text = match std::fs::read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Read::None,
        Err(error) => {
            tracing::error!("\"{}\" can't be read: {error}", path.display());
            return Read::Broken;
        }
    };
    match serde_json::from_slice(&text) {
        Ok(read) => Read::Fine(read),
        Err(error) => {
            tracing::error!("\"{}\" can't be read: {error}", path.display());
            // A copy, because the file itself has to be there until its next version is.
            let aside = path.with_extension("json.unreadable");
            if let Err(error) = std::fs::copy(path, &aside) {
                tracing::warn!("It can't be kept aside either: {error}");
            }
            Read::Broken
        }
    }
}

impl Store {
    /// Reads everything, and writes nothing yet: only the service that has the name on the bus may do that.
    pub fn load(places: &Places) -> Store {
        let folder = places.answers();
        let mut due = BTreeSet::new();
        let mut apps = BTreeMap::new();
        for file in folder.read_dir().into_iter().flatten().flatten() {
            let name = file.file_name();
            let Some(id) = name.to_str().and_then(from_file_name) else {
                continue;
            };
            let app = match read::<App>(&file.path()) {
                Read::Fine(app) => App {
                    app: id.clone(),
                    source: Source::of(&id),
                    ..app
                },
                _ => {
                    due.insert(id.clone());
                    new_app(&id)
                }
            };
            apps.insert(id, app);
        }
        let everywhere = match read(&folder.join(EVERYWHERE)) {
            Read::Fine(everywhere) => everywhere,
            Read::None => Everywhere::default(),
            // It may have said so, and turning them on again is a click.
            Read::Broken => {
                due.insert(EVERYWHERE.into());
                Everywhere {
                    camera_off: true,
                    microphone_off: true,
                    ..Everywhere::default()
                }
            }
        };
        let begun = match read(&folder.join(BEGUN)) {
            Read::Fine(begun) => begun,
            Read::None if apps.is_empty() => {
                due.insert(BEGUN.into());
                Begun::now(places)
            }
            // It has begun long ago, and nobody knows with whom.
            _ => {
                due.insert(BEGUN.into());
                Begun::default()
            }
        };
        Store {
            folder,
            apps,
            everywhere,
            begun,
            due,
        }
    }

    /// Every app with an answer.
    pub fn apps(&self) -> Vec<App> {
        let before = self.begun.apps_from_before.iter();
        let before = before.filter(|id| !self.apps.contains_key(*id));
        let mut all: Vec<App> = self.apps.values().cloned().collect();
        all.extend(before.map(|id| from_before(id)));
        all
    }

    pub fn app(&self, id: &str) -> App {
        match self.apps.get(id) {
            Some(app) => app.clone(),
            None if self.begun.apps_from_before.contains(id) => from_before(id),
            None => new_app(id),
        }
    }

    pub fn everywhere(&self) -> &Everywhere {
        &self.everywhere
    }

    /// Takes the answers of an app as they are now. [`Store::write`] brings them to the disk. Returns whether they are news.
    pub fn put(&mut self, app: App) -> bool {
        if self.app(&app.app) == app {
            return false;
        }
        self.due.insert(app.app.clone());
        self.apps.insert(app.app.clone(), app);
        true
    }

    pub fn put_everywhere(&mut self, everywhere: Everywhere) {
        self.everywhere = everywhere;
        self.due.insert(EVERYWHERE.into());
    }

    /// Writes what isn't on the disk yet. What can't be written counts all the same, and is tried again with the next change.
    pub fn write(&mut self) {
        for name in std::mem::take(&mut self.due) {
            let done = match name.as_str() {
                EVERYWHERE => self.write_one(EVERYWHERE, &self.everywhere),
                BEGUN => self.write_one(BEGUN, &self.begun),
                id => self.write_one(&file_name(id), &self.app(id)),
            };
            if let Err(error) = done {
                tracing::error!("The answers in \"{name}\" can't be written: {error}");
                self.due.insert(name);
            }
        }
    }

    fn write_one(&self, name: &str, what: &impl Serialize) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(what).map_err(io::Error::other)?;
        write_whole(&self.folder.join(name), &text)
    }
}

fn new_app(id: &str) -> App {
    App {
        app: id.into(),
        source: Source::of(id),
        ..App::default()
    }
}

fn from_before(id: &str) -> App {
    App {
        decided: true,
        everything: true,
        ..new_app(id)
    }
}

/// Whether this can be the ID of an app: something to read, and short enough for the name of a file.
pub fn is_app(id: &str) -> bool {
    let is_fine = |c: char| !c.is_control() && c != '/';
    !id.is_empty() && id.chars().all(is_fine) && escaped(id).len() <= 200
}

/// An ID with nothing but letters, digits, `.`, `-` and `_`. The rest is `%2B`.
pub fn escaped(id: &str) -> String {
    let mut name = String::new();
    for byte in id.bytes() {
        match byte {
            b'.' | b'-' | b'_' => name.push(byte.into()),
            _ if byte.is_ascii_alphanumeric() => name.push(byte.into()),
            _ => name.push_str(&format!("%{byte:02X}")),
        }
    }
    name
}

fn file_name(id: &str) -> String {
    let name = escaped(id);
    match name.strip_prefix('.') {
        Some(rest) => format!("%2E{rest}.json"),
        None => format!("{name}.json"),
    }
}

/// `None` for every file that isn't about an app.
fn from_file_name(name: &str) -> Option<String> {
    let name = name.strip_suffix(".json").filter(|n| !n.starts_with('.'))?;
    let mut bytes = Vec::new();
    let mut rest = name.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let digits = [rest.next()?, rest.next()?];
        let digits = std::str::from_utf8(&digits).ok()?;
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
    }
    let id = String::from_utf8(bytes).ok()?;
    // Two files can't be about the same app.
    (is_app(&id) && file_name(&id) == format!("{name}.json")).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_has_a_file_of_its_own() {
        for (id, name) in [
            ("org.gimp.GIMP", "org.gimp.GIMP.json"),
            ("a b+c", "a%20b%2Bc.json"),
            (".hidden", "%2Ehidden.json"),
            ("%41", "%2541.json"),
            ("grün", "gr%C3%BCn.json"),
        ] {
            assert_eq!(file_name(id), name);
            assert_eq!(from_file_name(name).as_deref(), Some(id));
        }
        for name in [
            ".everywhere.json",
            "krita",
            "%4.json",
            "%41.json",
            "krita.json.unreadable",
        ] {
            assert_eq!(from_file_name(name), None, "{name}");
        }
        assert!(!is_app("../krita") && !is_app("") && !is_app(&"ü".repeat(60)));
    }
}
