//! The pictures that belong together: those of a folder, in the order in which Explorer shows them.

use std::path::{Path, PathBuf};

use doma_explorer::{disk::read, home::Home, model::Saved};
use doma_pictures::is_picture;
use serde::Deserialize;

/// What Explorer keeps, as the toolkit writes it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct State {
    app: Saved,
}

/// Where Explorer keeps how each folder is shown.
pub fn explorers_state(home: &Path) -> PathBuf {
    let folder = std::env::var_os("DOMA_STATE").filter(|folder| !folder.is_empty());
    let folder = folder.map_or_else(|| home.join(".local/state/doma"), PathBuf::from);
    folder.join("apps/explorer.json")
}

/// The pictures of a folder. `state` is what [`explorers_state`] names, and without it they go by name.
pub fn pictures_in(folder: &Path, home: &Path, state: &Path) -> Vec<PathBuf> {
    let state = std::fs::read(state).unwrap_or_default();
    let state: State = serde_json::from_slice(&state).unwrap_or_default();
    let look = state.app.look_of(&Home::new(home), folder);
    let mut entries = read::read(folder, &Default::default()).unwrap_or_default();
    entries.retain(|entry| {
        !entry.folder && (look.hidden || !entry.is_hidden()) && is_picture(Path::new(&entry.name))
    });
    entries.sort_by(|x, y| look.compare(x, y, std::cmp::Ordering::Equal));
    entries
        .iter()
        .map(|entry| folder.join(&entry.name))
        .collect()
}

/// All pictures there are to go through, and the one that shows.
#[derive(Debug, Default, Clone)]
pub struct Row {
    files: Vec<PathBuf>,
    at: usize,
}

impl Row {
    pub fn new(files: Vec<PathBuf>) -> Row {
        Row { files, at: 0 }
    }

    pub fn now(&self) -> Option<&Path> {
        self.files.get(self.at).map(PathBuf::as_path)
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Counted from 1, for people.
    pub fn place(&self) -> usize {
        self.at + 1
    }

    /// The one after this, or before it. After the last comes the first.
    pub fn beside(&self, forward: bool) -> Option<&Path> {
        let count = self.files.len();
        if count < 2 {
            return None;
        }
        let step = if forward { 1 } else { count - 1 };
        self.files
            .get((self.at + step) % count)
            .map(PathBuf::as_path)
    }

    pub fn go(&mut self, forward: bool) {
        let count = self.files.len().max(1);
        self.at = (self.at + if forward { 1 } else { count - 1 }) % count;
    }

    /// To the first or the last.
    pub fn go_to_end(&mut self, last: bool) {
        self.at = if last {
            self.files.len().saturating_sub(1)
        } else {
            0
        };
    }

    /// Shows this one, which is among them now if it wasn't.
    pub fn go_to(&mut self, file: &Path) {
        self.at = self
            .files
            .iter()
            .position(|other| other == file)
            .unwrap_or_else(|| {
                self.files.insert(0, file.to_owned());
                0
            });
    }

    /// It is gone. The one after it shows, or the one before if it was the last.
    pub fn remove(&mut self, file: &Path) {
        let Some(gone) = self.files.iter().position(|other| other == file) else {
            return;
        };
        self.files.remove(gone);
        if gone < self.at || self.at >= self.files.len() {
            self.at = self.at.saturating_sub(1);
        }
    }

    /// What is in the folder now. The picture that shows stays, and if it is gone, the one that has its place.
    pub fn renew(&mut self, files: Vec<PathBuf>) {
        let now = self.now().map(Path::to_owned);
        self.files = files;
        let same = now.and_then(|now| self.files.iter().position(|other| *other == now));
        self.at = same.unwrap_or(self.at.min(self.files.len().saturating_sub(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(names: &[&str], at: usize) -> Row {
        Row {
            files: names.iter().map(PathBuf::from).collect(),
            at,
        }
    }

    fn name(file: Option<&Path>) -> &str {
        file.and_then(Path::to_str).unwrap_or("nothing")
    }

    #[test]
    fn after_the_last_comes_the_first_and_what_is_deleted_makes_room_for_the_next() {
        let mut three = row(&["a", "b", "c"], 2);
        assert_eq!(
            (name(three.beside(true)), name(three.beside(false))),
            ("a", "b")
        );
        three.go(true);
        three.remove(Path::new("a"));
        assert_eq!(name(three.now()), "b");
        three.go(true);
        three.remove(Path::new("c"));
        assert_eq!(name(three.now()), "b", "it was the last");
        assert_eq!(name(three.beside(true)), "nothing");
        three.remove(Path::new("b"));
        let beside = [true, false].map(|forward| three.beside(forward));
        assert!(three.now().is_none() && beside == [None, None]);
        three.go(false);
    }

    #[test]
    fn a_folder_that_changed_keeps_the_picture_that_shows() {
        let mut now = row(&["a", "b", "c"], 1);
        now.renew(["0", "a", "b"].map(PathBuf::from).to_vec());
        assert_eq!((name(now.now()), now.place()), ("b", 3));
        now.renew(["0", "a"].map(PathBuf::from).to_vec());
        assert_eq!(name(now.now()), "a");
        now.go_to(Path::new("elsewhere"));
        assert_eq!((name(now.now()), now.len()), ("elsewhere", 3));
    }

    #[test]
    fn they_come_in_the_order_of_explorer() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path();
        let album = home.join("Pictures/Summer");
        std::fs::create_dir_all(album.join("walk-3.jpg")).unwrap();
        for (name, long) in [
            ("walk-10.jpg", 1),
            ("walk-9.png", 3),
            ("raw.NEF", 2),
            ("notes.txt", 4),
            (".hidden.jpg", 5),
        ] {
            std::fs::write(album.join(name), vec![0; long]).unwrap();
        }
        let state = home.join("explorer.json");
        let names = || -> Vec<String> {
            let files = pictures_in(&album, home, &state);
            files
                .iter()
                .map(|file| file.file_name().unwrap().to_string_lossy().into())
                .collect()
        };
        assert_eq!(names(), ["raw.NEF", "walk-9.png", "walk-10.jpg"]);
        let saved = r#"{"app":{"folders":[{"folder":"~/Pictures/Summer","view":"details","sort":"size","backwards":true}]}}"#;
        std::fs::write(&state, saved).unwrap();
        assert_eq!(names(), ["walk-9.png", "raw.NEF", "walk-10.jpg"]);
    }
}
