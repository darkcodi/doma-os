//! Local recovery records. Only the profile remembers whom to leave alone.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use doma_bus::types::{Deed, Did, Noticed};
use serde::{Deserialize, Serialize};

/// A week.
const KEPT_FOR: i64 = 7 * 24 * 3600;
const MOST: usize = 50;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct State {
    pub watched: History,
    /// The units whose priority is low. If this program was cut off, the next one puts them back.
    pub low: Vec<String>,
    last: u32,
    #[serde(skip)]
    path: PathBuf,
}

/// Keep the old nesting for recovery across updates, ignoring any old settings.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub noticed: Vec<Noticed>,
}

impl State {
    /// `$XDG_STATE_HOME/doma/watcher.json`. Doma keeps that folder across restarts.
    pub fn place() -> PathBuf {
        let get = |name| std::env::var_os(name).filter(|value| !value.is_empty());
        let state = get("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| {
            Path::new(&get("HOME").unwrap_or_else(|| "/".into())).join(".local/state")
        });
        state.join("doma/watcher.json")
    }

    /// Nobody is stuck any more that was before this program started.
    pub fn open(path: PathBuf) -> State {
        let read = fs::read(&path).ok();
        let read = read.and_then(|bytes| {
            let read = serde_json::from_slice::<State>(&bytes);
            read.inspect_err(|e| tracing::warn!("{} is damaged: {e}", path.display()))
                .ok()
        });
        let mut state = State {
            path,
            ..read.unwrap_or_default()
        };
        for noticed in &mut state.watched.noticed {
            noticed.over = true;
        }
        state
    }

    /// Adds something, and forgets what is old.
    pub fn add(&mut self, mut noticed: Noticed) -> u32 {
        self.last = self.last.wrapping_add(1);
        noticed.id = self.last;
        let old = now() - KEPT_FOR;
        let all = &mut self.watched.noticed;
        all.retain(|one| !one.over || one.did.last().is_some_and(|did| did.at > old));
        all.insert(0, noticed);
        all.truncate(MOST);
        self.last
    }

    pub fn get(&mut self, id: u32) -> Option<&mut Noticed> {
        let mut all = self.watched.noticed.iter_mut();
        all.find(|noticed| noticed.id == id)
    }

    /// Whatever is stuck or low goes on being so.
    pub fn clear(&mut self) {
        self.watched.noticed.retain(|noticed| !noticed.over);
    }

    pub fn save(&self) {
        let save = || -> io::Result<()> {
            let folder = self.path.parent().ok_or(io::ErrorKind::NotFound)?;
            fs::create_dir_all(folder)?;
            // In one piece, or a power cut would leave half of it.
            let new = self.path.with_extension("json.new");
            fs::write(&new, serde_json::to_vec_pretty(self)?)?;
            fs::rename(&new, &self.path)
        };
        if let Err(e) = save() {
            tracing::warn!("{} can't be written: {e}", self.path.display());
        }
    }
}

pub fn did(what: Deed) -> Did {
    Did { at: now(), what }
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_noticed_stays_for_a_week_without_storing_preferences() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("doma/watcher.json");
        let mut state = State::open(path.clone());
        let one = |app: &str, at| Noticed {
            app: app.into(),
            did: vec![Did {
                at,
                what: Deed::Noticed,
            }],
            ..Noticed::default()
        };
        let old = state.add(one("old", now() - KEPT_FOR - 1));
        let young = state.add(one("young", now() - 60));
        assert_ne!(old, young);
        state.low = vec!["app-doma-old-1.scope".into()];
        state.save();

        let mut old = serde_json::to_value(&state).unwrap();
        old["watched"]["lowers"] = false.into();
        old["watched"]["left-alone"] = serde_json::json!({"org.gimp.GIMP":"GIMP"});
        fs::write(&path, old.to_string()).unwrap();

        let mut state = State::open(path.clone());
        assert_eq!(state.low.len(), 1, "somebody has to put it back");
        assert!(state.watched.noticed.iter().all(|noticed| noticed.over));
        state.add(one("new", now()));
        let apps = state.watched.noticed.iter().map(|noticed| &*noticed.app);
        assert_eq!(apps.collect::<Vec<_>>(), ["new", "young"]);
        state.clear();
        assert_eq!(state.watched.noticed.len(), 1);
        state.save();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("lowers") && !saved.contains("left-alone"));

        fs::write(&path, "{ half").unwrap();
        assert_eq!(State::open(path).watched, History::default());
    }
}
