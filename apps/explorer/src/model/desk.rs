//! The desktop: the wallpaper, and what lies on it.
//!
//! It is the window of `~/Desktop` without a frame, so everything that works in a folder works on it as well. A few things
//! are always there and aren't files: Doma's own disk, the home folder, drives and the Trash.

use super::*;

/// The key of the desktop among the windows.
pub const DESK: &str = "desktop";

/// Something on the desktop that isn't in `~/Desktop`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Thing {
    /// **My Computer**, with everything that is in it.
    Doma,
    Home,
    /// `~/Projects`, if there is one.
    Projects,
    Drive(String),
    /// Installs Doma, while it runs from a drive or from memory.
    Installer,
    Trash,
}

/// How it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixed {
    pub name: String,
    pub icon: String,
    pub thing: Thing,
}

impl Fixed {
    /// Tells it apart from every file: no file has a `/` in its name.
    pub fn key(&self) -> String {
        match &self.thing {
            Thing::Drive(id) => format!("/drive/{id}"),
            // Where somebody has put it is saved below the name that it had first.
            Thing::Doma => "/Doma".into(),
            _ => format!("/{}", self.name),
        }
    }
}

/// What only matters on the desktop.
#[derive(Debug, Clone, Default)]
pub(super) struct Desk {
    /// Keys of what is selected and no file.
    chosen: BTreeSet<String>,
    projects: bool,
    installer: bool,
}

impl Explorer {
    /// Shows the desktop behind all windows, and opens whatever belongs to it.
    pub fn show_desk(&mut self) {
        if self.window(DESK).is_some() {
            return;
        }
        let path = self.home.path().join("Desktop");
        let turn = self.turn();
        let key = Self::look_key(&self.home, DESK, &path);
        let look = self
            .preferences
            .folders
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let folder = Folder::new(path.clone(), look, turn, self.rules.as_ref(), &self.home);
        let desk = Window {
            key: DESK.into(),
            parent: None,
            what: Show::Folder(Box::new(folder)),
        };
        self.windows.insert(0, desk);
        self.ask(Ask::Read { folder: path, turn });
        self.ask(Ask::Desk);
        self.ask(Ask::Trash);
    }

    /// The picture behind everything. `None` until the profile has been read, or if it can't be.
    pub fn wallpaper(&self) -> Option<&doma_profile::Wallpaper> {
        self.wallpaper.as_ref()
    }

    /// What is always on the desktop, in its order. The Trash is the last.
    pub fn fixed(&self) -> Vec<Fixed> {
        let one = |name: &str, icon: &str, thing| Fixed {
            name: name.into(),
            icon: icon.into(),
            thing,
        };
        let mut all = vec![
            one(COMPUTER, "computer", Thing::Doma),
            one("Home", "home", Thing::Home),
        ];
        if self.desk.installer {
            all.push(one("Install Doma", "installer", Thing::Installer));
        }
        if self.desk.projects {
            all.push(one("Projects", "projects", Thing::Projects));
        }
        // What is built in is in My Computer.
        for drive in self.drives.iter().filter(|drive| !drive.is_built_in()) {
            all.push(Fixed {
                name: drive.title(),
                icon: drive.icon.into(),
                thing: Thing::Drive(drive.id.clone()),
            });
        }
        let trash = if self.has_trash() {
            "trash-full"
        } else {
            "trash"
        };
        all.push(one("Trash", trash, Thing::Trash));
        all
    }

    /// Where something that is dropped on it goes, if it is a folder.
    pub fn folder_of(&self, thing: &Thing) -> Option<PathBuf> {
        match thing {
            Thing::Home => Some(self.home.path().to_owned()),
            Thing::Projects => Some(self.home.path().join("Projects")),
            Thing::Drive(id) => self
                .drives
                .iter()
                .find(|drive| drive.id == *id)
                .and_then(|drive| drive.mounted.clone()),
            Thing::Doma | Thing::Installer | Thing::Trash => None,
        }
    }

    pub fn is_fixed_chosen(&self, key: &str) -> bool {
        self.desk.chosen.contains(key)
    }

    /// Whether one of the icons is selected that are no files.
    pub(super) fn has_fixed_chosen(&self) -> bool {
        !self.desk.chosen.is_empty()
    }

    /// Takes the names of what is no file out of `names`, and selects it.
    pub(super) fn select_fixed(&mut self, names: Vec<OsString>) -> Vec<OsString> {
        let is_fixed = |name: &OsString| name.to_str().is_some_and(|name| name.starts_with('/'));
        let (fixed, files): (Vec<_>, Vec<_>) = names.into_iter().partition(is_fixed);
        self.desk.chosen = fixed
            .into_iter()
            .filter_map(|name| name.into_string().ok())
            .collect();
        files
    }

    fn fixed_chosen(&self) -> Vec<Fixed> {
        let mut all = self.fixed();
        all.retain(|fixed| self.desk.chosen.contains(&fixed.key()));
        all
    }

    fn open_thing(&mut self, thing: &Thing) {
        match thing {
            Thing::Doma => self.open_place(Place::Computer),
            Thing::Installer => self.ask(Ask::Installer),
            Thing::Trash => self.show_trash(),
            Thing::Drive(id) => self.open_drive(id),
            Thing::Home | Thing::Projects => {
                if let Some(folder) = self.folder_of(thing) {
                    self.open_folder(&folder);
                }
            }
        }
    }

