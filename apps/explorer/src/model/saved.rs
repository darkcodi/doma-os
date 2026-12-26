//! What Explorer remembers from one start to the next, and what each folder looks like.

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
    /// Empty folders that go with the next restart, where kept folders were before they moved.
    pub leftovers: Vec<String>,
    /// What was being copied or moved. If Explorer finds something here at its start, it was cut off.
    pub works: Vec<SavedWork>,
}

/// A transfer that is going on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SavedWork {
    pub kind: WorkKind,
    pub names: Vec<String>,
    /// The folder it goes to. Empty for the Trash.
    pub into: String,
    /// The half copy it was at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unfinished: Option<String>,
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

impl Explorer {
    /// What has to survive a restart of Explorer. `boot` names the boot, because some of it is over with the next one.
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
            works: self
                .works
                .values()
                .map(|work| SavedWork {
                    kind: work.kind,
                    names: work.names.clone(),
                    into: match work.kind {
                        WorkKind::Trash => String::new(),
                        WorkKind::Copy | WorkKind::Move => self.home.key(&work.into),
                    },
                    unfinished: work
                        .progress
                        .unfinished
                        .as_ref()
                        .map(|path| self.home.key(path)),
                })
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
        for work in saved.works {
            self.was_cut_off(&work);
        }
        self.raise = None;
    }

    /// Explorer ended in the middle of something. Half a file isn't worth its room, and nobody should take the rest for all.
    fn was_cut_off(&mut self, work: &SavedWork) {
        let long = |path: &str| {
            Some(path)
                .filter(|path| !path.is_empty())
                .and_then(|path| self.home.long(path))
        };
        let (into, unfinished) = (long(&work.into), work.unfinished.as_deref().and_then(long));
        let those = crate::words::those(&work.names);
        let place = match &into {
            Some(into) => self.home.whereabouts(into),
            None => "the Trash".into(),
        };
        let (does, done) = match work.kind {
            WorkKind::Copy => ("Copy", "copied"),
            WorkKind::Move | WorkKind::Trash => ("Move", "moved"),
        };
        let text = match work.names.as_slice() {
            [one] => format!("{one} wasn't {done} to {place}."),
            _ => format!("Not everything was {done} to {place}."),
        };
        let rest = match work.kind {
            WorkKind::Copy => "The originals are as they were. Copy what is missing once more.",
            WorkKind::Move | WorkKind::Trash => {
                "What isn't there yet is still where it was. Move it once more."
            }
        };
        self.ask(Ask::CleanUp { into, unfinished });
        self.alert(
            None,
            Alert::note(
                format!("{does} {those}"),
                text,
                format!("Explorer ended before that was done. No file is lost. {rest}"),
            ),
        );
    }
}

impl Saved {
    /// Drops what was only true until the last restart.
    pub fn in_boot(mut self, boot: &str) -> Self {
        if self.boot != boot {
            self.leftovers.clear();
        }
        self
    }
}
