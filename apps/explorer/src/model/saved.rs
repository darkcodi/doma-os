//! What Explorer remembers from one start to the next, and what each folder looks like.

use super::*;
use serde::{Deserialize, Serialize};

/// Written by this version, and read by older and newer ones. So every field can be missing, and unknown ones are skipped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    /// The windows that were open, by key.
    pub open: Vec<SavedWindow>,
    /// Which boot `leftovers` and `open` are about.
    pub boot: String,
    /// Which sign-in the windows belong to. Older versions only saved the boot.
    pub session: Option<String>,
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
    /// Where it is: `~/Projects`, `:trash`.
    pub key: String,
    /// What the compositor knows it by, if that is something else: where it was opened. So it comes back to its place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// The places behind it and ahead of it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub back: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub forward: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<String>,
    /// The name somebody was typing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renaming: Option<(String, String)>,
}

/// The profile has the owner's choices, independently of any open windows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Preferences {
    pub(super) habits: Habits,
    pub(super) folders: BTreeMap<String, Look>,
}

impl Preferences {
    /// The order and visibility that Picture Viewer follows. It has no use for icon positions.
    pub fn order_of(&self, home: &Home, folder: &Path) -> Look {
        let mut order = Look::default();
        if let Some(look) = self.folders.get(&home.key(folder)) {
            order.hidden = look.hidden;
            order.sort = look.sort;
            order.backwards = look.backwards;
        }
        order
    }

    /// A sparse entry for Pictures can choose an order without changing its thumbnails.
    pub fn read(value: &serde_json::Value) -> Self {
        let mut choices = Self::deserialize(value).unwrap_or_default();
        for (key, look) in &mut choices.folders {
            if Path::new(key).starts_with("~/Pictures")
                && value["folders"][key].get("view").is_none()
            {
                look.view = View::Thumbnails;
            }
        }
        choices
    }

    /// A folder has another path now, and so have the folders in it.
    pub(super) fn moved(&mut self, from: &str, to: &str) -> bool {
        let keys: Vec<_> = self
            .folders
            .range(from.to_owned()..)
            .map(|(name, _)| name)
            .take_while(|name| name.starts_with(from))
            .filter(|name| Path::new(name).starts_with(from))
            .cloned()
            .collect();
        for key in &keys {
            if let Some(look) = self.folders.remove(key) {
                self.folders
                    .insert(format!("{to}{}", &key[from.len()..]), look);
            }
        }
        !keys.is_empty()
    }
}

impl Explorer {
    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// Only a change to a choice needs another copy of the folder map.
    pub(crate) fn take_preferences_changed(&mut self) -> bool {
        std::mem::take(&mut self.preferences_changed)
    }

    /// Keep the windows, navigation, searches and work in progress where they are.
    pub fn set_preferences(&mut self, choices: Preferences) {
        if self.preferences == choices {
            return;
        }
        self.preferences = choices;
        let tree = self.habits().tree;
        let mut branches = Vec::new();
        for (key, frame) in &mut self.frames {
            if key != DESK && frame.tree != tree {
                frame.tree = tree;
                branches.push(key.clone());
            }
        }
        for key in branches {
            self.look_into_branches(&key);
        }
        let mut hidden = BTreeSet::new();
        for window in &mut self.windows {
            let Show::Folder(folder) = &mut window.what else {
                continue;
            };
            let key = Self::look_key(&self.home, &window.key, &folder.path);
            let look = self
                .preferences
                .folders
                .get(&key)
                .cloned()
                .unwrap_or_else(|| Look::first(&self.home, &folder.path));
            if look != folder.look {
                if look.hidden != folder.look.hidden {
                    hidden.insert(folder.path.clone());
                }
                folder.look = look;
                folder.arrange(self.rules.as_ref(), &self.home);
            }
        }
        for path in hidden {
            self.count(&path);
            self.read_those(|folder| folder.path == path && folder.finding.is_some());
        }
    }

