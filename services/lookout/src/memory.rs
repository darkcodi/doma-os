//! What a look has said already, and what the owner wants to hear nothing more about: `~/.local/state/doma/lookout/holes.json`.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Nobody has read about more than this many things.
const MOST: u64 = 16 * 1024 * 1024;

/// The memory of one look. Whoever has it open has it alone: a click on a button waits until a look has ended.
///
/// Things are named by any text that stays the same, such as the ID of an entry and a folder. Nothing is on the disk before
/// [`save`](Memory::save).
#[derive(Debug)]
pub struct Memory {
    file: PathBuf,
    saved: Saved,
    _alone: File,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Saved {
    /// The day of the last look that got to its end.
    looked: Option<Date>,
    said: BTreeMap<String, Date>,
    ignored: BTreeMap<String, Date>,
    /// Whatever else a look wants to know next time.
    #[serde(skip_serializing_if = "Map::is_empty")]
    notes: Map<String, Value>,
    /// What a newer version of Doma has written there.
    #[serde(flatten)]
    newer: Map<String, Value>,
}

impl Memory {
    /// `state` is Doma's folder, see [`state_folder`](crate::state_folder). A file that can't be read is as good as none: something
    /// is said a second time then.
    pub fn open(state: &Path, look: &str) -> io::Result<Memory> {
        let folder = state.join("lookout");
        fs::create_dir_all(&folder)?;
        let alone = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join(format!("{look}.lock")))?;
        alone.lock()?;
        let file = folder.join(format!("{look}.json"));
        let saved = match read(&file) {
            Ok(saved) => saved,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Saved::default(),
            Err(error) => {
                tracing::warn!("{} can't be read: {error}", file.display());
                Saved::default()
            }
        };
        Ok(Memory {
            file,
            saved,
            _alone: alone,
        })
    }

    pub fn was_said(&self, what: &str) -> bool {
        self.saved.said.contains_key(what)
    }

    pub fn is_ignored(&self, what: &str) -> bool {
        self.saved.ignored.contains_key(what)
    }

    /// Everything that is ignored, and since when.
    pub fn ignored(&self) -> &BTreeMap<String, Date> {
        &self.saved.ignored
    }

    pub fn say(&mut self, what: impl Into<String>) {
        self.saved.said.entry(what.into()).or_insert_with(today);
    }

    pub fn ignore(&mut self, what: impl Into<String>) {
        self.saved.ignored.entry(what.into()).or_insert_with(today);
    }

    /// It counts again.
    pub fn stop_ignoring(&mut self, what: &str) {
        self.saved.ignored.remove(what);
    }

    /// Forgets that anything else was said. A thing that has gone and comes back is new.
    pub fn forget_said_but(&mut self, stays: impl Fn(&str) -> bool) {
        self.saved.said.retain(|what, _| stays(what));
    }

    /// The day of the last look, noted with [`looked`](Memory::looked).
    pub fn last_look(&self) -> Option<Date> {
        self.saved.looked
    }

    /// A look got to its end today.
    pub fn looked(&mut self) {
        self.saved.looked = Some(today());
    }

    /// Something of the look's own, by a name that it chooses.
    pub fn note(&self, name: &str) -> Option<&Value> {
        self.saved.notes.get(name)
    }

    pub fn set_note(&mut self, name: &str, value: Value) {
        self.saved.notes.insert(name.into(), value);
    }

    /// After a power cut there is the old file or the new one, and never half of one.
    pub fn save(&self) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(&self.saved)?;
        let new = self.file.with_extension("new");
        let mut file = File::create(&new)?;
        file.write_all(&text)?;
        file.sync_all()?;
        fs::rename(&new, &self.file)
    }
}

fn read(file: &Path) -> io::Result<Saved> {
    if fs::metadata(file)?.len() > MOST {
        return Err(io::Error::other("it is too large"));
    }
    Ok(serde_json::from_slice(&fs::read(file)?)?)
}

pub(crate) fn today() -> Date {
    let now = jiff::Timestamp::now();
    now.to_zoned_datetime(jiff::tz::TimeZone::system()).date()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_remembers_and_forgets() {
        let state = tempfile::tempdir().unwrap();
        let mut memory = Memory::open(state.path(), "holes").unwrap();
        assert!(!memory.was_said("a") && memory.last_look().is_none());
        memory.say("a");
        memory.say("b");
        memory.ignore("c");
        memory.set_note("etag", "\"x\"".into());
        memory.looked();
        memory.save().unwrap();
        // Another look has its own.
        let other = Memory::open(state.path(), "keys").unwrap();
        assert!(!other.was_said("a"));
        drop(memory);
        let mut memory = Memory::open(state.path(), "holes").unwrap();
        assert!(memory.was_said("a") && memory.was_said("b") && memory.is_ignored("c"));
        assert_eq!(memory.note("etag"), Some(&"\"x\"".into()));
        assert_eq!(memory.last_look(), Some(today()));
        memory.forget_said_but(|what| what == "a");
        memory.stop_ignoring("c");
        assert!(memory.was_said("a") && !memory.was_said("b") && !memory.is_ignored("c"));
    }

    #[test]
    fn a_broken_file_is_none_and_a_newer_one_keeps_what_is_new() {
        let state = tempfile::tempdir().unwrap();
        let file = state.path().join("lookout/holes.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        for broken in ["", "{\"said\": 3}", "[[[[", "{\"looked\": \"soon\"}"] {
            fs::write(&file, broken).unwrap();
            let memory = Memory::open(state.path(), "holes").unwrap();
            assert_eq!(memory.saved, Saved::default());
        }
        fs::write(
            &file,
            r#"{"said": {"a": "2026-12-30"}, "asleep": {"b": 1}}"#,
        )
        .unwrap();
        let mut memory = Memory::open(state.path(), "holes").unwrap();
        memory.say("c");
        memory.save().unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("\"asleep\"") && text.contains("2026-12-30"),
            "{text}"
        );
    }
}