    /// Opens what is selected and no file.
    pub(super) fn open_fixed(&mut self) {
        for fixed in self.fixed_chosen() {
            self.open_thing(&fixed.thing);
        }
    }

    /// Something in a menu of the desktop, or a key. False if it is the same as in any folder.
    pub(super) fn click_desk(&mut self, id: &str) -> bool {
        match id {
            "desktop.eject" => {
                for fixed in self.fixed_chosen() {
                    if let Thing::Drive(id) = &fixed.thing {
                        self.eject(id);
                    }
                }
            }
            "desktop.empty-trash" => self.empty_trash(),
            "desktop.wallpaper" => self.ask(Ask::Settings("appearance".into())),
            "desktop.displays" => self.ask(Ask::Settings("displays".into())),
            "explorer.properties" if !self.desk.chosen.is_empty() => {
                for fixed in self.fixed_chosen() {
                    self.show_properties_of_fixed(&fixed.thing);
                }
            }
            // It has no frame to close, and nothing is above it.
            "explorer.close" | "explorer.up" | "explorer.view.list" => {}
            id => {
                let Some(by) = id.strip_prefix("desktop.arrange.") else {
                    return false;
                };
                let sort = match by {
                    "size" => Sort::Size,
                    "type" => Sort::Type,
                    "changed" => Sort::Changed,
                    _ => Sort::Name,
                };
                self.relook(DESK, |look| {
                    look.places.clear();
                    look.sort = sort;
                    // The newest and the largest are what one looks for.
                    look.backwards = matches!(sort, Sort::Size | Sort::Changed);
                });
            }
        }
        true
    }

    fn show_properties_of_fixed(&mut self, thing: &Thing) {
        match thing {
            Thing::Doma => self.ask(Ask::About),
            Thing::Installer => self.ask(Ask::Settings("storage".into())),
            Thing::Trash => self.show_properties_of_trash(None),
            Thing::Drive(id) => self.show_properties_of_drive(None, id),
            Thing::Home | Thing::Projects => {
                if let Some(path) = self.folder_of(thing) {
                    self.show_properties_of(None, vec![One::folder(path)]);
                }
            }
        }
    }

    /// The menu on what is selected on the desktop, or on the wallpaper if nothing is.
    pub fn desk_menu(&self) -> Vec<Item> {
        let Some(folder) = self.folder(DESK) else {
            return Vec::new();
        };
        let fixed = self.fixed_chosen();
        if !fixed.is_empty() {
            let mut items = vec![Item::new("explorer.open", "Open", "").bold()];
            if let [one] = fixed.as_slice() {
                match &one.thing {
                    Thing::Drive(_) if self.folder_of(&one.thing).is_some() => {
                        items.push(Item::new("desktop.eject", "Eject", ""));
                    }
                    Thing::Trash => items.push(
                        Item::new("desktop.empty-trash", "Empty the Trash", "")
                            .only_if(self.has_trash()),
                    ),
                    _ => {}
                }
                if one.thing != Thing::Installer {
                    items.push(Item::line());
                    items.push(Item::new("explorer.properties", "Properties", ""));
                }
            }
            return items;
        }
        if !folder.chosen().is_empty() {
            return self.context_menu(DESK, folder);
        }
        let by = |id: &str, text| Item::new(format!("desktop.arrange.{id}"), text, "");
        vec![
            Item {
                inside: vec![
                    by("name", "By name"),
                    by("size", "By size"),
                    by("type", "By type"),
                    by("changed", "By date"),
                ],
                ..Item::new("desktop.arrange", "Arrange icons", "")
            },
            Item::line(),
            Item::new("explorer.paste", "Paste", "").only_if(self.can_paste()),
            self.undo_item(""),
            Item::line(),
            Item::new("explorer.new-folder", "New folder", ""),
            Item::new("explorer.new-file", "New text file", ""),
            Item::new("explorer.open-in-terminal", "Open in Terminal", ""),
            Item::line(),
            Item::new("desktop.wallpaper", "Change the wallpaper…", ""),
            Item::new("desktop.displays", "Displays…", ""),
        ]
    }

    pub(super) fn has_seen_desk(&mut self, desktop: bool, projects: bool, installer: bool) {
        self.desk.projects = projects;
        self.desk.installer = installer;
        let missing = self
            .folder(DESK)
            .filter(|folder| matches!(folder.reading, Reading::Failed(_)))
            .map(|folder| folder.path.clone());
        if let Some(path) = missing.filter(|_| desktop) {
            self.read_again(&path);
        }
    }

    /// What has to be watched for the desktop besides `~/Desktop`: folders that come and go, and the Trash.
    pub(super) fn watched_for_desk(&self) -> Vec<PathBuf> {
        if self.window(DESK).is_none() {
            return Vec::new();
        }
        let home = self.home.path();
        vec![home.to_owned(), home.join(".local/share/Trash/files")]
    }

    /// The name under which the look of a window's folder is remembered. The desktop isn't the window of `~/Desktop`.
    pub(super) fn look_key(home: &Home, key: &str, path: &Path) -> String {
        match key {
            DESK => format!(":{DESK}"),
            _ => home.key(path),
        }
    }
}