    /// What has to survive a restart of Explorer. `boot` names the boot, because some of it is over with the next one.
    pub fn save(&self, boot: &str) -> Saved {
        let open = self.windows.iter().filter(|window| window.key != DESK);
        let open = open.filter_map(|window| {
            let frame = self.frame(&window.key);
            let keys = |steps: &[Step]| {
                let steps = steps.iter().map(|step| self.key_of_place(&step.place));
                steps.collect()
            };
            let selected = match &window.what {
                Show::Folder(folder) => folder.selected.iter().collect(),
                _ => Vec::new(),
            };
            let key = self.key_of_place(&window.place()?);
            let own = key.trim_start_matches(':') != window.key;
            Some(SavedWindow {
                key,
                window: own.then(|| window.key.clone()),
                back: keys(&frame.back),
                forward: keys(&frame.forward),
                selected: selected
                    .into_iter()
                    .filter_map(|name| name.to_str().map(String::from))
                    .collect(),
                // Of several, nobody would remember which ones they were.
                renaming: frame.renaming.as_ref().and_then(|rename| {
                    rename.others.is_empty().then_some(())?;
                    let old = rename.path.file_name()?.to_str()?.to_owned();
                    Some((old, rename.name.clone()))
                }),
            })
        });
        Saved {
            open: open.collect(),
            boot: boot.into(),
            session: None,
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
                        WorkKind::Trash | WorkKind::Erase => String::new(),
                        WorkKind::Send => work.device.name.clone(),
                        WorkKind::Copy
                        | WorkKind::Move
                        | WorkKind::Extract
                        | WorkKind::Compress => self.home.key(&work.into),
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
        self.leftovers = saved
            .leftovers
            .iter()
            .filter_map(|path| self.home.long(path))
            .collect();
        for window in saved.open {
            let Some(place) = self.place_named(&window.key) else {
                continue;
            };
            match &window.window {
                Some(key) => self.new_window_as(key, place, None),
                None => self.new_window(place, None),
            }
            let Some(key) = self.windows.last().map(|window| window.key.clone()) else {
                continue;
            };
            let steps = |keys: &[String]| -> Vec<Step> {
                let places = keys.iter().filter_map(|key| self.place_named(key));
                places
                    .map(|place| Step {
                        place,
                        selected: Vec::new(),
                    })
                    .collect()
            };
            let (back, forward) = (steps(&window.back), steps(&window.forward));
            let frame = self.frame_mut(&key);
            (frame.back, frame.forward) = (back, forward);
            if let Some(folder) = self.folder_mut(&key) {
                folder.select_next = window.selected.iter().map(OsString::from).collect();
                let path = folder.path.clone();
                self.frame_mut(&key).renaming = window.renaming.map(|(old, name)| Rename {
                    path: path.join(old),
                    others: Vec::new(),
                    name,
                    busy: false,
                });
            }
            self.look_into_branches(&key);
        }
        for work in saved.works {
            self.was_cut_off(&work);
        }
        self.raise = None;
    }

    /// Explorer ended in the middle of something. Half a file isn't worth its room, and nobody should take the rest for all.
    fn was_cut_off(&mut self, work: &SavedWork) {
        if work.kind == WorkKind::Erase {
            // Whoever looks sees what is still there, and that can be erased once more.
            return;
        }
        if work.kind == WorkKind::Send {
            return self.sending_was_cut_off(&work.names, &work.into);
        }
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
            WorkKind::Extract => ("Extract", "extracted"),
            WorkKind::Compress => ("Compress", "compressed"),
            _ => ("Move", "moved"),
        };
        let makes = matches!(work.kind, WorkKind::Extract | WorkKind::Compress);
        let text = match work.names.as_slice() {
            [one] if makes => format!("{one} wasn't {done}."),
            _ if makes => format!("The {} items weren't {done}.", work.names.len()),
            [one] => format!("{one} wasn't {done} to {place}."),
            _ => format!("Not everything was {done} to {place}."),
        };
        let rest = match work.kind {
            WorkKind::Copy => "The originals are as they were. Copy what is missing once more.",
            WorkKind::Extract => "The archive is as it was. Extract it once more.",
            WorkKind::Compress => "The originals are as they were. Compress them once more.",
            _ => "What isn't there yet is still where it was. Move it once more.",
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
    pub fn in_session(mut self, boot: &str, session: Option<&str>) -> Self {
        if boot.is_empty() || self.boot != boot {
            self.open.clear();
            self.leftovers.clear();
        } else if self.session.is_some() && self.session.as_deref() != session {
            self.open.clear();
        }
        self
    }
}
