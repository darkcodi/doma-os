//! What isn't saved yet, kept in Doma's own state, which no restart erases. A crash, a sign-out or an empty battery loses no more
//! than the last second.

use std::{
    collections::HashSet,
    fs,
    io::{self, BufWriter, Write},
    ops::Range,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};

use crate::{file::Stamp, format::Format};

/// About a draft. Its text is in a file beside it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub file: Option<PathBuf>,
    pub format: Format,
    /// What the file was like when the draft began.
    pub stamp: Option<Stamp>,
    /// What was selected, in bytes, or where the cursor was. Doma 0.2.1 and earlier versions don't say it.
    pub selected: Option<Range<usize>>,
}

/// The folder with all drafts. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Drafts {
    folder: PathBuf,
    /// Those that nobody needs any more, so that a slow thread doesn't bring one back.
    gone: Arc<Mutex<HashSet<String>>>,
}

impl Drafts {
    pub fn new(folder: PathBuf) -> Drafts {
        Drafts {
            folder,
            gone: Arc::default(),
        }
    }

    fn files(&self, id: &str) -> (PathBuf, PathBuf) {
        (
            self.folder.join(format!("{id}.json")),
            self.folder.join(format!("{id}.txt")),
        )
    }

    /// Writes a draft, unless it was removed meanwhile.
    pub fn keep(&self, id: &str, about: &About, parts: &[Arc<str>]) -> io::Result<()> {
        let gone = self.gone.lock().unwrap_or_else(PoisonError::into_inner);
        if gone.contains(id) {
            return Ok(());
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.folder)?;
        let (json, text) = self.files(id);
        whole(&text, |to| {
            parts
                .iter()
                .try_for_each(|part| to.write_all(part.as_bytes()))
        })?;
        whole(&json, |to| to.write_all(&serde_json::to_vec(about)?))
    }

    /// The same for a draft whose text is there already.
    pub fn note(&self, id: &str, about: &About) -> io::Result<()> {
        let gone = self.gone.lock().unwrap_or_else(PoisonError::into_inner);
        if gone.contains(id) {
            return Ok(());
        }
        whole(&self.files(id).0, |to| {
            to.write_all(&serde_json::to_vec(about)?)
        })
    }

    pub fn remove(&self, id: &str) {
        let mut gone = self.gone.lock().unwrap_or_else(PoisonError::into_inner);
        gone.insert(id.to_string());
        let (json, text) = self.files(id);
        let _ = fs::remove_file(json);
        let _ = fs::remove_file(text);
    }

    /// All that are there, the oldest first.
    pub fn read(&self) -> Vec<(String, About, String)> {
        let Ok(folder) = fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        let mut found: Vec<_> = folder
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let id = path.file_stem()?.to_str()?.to_string();
                let about = fs::read(path.with_extension("json")).ok();
                // A text whose other half is broken is still somebody's text.
                let about = about
                    .and_then(|about| serde_json::from_slice(&about).ok())
                    .unwrap_or_default();
                let is_text = path.extension()? == "txt";
                let text = is_text.then(|| fs::read(&path).ok())??;
                Some((id, about, String::from_utf8_lossy(&text).into_owned()))
            })
            .collect();
        found.sort_by(|one, other| one.0.cmp(&other.0));
        found
    }
}

/// All of it or nothing, also when the power fails.
fn whole(file: &Path, write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let part = file.with_extension("part");
    let mut options = fs::OpenOptions::new();
    // Unsaved words can be private.
    let new = options
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)?;
    let mut to = BufWriter::new(&new);
    write(&mut to)?;
    to.flush()?;
    drop(to);
    new.sync_all()?;
    fs::rename(&part, file)
}
