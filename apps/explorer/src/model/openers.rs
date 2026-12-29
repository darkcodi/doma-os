//! **Open with**: the apps for what is selected, and the small window to choose another one, once or for always.

use super::*;
use crate::words;
use doma_profile::{Change, Computers};
pub use doma_taskbar::model::apps::Icon as AppIcon;

/// Nobody opens more files than this with one click.
const MOST: usize = 200;
const KEY: &str = "open-with";

/// An app that can open files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opener {
    /// The name of its desktop file without the ending.
    pub id: String,
    pub name: String,
    pub icon: AppIcon,
}

/// The apps for some files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Openers {
    /// The MIME type that all of these files have.
    pub kind: Option<String>,
    /// The ID of the app that a double-click opens them with.
    pub usual: Option<String>,
    /// All that say they can, the usual one first.
    pub can: Vec<Opener>,
    /// Every other app that takes files, by name.
    pub others: Vec<Opener>,
}

/// What is known about the files of a window.
#[derive(Debug, Default)]
pub(super) struct Asked {
    files: Vec<PathBuf>,
    /// The number of the last question.
    turn: u64,
    found: Option<Openers>,
}

/// The question which app it should be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWith {
    pub files: Vec<PathBuf>,
    pub kind: Option<String>,
    /// Those that say they can come first.
    pub apps: Vec<Opener>,
    pub chosen: Option<usize>,
    pub always: bool,
    /// It is only about the choice for always, and opens nothing.
    pub only_change: bool,
}

impl OpenWith {
    /// `notes.txt`, or `3 items`.
    pub fn those(&self) -> String {
        let names: Vec<String> = self.files.iter().map(|file| name_of(file)).collect();
        words::those(&names)
    }

    /// Whether a choice can count for always: only for one kind of file.
    pub fn can_be_always(&self) -> bool {
        self.kind.is_some() && !self.only_change
    }
}

