//! What Doma remembers about Firefox, in `~/.config/mozilla/firefox/doma/`: beside the profiles of Firefox, so it is as protected as they are. It says
//! what the owner has agreed to, so no other program may write it.
//!
//! | File | What it is |
//! | --- | --- |
//! | `memory.json` | the [`Memory`] |
//! | `bookmarks/` | all bookmarks as they were before each import, the last 15 |
//! | `extensions/` | extensions that have come and that Firefox hasn't got yet |
//!
//! The number of the memory is also in `~/.local/state/doma`, open to every program. Whoever changes it there can only make Doma forget what Firefox had
//! at the last look, and then nothing is taken out of Firefox.

use super::folder::{Folder, may_go_on};
use crate::error::{Failure, Result};
use crate::places::Places;
use doma_firefox::Tree;
use doma_firefox::look::{Memory, VERSION};
use serde::Deserialize;
use std::fs::File;

pub(super) const PLACE: &str = ".config/mozilla/firefox/doma";
pub(super) const FILE: &str = "memory.json";
/// In Doma's own folder.
pub(super) const NUMBER: &str = "firefox-memory";
const TREES: &str = "bookmarks";
const EXTENSIONS: &str = "extensions";

/// More than all bookmarks and all settings that Doma takes, several times over.
const MOST: usize = 256 << 20;
const OLD_TREES: usize = 15;

/// The memory on the disk.
pub struct Keeper<'a> {
    folder: Folder,
    places: &'a Places,
    /// As it is there now.
    kept: Option<Memory>,
    number: u64,
}

#[derive(Deserialize)]
struct Form {
    #[serde(default)]
    version: u32,
}

impl<'a> Keeper<'a> {
    /// Opens the folder, and makes it if there is none. `None`: a newer Doma has written it, and then this one does nothing at all.
    ///
    /// An error isn't the same as an empty memory. The guard may not know this service yet, and somebody has to try again.
    pub fn open(home: &Folder, places: &'a Places) -> Result<Option<(Keeper<'a>, Memory)>> {
        let failed = |error| Failure::io(home.path().join(PLACE))(error);
        let folder = home.make(PLACE).map_err(failed)?;
        folder.sweep().map_err(failed)?;
        for name in [TREES, EXTENSIONS] {
            if let Some(folder) = folder.folder(name).map_err(failed)? {
                folder.sweep().map_err(failed)?;
            }
        }
        let bytes = folder.read(FILE, MOST).map_err(failed)?;
        let form = bytes.as_deref().map(serde_json::from_slice::<Form>);
        if let Some(Ok(form)) = &form
            && form.version > VERSION
        {
            tracing::info!("A newer Doma has looked after Firefox, so this one leaves it alone");
            return Ok(None);
        }
        let kept: Option<Memory> = bytes.and_then(|bytes| {
            let read = serde_json::from_slice(&bytes);
            read.inspect_err(|error| {
                tracing::warn!("What Doma remembers about Firefox is damaged: {error}");
            })
            .ok()
        });
        let number = number(places);
        let mut memory = kept.clone().unwrap_or_default();
        if kept.is_some() && memory.number < number {
            tracing::info!(
                "An older memory about Firefox is back, so Doma looks at all of it anew"
            );
            memory.forget_firefox();
        }
        let keeper = Keeper {
            folder,
            places,
            number: number.max(memory.number),
            kept,
        };
        Ok(Some((keeper, memory)))
    }

    /// Returns once it would survive a power cut. Does nothing if it says the same as before.
    pub fn save(&mut self, memory: &Memory) -> Result<()> {
        let mut new = memory.clone();
        if let Some(kept) = &self.kept {
            new.number = kept.number;
            if new == *kept {
                return Ok(());
            }
        }
        new.number = self.number.saturating_add(1);
        let bytes = serde_json::to_vec(&new)?;
        let saved = self.folder.replace(FILE, &bytes, 0o600);
        saved.map_err(Failure::io(self.folder.path().join(FILE)))?;
        self.number = new.number;
        self.kept = Some(new);
        // The other one second. If the computer stops before that, it is only behind.
        may_go_on().map_err(Failure::io(NUMBER))?;
        let path = self.places.state.join(NUMBER);
        self.places
            .write_own(&path, self.number.to_string().as_bytes())
    }

    /// All bookmarks, for whoever wants them back.
    pub fn keep_tree(&self, tree: &Tree, now: i64) -> Result<()> {
        let bytes = serde_json::to_vec(tree)?;
        let write = || {
            let folder = self.folder.make(TREES)?;
            let mut names = folder.names()?;
            // Numbers of the same length are in the order of their time.
            names.sort();
            let too_many = (names.len() + 1).saturating_sub(OLD_TREES);
            for old in &names[..too_many] {
                folder.remove(old)?;
            }
            folder.replace(&format!("{now:015}.json"), &bytes, 0o600)
        };
        write().map_err(Failure::io(self.folder.path().join(TREES)))
    }

    /// The file of an extension that has come. `None`: there is none.
    pub fn extension(&self, id: &str) -> Result<Option<File>> {
        let open = || match self.folder.folder(EXTENSIONS)? {
            Some(folder) => folder.open(&file_of(id)),
            None => Ok(None),
        };
        let file = open().map_err(Failure::io(self.folder.path().join(EXTENSIONS)))?;
        Ok(file.map(|(file, _)| file))
    }

    pub fn put_extension(&self, id: &str, file: &[u8]) -> Result<()> {
        let folder = self.folder.make(EXTENSIONS);
        folder
            .and_then(|folder| folder.replace(&file_of(id), file, 0o600))
            .map_err(Failure::io(self.folder.path().join(EXTENSIONS)))
    }

    /// Firefox has it now, or nobody wants it any more.
    pub fn forget_extension(&self, id: &str) -> Result<()> {
        let folder = self.folder.make(EXTENSIONS);
        folder
            .and_then(|folder| folder.remove(&file_of(id)))
            .map_err(Failure::io(self.folder.path().join(EXTENSIONS)))
    }
}

/// `id` comes from `crates/firefox`, which refuses one with a `/` in it.
pub(super) fn file_of(id: &str) -> String {
    format!("{id}.xpi")
}

/// 0 if nobody knows.
fn number(places: &Places) -> u64 {
    let text = places.read_own(&places.state.join(NUMBER));
    let text = text.ok().and_then(|text| String::from_utf8(text).ok());
    text.and_then(|text| text.trim().parse().ok())
        .unwrap_or_default()
}
