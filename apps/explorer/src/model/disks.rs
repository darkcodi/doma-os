//! My Computer: the disks and drives, and how full each of them is.
//!
//! The numbers come from the kernel when a window opens, when somebody comes back to it and when something changes. Nothing asks
//! again by itself.

use super::*;

/// How much there is room for, and how much of that is free, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fullness {
    pub all: u64,
    pub free: u64,
}

impl Fullness {
    pub fn used(self) -> u64 {
        self.all.saturating_sub(self.free)
    }
}

#[derive(Debug)]
pub(super) struct Disks {
    /// The one with Doma on it. `None` in a Doma that runs from a drive, because its `/` is in memory.
    pub local: Option<Drive>,
    /// Whether somebody has looked what it is.
    looked: bool,
    /// By where they are mounted.
    full: BTreeMap<PathBuf, Fullness>,
    /// Those that were asked and haven't answered. A drive that never does isn't asked twice.
    asked: BTreeSet<PathBuf>,
}

impl Default for Disks {
    fn default() -> Self {
        Disks {
            local: Some(Drive::local(String::new(), String::new())),
            looked: false,
            full: BTreeMap::new(),
            asked: BTreeSet::new(),
        }
    }
}

impl Explorer {
    /// What is in My Computer: the disk with Doma on it, and then every other one.
    pub fn disks(&self) -> impl Iterator<Item = &Drive> {
        self.disks.local.iter().chain(&self.drives)
    }

    pub fn disk(&self, id: &str) -> Option<&Drive> {
        self.disks().find(|drive| drive.id == id)
    }

    /// The disk that begins at this folder.
    pub(super) fn disk_mounted_at(&self, folder: &Path) -> Option<&Drive> {
        self.disks()
            .find(|drive| drive.mounted.as_deref() == Some(folder))
    }

    /// Where it is in My Computer and in the tree of folders.
    fn node_of(drive: &Drive) -> Node {
        match &drive.mounted {
            Some(folder) => Node::Place(Place::Folder(folder.clone())),
            None => Node::Drive(drive.id.clone()),
        }
    }

    pub fn in_computer(&self) -> Vec<Node> {
        self.disks().map(Self::node_of).collect()
    }

    /// The disk that is selected in a window that shows My Computer.
    pub fn chosen_disk(&self, key: &str) -> Option<&Drive> {
        match &self.window(key)?.what {
            Show::Computer(rows) => self.disks().nth(*rows.first()?),
            _ => None,
        }
    }

    /// The names of the others that are parts of the same disk.
    pub fn sharing(&self, drive: &Drive) -> Vec<String> {
        let beside = |other: &&Drive| {
            !drive.whole.is_empty() && other.whole == drive.whole && other.id != drive.id
        };
        self.disks().filter(beside).map(Drive::title).collect()
    }

    /// `None` until somebody has asked, and for one that nobody has opened.
    pub fn fullness(&self, drive: &Drive) -> Option<Fullness> {
        self.disks.full.get(drive.mounted.as_ref()?).copied()
    }

    /// Bytes that are free where a window is, or on the disk that is selected in it.
    pub fn free_at(&self, key: &str) -> Option<u64> {
        match self.place(key)? {
            Place::Computer => Some(self.fullness(self.chosen_disk(key)?)?.free),
            _ => self.frame(key).free,
        }
    }

    /// Asks how full the disks are, for a window that shows My Computer.
    pub(super) fn look_at_disks(&mut self) {
        self.look_for_local_disk();
        for place in self.open_disks() {
            if self.disks.asked.insert(place.clone()) {
                self.ask(Ask::Full(place));
            }
        }
    }

    pub(super) fn look_for_local_disk(&mut self) {
        if !std::mem::replace(&mut self.disks.looked, true) {
            self.ask(Ask::LocalDisk);
        }
    }

    /// Where the disks are whose files can be seen.
    pub(super) fn open_disks(&self) -> Vec<PathBuf> {
        self.disks()
            .filter_map(|drive| drive.mounted.clone())
            .collect()
    }

    /// Somebody comes back to a window.
    pub fn is_back(&mut self, key: &str) {
        if self.place(key) == Some(Place::Computer) {
            self.look_at_disks();
        }
    }