impl Explorer {
    /// The files of a window that an app could open: what is selected, or what a property sheet is about.
    fn files_to_open(&self, window: &Window) -> Vec<PathBuf> {
        let files: Vec<PathBuf> = match &window.what {
            Show::Folder(folder) if !folder.selected.is_empty() => {
                let chosen = folder.chosen();
                if chosen.len() > MOST || chosen.iter().any(|entry| entry.folder || entry.broken) {
                    return Vec::new();
                }
                let chosen = chosen.into_iter();
                chosen
                    .map(|entry| folder.path.join(entry.target_or_name()))
                    .collect()
            }
            Show::Properties(sheet) if sheet.of == Of::Files => {
                if sheet.all.iter().any(|one| one.folder) {
                    return Vec::new();
                }
                sheet
                    .all
                    .iter()
                    .map(|one| {
                        one.link
                            .as_ref()
                            .filter(|path| path.is_absolute())
                            .unwrap_or(&one.path)
                            .clone()
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        // The icons of the desk aren't files.
        let fixed = window.key == DESK && self.has_fixed_chosen();
        if fixed || files.len() > MOST {
            return Vec::new();
        }
        files
    }

    /// Finds the apps for what is selected now, so that a menu has them when it opens.
    pub(super) fn look_for_openers(&mut self) {
        let wanted: Vec<(String, Vec<PathBuf>)> = self
            .windows
            .iter()
            .map(|window| (window.key.clone(), self.files_to_open(window)))
            .filter(|(_, files)| !files.is_empty())
            .collect();
        self.openers
            .retain(|key, _| wanted.iter().any(|(wanted, _)| wanted == key));
        for (key, files) in wanted {
            let known = self.openers.get(&key);
            if known.is_some_and(|known| known.files == files) {
                continue;
            }
            self.ask_for_openers(key, files);
        }
    }

    fn ask_for_openers(&mut self, key: String, files: Vec<PathBuf>) {
        let turn = self.turn();
        let asked = self.openers.entry(key).or_default();
        // The apps of the last file are better than none only if they are about the same one.
        if asked.files != files {
            asked.found = None;
        }
        asked.turn = turn;
        asked.files.clone_from(&files);
        self.ask(Ask::Openers { files, turn });
    }

    /// Another app may be the usual one now.
    pub(super) fn look_for_openers_again(&mut self) {
        let all: Vec<(String, Vec<PathBuf>)> = self
            .openers
            .iter()
            .map(|(key, asked)| (key.clone(), asked.files.clone()))
            .collect();
        for (key, files) in all {
            self.ask_for_openers(key, files);
        }
    }

    pub(super) fn has_openers(&mut self, turn: u64, found: Openers) {
        for asked in self.openers.values_mut().filter(|asked| asked.turn == turn) {
            asked.found = Some(found.clone());
        }
    }

    /// The apps for the files of a window. `None` as long as nobody has looked, and for folders.
    pub fn openers(&self, key: &str) -> Option<&Openers> {
        self.openers.get(key)?.found.as_ref()
    }

    pub(super) fn look_for_model_icon(&mut self) {
        let turn = self.turn();
        self.model_icon_turn = Some(turn);
        self.ask(Ask::ModelIcon { turn });
    }

    fn reaching_icons(&self) -> impl Iterator<Item = &AppIcon> {
        let sheets = self.windows.iter().filter_map(|window| match &window.what {
            Show::Properties(sheet) => sheet.reach.as_ref(),
            _ => None,
        });
        sheets.flat_map(Reach::icons)
    }

    /// The icons of other makers that are on screen, or in a menu that may open.
    pub fn app_icons(&self) -> impl Iterator<Item = &PathBuf> {
        let known = self
            .openers
            .values()
            .filter_map(|asked| asked.found.as_ref());
        let shown = self.windows.iter().filter_map(|window| match &window.what {
            Show::OpenWith(question) => Some(&question.apps),
            _ => None,
        });
        let apps = known.map(|found| &found.can).chain(shown).flatten();
        apps.map(|app| &app.icon)
            .chain(&self.model_icon)
            .chain(self.reaching_icons())
            .filter_map(|icon| match icon {
                AppIcon::File(path) => Some(path),
                AppIcon::Look(_) => None,
            })
    }

    /// **Open with**, for files.
    pub(super) fn open_with_item(&self, key: &str) -> Option<Item> {
        let found = &self.openers.get(key)?.found;
        let mut inside = Vec::new();
        for app in found.iter().flat_map(|found| &found.can) {
            let is_usual = found.as_ref().and_then(|found| found.usual.as_ref()) == Some(&app.id);
            let item = Item {
                app: Some(app.icon.clone()),
                // As everywhere, that is what a double-click does.
                bold: is_usual,
                ..Item::new(format!("explorer.open-with.app.{}", app.id), &app.name, "")
            };
            inside.push(item);
        }
        if !inside.is_empty() {
            inside.push(Item::line());
        }
        inside.push(Item::new(
            "explorer.open-with.other",
            "Choose another app…",
            "",
        ));
        Some(Item {
            inside,
            ..Item::new("explorer.open-with", "Open with", "")
        })
    }

    pub(super) fn open_chosen_with(&mut self, key: &str, app: &str) {
        let Some(asked) = self.openers.get(key) else {
            return;
        };
        let mut can = asked.found.iter().flat_map(|found| &found.can);
        if let Some(app) = can.find(|one| one.id == app).cloned() {
            let files = asked.files.clone();
            self.open_files_with(files, app);
        }
    }

    fn open_files_with(&mut self, files: Vec<PathBuf>, app: Opener) {
        self.ask(Ask::OpenWith {
            files,
            app: app.id,
            name: app.name,
        });
    }

    /// Opens the small window. `only_change` is for Properties: there it is about always, and nothing opens.
    pub(super) fn choose_app(&mut self, key: &str, only_change: bool) {
        let Some(asked) = self.openers.get(key) else {
            return;
        };
        let Some(found) = &asked.found else { return };
        let apps = found.can.iter().chain(&found.others).cloned();
        let question = OpenWith {
            files: asked.files.clone(),
            kind: found.kind.clone(),
            apps: apps.collect(),
            chosen: (!found.can.is_empty()).then_some(0),
            always: only_change,
            only_change,
        };
        self.windows.retain(|window| window.key != KEY);
        self.windows.push(Window {
            key: KEY.into(),
            parent: Some(key.to_owned()),
            what: Show::OpenWith(question),
        });
    }

    pub(super) fn click_open_with(&mut self, key: &str, id: &str) {
        let Some(Show::OpenWith(question)) = self.window_mut(key).map(|window| &mut window.what)
        else {
            return;
        };
        match id {
            "open-with.always" if question.can_be_always() => question.always = !question.always,
            "open-with.software" => {
                self.close(key);
                self.ask(Ask::Software);
            }
            "open-with.cancel" => self.close(key),
            "open-with.ok" => {
                let question = question.clone();
                let Some(app) = question.chosen.and_then(|at| question.apps.get(at)) else {
                    return;
                };
                self.close(key);
                if let Some(kind) = question.kind.as_ref().filter(|_| question.always) {
                    let change = Change::Set {
                        key: format!("open-with.{kind}"),
                        value: app.id.clone().into(),
                        computers: Computers::All,
                    };
                    self.ask(Ask::Apply {
                        changes: vec![change],
                        about: question.those(),
                    });
                }
                if !question.only_change {
                    self.open_files_with(question.files, app.clone());
                }
            }
            _ => {}
        }
    }
}
