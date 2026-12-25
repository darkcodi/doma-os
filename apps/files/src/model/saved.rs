//! What Files remembers from one start to the next, and what each folder looks like.

use super::*;
use serde::{Deserialize, Serialize};

/// Folders whose look is remembered. The ones that weren't open for the longest time are forgotten first.
const MOST: usize = 1000;

/// Written by this version, and read by older and newer ones. So every field can be missing, and unknown ones are skipped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    /// The windows that were open, by key.
    pub open: Vec<SavedWindow>,
    /// The folder that was open last comes last.
    pub folders: Vec<SavedLook>,
    /// Which boot `leftovers` is about.
    pub boot: String,
    /// Empty folders that go with the next reboot, where kept folders were before they moved.
    pub leftovers: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SavedWindow {
    pub key: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<String>,
    /// The name somebody was typing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renaming: Option<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SavedLook {
    pub folder: String,
    #[serde(flatten)]
    pub look: Look,
}

/// How each folder is shown.
#[derive(Debug, Default)]
pub(super) struct Looks(Vec<SavedLook>);

impl Looks {
    pub fn of(&self, folder: &str) -> Look {
        let known = self.0.iter().find(|saved| saved.folder == folder);
        known.map(|saved| saved.look.clone()).unwrap_or_default()
    }

    pub fn keep(&mut self, folder: &str, look: &Look) {
        self.0.retain(|saved| saved.folder != folder);
        // Nothing special needs no place on the disk.
        if *look != Look::default() {
            if self.0.len() >= MOST {
                self.0.remove(0);
            }
            self.0.push(SavedLook {
                folder: folder.into(),
                look: look.clone(),
            });
        }
    }

    /// A folder has another path now, and so have the folders in it.
    pub fn moved(&mut self, from: &str, to: &str) {
        for saved in &mut self.0 {
            let rest = saved.folder.strip_prefix(from).map(String::from);
            if let Some(rest) = rest.filter(|rest| rest.is_empty() || rest.starts_with('/')) {
                saved.folder = format!("{to}{rest}");
            }
        }
    }
}

impl Files {
    /// What has to survive a restart of Files. `boot` names the boot, because some of it is over with the next one.
    pub fn save(&self, boot: &str) -> Saved {
        let open = self.windows.iter().filter_map(|window| match &window.what {
            Show::Folder(_) if window.key == DESK => None,
            Show::Folder(folder) => {
                let renaming = self.windows.iter().find_map(|child| match &child.what {
                    Show::Rename(rename) if rename.path.parent() == Some(&*folder.path) => Some((
                        rename.path.file_name()?.to_str()?.to_owned(),
                        rename.name.clone(),
                    )),
                    _ => None,
                });
                Some(SavedWindow {
                    key: self.home.key(&folder.path),
                    selected: folder
                        .selected
                        .iter()
                        .filter_map(|name| name.to_str().map(String::from))
                        .collect(),
                    renaming,
                })
            }
            Show::Trash(_) | Show::Cleared(_) => Some(SavedWindow {
                key: format!(":{}", window.key),
                ..SavedWindow::default()
            }),
            _ => None,
        });
        Saved {
            open: open.collect(),
            folders: self.looks.0.clone(),
            boot: boot.into(),
            leftovers: self
                .leftovers
                .iter()
                .map(|path| self.home.key(path))
                .collect(),
        }
    }

    pub(super) fn restore(&mut self, saved: Saved) {
        self.looks = Looks(saved.folders);
        self.leftovers = saved
            .leftovers
            .iter()
            .filter_map(|path| self.home.long(path))
            .collect();
        for window in saved.open {
            match window.key.as_str() {
                ":trash" => self.show_trash(),
                ":cleared" => self.show_cleared(),
                key => {
                    let Some(path) = self.home.long(key) else {
                        continue;
                    };
                    self.open_folder(&path);
                    for folder in self.folders_mut().filter(|folder| folder.path == path) {
                        folder.select_next = window.selected.iter().map(OsString::from).collect();
                    }
                    if let Some((old, name)) = window.renaming {
                        self.windows.push(Window {
                            key: "rename".into(),
                            parent: Some(key.to_owned()),
                            what: Show::Rename(Rename {
                                path: path.join(old),
                                name,
                                busy: false,
                            }),
                        });
                    }
                }
            }
        }
        self.raise = None;
    }
}

impl Saved {
    /// Drops what was only true until the last reboot.
    pub fn in_boot(mut self, boot: &str) -> Self {
        if self.boot != boot {
            self.leftovers.clear();
        }
        self
    }
}
