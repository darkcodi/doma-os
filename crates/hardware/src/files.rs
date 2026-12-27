//! Where facts about devices are: `/proc` and `/sys` have what the kernel knows, and `/run/udev/data` has what udev wrote down
//! when it found a device, such as its name in the list of all PCI and USB devices. Everybody may read them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// What udev knows about one device, such as `ID_MODEL_FROM_DATABASE`.
pub type Notes = BTreeMap<String, String>;

/// The files of a computer. Those of a test are in another folder than `/`. Paths are named without the first slash.
#[derive(Debug, Clone)]
pub struct Files {
    root: PathBuf,
}

impl Files {
    pub fn new(root: impl Into<PathBuf>) -> Files {
        Files { root: root.into() }
    }

    /// Those of this computer.
    pub fn here() -> Files {
        Files::new("/")
    }

    pub fn path(&self, path: impl AsRef<Path>) -> PathBuf {
        self.root.join(path)
    }

    pub fn has(&self, path: impl AsRef<Path>) -> bool {
        self.path(path).exists()
    }

    /// A text without the blanks around it.
    pub fn read(&self, path: impl AsRef<Path>) -> Option<String> {
        let text = fs::read(self.path(path)).ok()?;
        Some(String::from_utf8_lossy(&text).trim().to_string())
    }

    pub fn number(&self, path: impl AsRef<Path>) -> Option<u64> {
        self.read(path)?.parse().ok()
    }

    /// What is in a folder, by name. Nothing if there is no such folder.
    pub fn names(&self, folder: impl AsRef<Path>) -> Vec<String> {
        let entries = fs::read_dir(self.path(folder)).into_iter().flatten();
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    }

    /// Where a device really is, such as `…/pci0000:00/0000:00:02.0`. Empty if there is none.
    pub fn place(&self, device: impl AsRef<Path>) -> PathBuf {
        fs::canonicalize(self.path(device)).unwrap_or_default()
    }

    /// The notes with this ID: `+pci:0000:00:02.0`, `b8:0` for a disk by its numbers, `n2` for a network by its index.
    pub fn notes(&self, id: &str) -> Notes {
        let text = self.read(Path::new("run/udev/data").join(id));
        let text = text.unwrap_or_default();
        text.lines()
            .filter_map(|line| line.strip_prefix("E:")?.split_once('='))
            .map(|(key, value)| (key.into(), value.trim().into()))
            .collect()
    }

    /// The notes about the device that this folder in `sys` is, or leads to.
    pub fn notes_about(&self, device: impl AsRef<Path>) -> Notes {
        let place = self.place(device);
        let kind = fs::read_link(place.join("subsystem")).unwrap_or_default();
        match (last(&kind), last(&place)) {
            ("", _) | (_, "") => Notes::new(),
            (kind, name) => self.notes(&format!("+{kind}:{name}")),
        }
    }
}

/// The last part of a path, which names the device.
pub fn last(path: &Path) -> &str {
    let name = path.file_name().and_then(|name| name.to_str());
    name.unwrap_or_default()
}