    /// Another disk is there, or one is gone. Whoever has selected one still has the same one selected, wherever it stands now:
    /// what they click next may eject it.
    pub(super) fn change_disks(&mut self, change: impl FnOnce(&mut Self)) {
        let ids =
            |files: &Self| -> Vec<String> { files.disks().map(|disk| disk.id.clone()).collect() };
        let before = ids(self);
        change(self);
        let now = ids(self);
        for window in &mut self.windows {
            if let Show::Computer(rows) = &mut window.what {
                let chosen = rows.iter().filter_map(|row| before.get(*row));
                *rows = chosen
                    .filter_map(|id| now.iter().position(|other| other == id))
                    .collect();
            }
        }
    }

    /// Something was written, erased, plugged in or taken out.
    pub(super) fn disks_changed(&mut self) {
        let there = self.open_disks();
        self.disks.full.retain(|place, _| there.contains(place));
        // Another drive can be at the same place later, and that one may answer.
        self.disks.asked.retain(|place| there.contains(place));
        let shows = |window: &Window| matches!(window.what, Show::Computer(_));
        if self.windows.iter().any(shows) {
            self.look_at_disks();
        }
    }

    pub(super) fn has_fullness(&mut self, place: PathBuf, full: Option<Fullness>) {
        self.disks.asked.remove(&place);
        match full {
            Some(full) => self.disks.full.insert(place, full),
            None => self.disks.full.remove(&place),
        };
    }

    /// What to say in a folder that belongs to the system. Explorer puts no clock on anything there, but most of it is made
    /// anew at each start (docs/ARCHITECTURE.md, "What survives a restart"). `None` in Home and on other drives.
    pub fn about_system(&self, folder: &Path) -> Option<[&'static str; 2]> {
        if self.home.has(folder) || self.drive_at(folder).is_some() {
            return None;
        }
        let at = |places: &[&str]| places.iter().any(|place| folder.starts_with(place));
        let first = match folder.parent() {
            None => {
                "These folders belong to the system. Doma makes most of them anew at each start."
            }
            // What is there stays, or is no file at all.
            _ if at(&[
                "/nix",
                "/persistent",
                "/boot",
                "/home",
                "/dev",
                "/proc",
                "/sys",
                "/run",
            ]) =>
            {
                "This folder belongs to the system."
            }
            _ => {
                "This folder belongs to the system. What you save here is erased at the next restart."
            }
        };
        Some([first, "Your own files are in Home."])
    }

    // How My Computer looks.

    /// The ways to show it, also behind the last tool.
    pub fn disk_views(&self) -> Vec<Item> {
        let details = self.habits().disks_as_details;
        vec![
            Item::new("explorer.view.tiles", "Tiles", "").dot(!details),
            Item::new("explorer.view.details", "Details", "").dot(details),
        ]
    }

    /// The menu on a disk, or beside them if none is selected.
    pub(super) fn disk_menu(&self, key: &str) -> Vec<Item> {
        let properties = Item::new("explorer.properties", "Properties", "");
        let Some(drive) = self.chosen_disk(key) else {
            let view = Item {
                inside: self.disk_views(),
                ..Item::new("explorer.view", "View", "")
            };
            let refresh = Item::new("explorer.try-again", "Refresh", "");
            return vec![view, refresh, Item::line(), properties];
        };
        let mut items = vec![
            Item::new("explorer.open", "Open", "").bold(),
            Item::new("explorer.open-in-new-window", "Open in new window", "")
                .only_if(drive.mounted.is_some()),
        ];
        if !drive.is_built_in() && drive.mounted.is_some() {
            let id = format!("explorer.eject.{}", drive.id);
            items.extend([Item::line(), Item::new(id, "Eject", "")]);
        }
        items.extend([Item::line(), properties]);
        items
    }

    pub(super) fn click_computer(&mut self, key: &str, id: &str) {
        let chosen = self.chosen_disk(key).map(Self::node_of);
        match (id, chosen) {
            ("explorer.open", Some(node)) => self.go_to_node(key, &node),
            ("explorer.properties" | "explorer.pane.properties", chosen) => {
                let node = chosen.unwrap_or(Node::Place(Place::Computer));
                self.show_properties_of_node(Some(key), &node);
            }
            ("explorer.view.tiles", _) => self.habits_mut().disks_as_details = false,
            ("explorer.view.details", _) => self.habits_mut().disks_as_details = true,
            ("explorer.try-again", _) => self.look_at_disks(),
            ("explorer.control-panel", _) => self.ask(Ask::Settings(String::new())),
            _ => match id.strip_prefix("explorer.pane.eject.") {
                Some(drive) => self.eject(drive),
                None => {
                    self.click_frame(key, id);
                }
            },
        }
    }
}
