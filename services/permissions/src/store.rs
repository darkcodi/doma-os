//! The answers on the disk, in `~/.local/state/doma/permissions/`:
//!
//! ```text
//! krita.json          every answer about one app
//! .everywhere.json    what counts for all apps
//! .begun.json         see `before.rs`
//! ```
//!
//! Each is written whole. One that can't be read is kept as `krita.json.unreadable`, and then the app is one that nobody has decided
//! about: what is broken never allows anything. What it has refused is taken from [`IN_PROFILE`], so that stays refused. If one is gone,
//! all of its answers are.

use crate::before::Begun;
use crate::places::{Places, write_whole};
use doma_permissions::{App, Everywhere, Kept, Lines};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

/// Which copy counts, here or in the profile, is in there, too.
use doma_permissions::files::{
    ALL_APPS, ARRIVING, Arrival, Arriving, BEGUN, EVERYWHERE, IN_PROFILE, TAKING, apps as ids,
    file_name, read as read_there,
};
pub use doma_permissions::files::{escaped, is_app};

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
        let agreed: BTreeMap<String, Lines> =
            read_there(&folder.join(IN_PROFILE)).unwrap_or_default();
        let known = |id: &str| {
            let mut lines = agreed.get(id).cloned().unwrap_or_default();
            // Its next start asks as the first one did.
            lines.remove("first-start");
            lines
        };
        let mut due = BTreeSet::new();
        let mut apps = BTreeMap::new();
        let mut has_begun = false;
        let there = ids(&folder, &agreed).unwrap_or_else(|error| {
            tracing::error!("\"{}\" can't be read: {error}", folder.display());
            agreed.keys().filter(|id| is_app(id)).cloned().collect()
        });
        for id in there {
            let file = read::<App>(&folder.join(file_name(&id)));
            has_begun |= !matches!(file, Read::None);
            let app = match file {
                Read::Fine(app) => app,
                Read::None => {
                    due.insert(id.clone());
                    App::agreed(&id, agreed.get(&id).unwrap_or(&Lines::new()))
                }
                Read::Broken => {
                    due.insert(id.clone());
                    App::new(&id).take(&Lines::new(), &known(&id), false)
                }
            };
            apps.insert(id, app);
        }
        let everywhere = match read(&folder.join(EVERYWHERE)) {
            Read::Fine(everywhere) => everywhere,
            Read::None => match agreed.get(ALL_APPS) {
                Some(lines) => {
                    due.insert(EVERYWHERE.into());
                    Everywhere::default().take(&Lines::new(), lines, true)
                }
                None => Everywhere::default(),
            },
            // It may have said so, and turning them on again is a click.
            Read::Broken => {
                due.insert(EVERYWHERE.into());
                let off = Everywhere {
                    camera_off: true,
                    microphone_off: true,
                    ..Everywhere::default()
                };
                off.take(&Lines::new(), &known(ALL_APPS), false)
            }
        };
        let begun = match read(&folder.join(BEGUN)) {
            Read::Fine(begun) => begun,
            Read::None if !has_begun => {
                due.insert(BEGUN.into());
                Begun::now(places)
            }
            // It has begun long ago, and nobody knows with whom.
            _ => {
                due.insert(BEGUN.into());
                Begun::default()
            }
        };
        for (id, app) in &mut apps {
            let was_before = begun.apps_from_before.contains(id);
            *app = std::mem::take(app).known_as(id, was_before);
        }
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
            None => App::new(id),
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

    /// Takes the answers that the profile has and this computer doesn't, see [`doma_permissions::files`]. Only the service that has the
    /// name may do that. Returns the apps that have other answers now.
    pub fn arrive(&mut self) -> Vec<String> {
        let (taking, arriving) = (self.folder.join(TAKING), self.folder.join(ARRIVING));
        let mut news = Vec::new();
        // What the service before this one hasn't finished comes first. The owner can have answered since, so it allows nothing any more.
        for is_new in [false, true] {
            if is_new && std::fs::rename(&arriving, &taking).is_err() {
                break;
            }
            let all: Arriving = read_there(&taking).unwrap_or_default();
            for (id, Arrival { was, then }) in all.0 {
                if id == ALL_APPS {
                    let everywhere = self.everywhere.take(&was, &then, is_new);
                    if everywhere != self.everywhere {
                        self.put_everywhere(everywhere);
                        news.push(id);
                    }
                } else if is_app(&id) && self.put(self.app(&id).take(&was, &then, is_new)) {
                    news.push(id);
                }
            }
            self.write();
            if !self.due.is_empty() {
                // The disk is full. They count, and the next one tries it again.
                break;
            }
        }
        news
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
        if self.due.is_empty() {
            let _ = std::fs::remove_file(self.folder.join(TAKING));
        }
    }

    fn write_one(&self, name: &str, what: &impl Serialize) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(what).map_err(io::Error::other)?;
        write_whole(&self.folder.join(name), &text)
    }
}

fn from_before(id: &str) -> App {
    App {
        decided: true,
        from_before: Some(true),
        everything: true,
        ..App::new(id)
    }
}
