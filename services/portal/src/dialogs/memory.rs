//! What dialogs remember: the folder that each app used last, and how the list is ordered.

use super::chooser::Before;
use super::uri;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The apps that asked longest ago are forgotten first.
const MOST_APPS: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Memory {
    folders: BTreeMap<String, Used>,
    #[serde(flatten)]
    look: Look,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Look {
    hidden: bool,
    sort: super::chooser::Sort,
    backwards: bool,
    shape: super::chooser::Shape,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Used {
    folder: String,
    /// Counts up with every use.
    turn: u64,
}

impl Memory {
    /// Below `DOMA_STATE`, or where Doma keeps its state. Not in `apps/`: the toolkit writes the windows of every app
    /// there, and one of two writers would take away what the other one wrote.
    pub fn place() -> Option<PathBuf> {
        let state = std::env::var_os("DOMA_STATE")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state/doma")))?;
        Some(Memory::below(&state))
    }

    fn below(state: &Path) -> PathBuf {
        state.join("dialogs.json")
    }

    /// A missing or broken file is an empty memory.
    pub fn load(file: &Path) -> Memory {
        std::fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let folder = file.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)?;
        let new = file.with_extension(format!("{}.new", std::process::id()));
        let mut to = std::fs::File::create(&new)?;
        to.write_all(&serde_json::to_vec(self)?)?;
        to.sync_all()?;
        std::fs::rename(&new, file)
    }

    pub fn before(&self, app: &str) -> Before {
        Before {
            folder: self
                .folders
                .get(app)
                .and_then(|used| uri::path(&used.folder)),
            hidden: self.look.hidden,
            sort: self.look.sort,
            backwards: self.look.backwards,
            shape: self.look.shape,
        }
    }

    /// `look` says how the list was shown at the end.
    pub fn used(&mut self, app: &str, folder: Option<&Path>, look: Before) {
        let turn = self
            .folders
            .values()
            .map(|used| used.turn)
            .max()
            .map_or(1, |last| last.saturating_add(1));
        // An app that nobody knows shares nothing with the next one that nobody knows.
        if let Some(folder) = folder.filter(|_| !app.is_empty() && app.len() <= 255) {
            self.folders.insert(
                app.into(),
                Used {
                    folder: uri::of(folder),
                    turn,
                },
            );
        }
        while self.folders.len() > MOST_APPS {
            let oldest = self
                .folders
                .iter()
                .min_by_key(|(_, used)| used.turn)
                .map(|(app, _)| app.clone());
            oldest.and_then(|app| self.folders.remove(&app));
        }
        self.look = Look {
            hidden: look.hidden,
            sort: look.sort,
            backwards: look.backwards,
            shape: look.shape,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::super::chooser::Sort;
    use super::*;

    fn how(hidden: bool, sort: Sort, backwards: bool) -> Before {
        Before {
            hidden,
            sort,
            backwards,
            ..Before::default()
        }
    }

    #[test]
    fn every_app_has_a_folder_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let file = Memory::below(dir.path());
        assert_eq!(Memory::load(&file), Memory::default());
        let mut memory = Memory::default();
        memory.used(
            "org.mozilla.firefox",
            Some(Path::new("/home/ana/Downloads")),
            how(true, Sort::Changed, true),
        );
        memory.used(
            "org.blender.Blender",
            Some(Path::new("/home/ana/Projects")),
            how(true, Sort::Changed, true),
        );
        memory.used("", Some(Path::new("/tmp")), how(true, Sort::Changed, true));
        memory.save(&file).unwrap();
        let memory = Memory::load(&file);
        let before = memory.before("org.mozilla.firefox");
        assert_eq!(before.folder, Some("/home/ana/Downloads".into()));
        assert_eq!(
            (before.hidden, before.sort, before.backwards),
            (true, Sort::Changed, true)
        );
        assert_eq!(memory.before("").folder, None);

        std::fs::write(&file, "{\"folders\": 3").unwrap();
        assert_eq!(Memory::load(&file), Memory::default());
    }

    #[test]
    fn nobody_else_writes_to_the_file() {
        // The toolkit has `apps/<app>.json` for the windows of each app, also for these dialogs.
        let file = Memory::below(Path::new("/state"));
        assert_eq!(file.parent(), Some(Path::new("/state")));
    }

    #[test]
    fn the_memory_does_not_grow_without_end() {
        let mut memory = Memory::default();
        for n in 0..250 {
            memory.used(
                &format!("app{n}"),
                Some(Path::new("/a")),
                Default::default(),
            );
        }
        assert_eq!(memory.folders.len(), MOST_APPS);
        assert!(
            memory.before("app249").folder.is_some() && memory.before("app100").folder.is_none()
        );
    }
}
