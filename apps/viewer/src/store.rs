//! The pictures that are in memory: the one that shows, and those that will probably be asked for next.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use doma_pictures::{Problem, Shown, whole};

/// Enough for a display of 5120 x 2160 pixels. A photo with more begins at half its size, which is faster and smaller, and all
/// of it is read once somebody looks closer.
const FIRST: u64 = 12_000_000;
/// The most that is ever in memory of one picture. With its copies, that takes 256 MB.
const CLOSER: u64 = 48_000_000;
/// The one that shows, and the ones beside it.
const KEPT: usize = 3;

/// How a picture is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detail {
    /// Enough for all of it on the display.
    First,
    /// Every pixel, or as many as there is room for.
    Closer,
}

/// A picture that was read, or why it wasn't.
pub struct Read {
    pub file: PathBuf,
    pub detail: Detail,
    changed: Option<SystemTime>,
    pub shown: Result<Arc<Shown>, String>,
}

fn changed(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).ok()?.modified().ok()
}

/// Has it read. Takes as long as it takes.
pub fn read(file: PathBuf, detail: Detail) -> Read {
    let changed = changed(&file);
    let most = match detail {
        Detail::First => FIRST,
        Detail::Closer => CLOSER,
    };
    let shown = whole(&file, most).map(Arc::new).map_err(|problem| {
        match &problem {
            Problem::Closed(e) | Problem::NoReader(e) => tracing::warn!("{}: {e}", file.display()),
            other => tracing::debug!("{}: {other:?}", file.display()),
        }
        problem.to_string()
    });
    Read {
        file,
        detail,
        changed,
        shown,
    }
}

/// Whether there is more in the file than in memory.
pub fn has_more(shown: &Shown) -> bool {
    let first = shown.levels[0];
    let all = u64::from(shown.width) * u64::from(shown.height);
    let here = u64::from(first.width) * u64::from(first.height);
    // The file is halved until it fits, so this is what reading it again would bring.
    here < all && here * 4 <= CLOSER.max(FIRST) * 2
}

#[derive(Default)]
pub struct Store {
    /// The one that was used last comes last.
    kept: Vec<Read>,
    /// What is being read.
    loading: Vec<(PathBuf, Detail)>,
}

impl Store {
    /// The picture, if it is here and the file is still the same.
    pub fn get(&mut self, file: &Path) -> Option<&Read> {
        let at = self.kept.iter().position(|read| read.file == file)?;
        let read = self.kept.remove(at);
        if read.changed != changed(file) {
            return None;
        }
        self.kept.push(read);
        self.kept.last()
    }

    /// Whether somebody has to read it. Then it counts as being read from now on.
    pub fn begin(&mut self, file: &Path, detail: Detail) -> bool {
        let is_loading = self
            .loading
            .iter()
            .any(|(other, known)| other == file && *known >= detail);
        let is_here = self
            .kept
            .iter()
            .any(|read| read.file == file && read.detail >= detail);
        if is_loading || is_here {
            return false;
        }
        self.loading.push((file.to_owned(), detail));
        true
    }

    /// It was read. `wanted` are the only ones worth keeping.
    pub fn put(&mut self, read: Read, wanted: &[&Path]) {
        self.loading
            .retain(|(file, detail)| (file, *detail) != (&read.file, read.detail));
        let is_better = |other: &Read| other.file == read.file && other.detail > read.detail;
        if !self.kept.iter().any(is_better) {
            self.kept.retain(|other| other.file != read.file);
            self.kept.push(read);
        }
        self.keep(wanted);
    }

    /// Lets go of all others, and of what is too large to be kept for later.
    pub fn keep(&mut self, wanted: &[&Path]) {
        self.kept.retain(|read| {
            let at = wanted.iter().position(|file| *file == read.file);
            // The first is the one that shows.
            at == Some(0) || at.is_some_and(|at| at < KEPT) && read.detail == Detail::First
        });
    }

    /// The file is another one now, or gone.
    pub fn forget(&mut self, file: &Path) {
        self.kept.retain(|read| read.file != file);
    }

    /// How much memory all of them take.
    pub fn memory(&self) -> usize {
        self.kept
            .iter()
            .filter_map(|read| Some(read.shown.as_ref().ok()?.memory()))
            .sum()
    }
}
