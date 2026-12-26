//! Messages, the question for a new name, and Properties.

use super::*;
use crate::kinds::Kind;

/// What a button in a message leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Then {
    Nothing,
    /// A folder on its way should stay as it was.
    StopKeeping(String),
    Include(Vec<PathBuf>),
    MoveInto(Vec<PathBuf>, PathBuf),
    /// Into the repository, encrypted, or out of it.
    SetFiles(Vec<PathBuf>, bool),
    Software(Option<String>),
    /// Exactly these, and nothing that came in since the question.
    Erase(Vec<Trashed>),
    EraseCleared(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertButton {
    pub id: String,
    pub text: String,
    /// `Return` uses it.
    pub main: bool,
    pub(super) then: Then,
}

impl AlertButton {
    pub(super) fn plain(text: &str, then: Then) -> Self {
        // `Open Software` is `alert.open-software`, as in the mock.
        let words = text.to_lowercase();
        let words: Vec<&str> = words
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        AlertButton {
            id: format!("alert.{}", words.join("-")),
            text: text.into(),
            main: false,
            then,
        }
    }

    pub(super) fn main(text: &str, then: Then) -> Self {
        AlertButton {
            main: true,
            ..AlertButton::plain(text, then)
        }
    }
}

/// A message with a few buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub title: String,
    /// The name of an icon.
    pub icon: &'static str,
    /// One sentence, in bold.
    pub text: String,
    pub more: String,
    pub buttons: Vec<AlertButton>,
}

impl Alert {
    pub(super) fn note(title: String, text: String, more: String) -> Self {
        Alert {
            title,
            icon: "warn",
            text,
            more,
            buttons: vec![AlertButton::main("OK", Then::Nothing)],
        }
    }
}

/// The question for another name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rename {
    pub path: PathBuf,
    /// What is in the field.
    pub name: String,
    pub busy: bool,
}

/// The question for the password of a drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unlock {
    /// The drive's ID, and what it is called.
    pub drive: String,
    pub title: String,
    pub password: Password,
    /// Why the last one didn't work.
    pub problem: Option<String>,
    pub busy: bool,
}

/// Everything there is to know about a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Properties {
    pub path: PathBuf,
    pub kind: Kind,
    pub folder: bool,
    pub link: Option<PathBuf>,
    pub changed: i64,
    pub facts: Option<Facts>,
    turn: u64,
}

impl Properties {
    pub fn name(&self) -> String {
        name_of(&self.path)
    }
}

impl Explorer {
    /// Shows a message above a window, or in the middle.
    pub(super) fn alert(&mut self, parent: Option<&str>, alert: Alert) {
        // The same message twice is once too often.
        let twice = |window: &Window| matches!(&window.what, Show::Alert(shown) if *shown == alert);
        if self.windows.iter().any(twice) {
            return;
        }
        let turn = self.turn();
        let parent = parent
            .filter(|key| self.window(key).is_some())
            .map(String::from);
        // A message belongs to the window it is about. Without one, it belongs to the last one that is open.
        let parent = parent.or_else(|| {
            let folder = self
                .windows
                .iter()
                .rev()
                .find(|window| window.parent.is_none());
            folder.map(|window| window.key.clone())
        });
        self.windows.push(Window {
            key: format!("alert-{turn}"),
            parent,
            what: Show::Alert(alert),
        });
    }

    /// Something didn't work, and there is nothing to choose.
    pub(super) fn sorry(&mut self, title: &str, text: String, more: &str) {
        self.alert(None, Alert::note(title.into(), text, more.into()));
    }

    pub(super) fn click_alert(&mut self, key: &str, id: &str) {
        let Some(Show::Alert(alert)) = self.window(key).map(|window| &window.what) else {
            return;
        };
        let Some(button) = alert.buttons.iter().find(|button| button.id == id) else {
            return;
        };
        let then = button.then.clone();
        let parent = self.window(key).and_then(|window| window.parent.clone());
        self.close(key);
        match then {
            Then::Nothing => {}
            Then::StopKeeping(folder) => self.cancel_keeping(&folder),
            Then::Include(paths) => self.ask_to_include(parent.as_deref(), paths, None),
            Then::MoveInto(paths, into) => self.move_into(paths, into),
            Then::SetFiles(paths, include) => {
                self.set_files(&paths, include, include.then_some(true));
            }
            Then::Software(app) => self.ask(Ask::Software(app)),
            Then::Erase(items) => self.erase(items),
            Then::EraseCleared(ids) => self.ask(Ask::EraseCleared(ids)),
        }
    }

    /// The program has closed its files, so the message about it has nothing to say any more.
    pub(super) fn close_waiting(&mut self, folder: &str) {
        let about = |window: &Window| match &window.what {
            Show::Alert(alert) => alert
                .buttons
                .iter()
                .any(|b| b.then == Then::StopKeeping(folder.to_owned())),
            _ => false,
        };
        self.windows.retain(|window| !about(window));
    }

    pub(super) fn not_opened(&mut self, path: &Path, why: NotOpened) {
        let name = name_of(path);
        let NotOpened::NoApp(kind) = why else {
            let NotOpened::Because(why) = why else { return };
            self.sorry(
                &name.clone(),
                format!("{name} can't be opened."),
                &sentence(&why),
            );
            return;
        };
        let app = match kind {
            Kind::Model => Some(("Blender", "blender")),
            Kind::Table | Kind::Document | Kind::Slides => Some(("LibreOffice", "libreoffice")),
            Kind::Image => Some(("GIMP", "gimp")),
            Kind::Video | Kind::Audio => Some(("VLC", "vlc")),
            _ => None,
        };
        let more = match app {
            Some((app, _)) => format!("{app} can. You find it in Software."),
            None => "Look for one in Software.".into(),
        };
        let search = app.map(|(_, id)| id.to_owned());
        self.alert(
            None,
            Alert {
                title: name.clone(),
                icon: "question",
                text: format!("No app opens {name} yet."),
                more,
                buttons: vec![
                    AlertButton::plain("Cancel", Then::Nothing),
                    AlertButton::main("Open Software", Then::Software(search)),
                ],
            },
        );
    }

    // Drives with a password.

    pub(super) fn ask_for_password(&mut self, drive: &Drive) {
        if self.window("unlock").is_some() {
            self.raise = Some("unlock".into());
            return;
        }
        let what = Show::Unlock(Unlock {
            drive: drive.id.clone(),
            title: drive.title(),
            password: Password::default(),
            problem: None,
            busy: false,
        });
        self.windows.push(Window {
            key: "unlock".into(),
            parent: None,
            what,
        });
    }

    pub(super) fn click_unlock(&mut self, key: &str, id: &str) {
        let Some(Show::Unlock(unlock)) = self.window_mut(key).map(|window| &mut window.what) else {
            return;
        };
        match id {
            "unlock.open" if !unlock.password.is_empty() && !unlock.busy => {
                unlock.busy = true;
                let ask = Ask::Unlock {
                    drive: unlock.drive.clone(),
                    password: unlock.password.clone(),
                };
                self.ask(ask);
            }
            "unlock.cancel" => self.close(key),
            _ => {}
        }
    }

    pub(super) fn unlocked(&mut self, drive: &str, result: Result<(), String>) {
        let Some(key) = self.windows.iter().find_map(|window| match &window.what {
            Show::Unlock(unlock) if unlock.drive == drive => Some(window.key.clone()),
            _ => None,
        }) else {
            return;
        };
        match result {
            Ok(()) => {
                self.close(&key);
                self.ask(Ask::Mount(drive.to_owned()));
            }
            Err(why) => {
                if let Some(Show::Unlock(unlock)) =
                    self.window_mut(&key).map(|window| &mut window.what)
                {
                    unlock.busy = false;
                    unlock.password = Password::default();
                    unlock.problem = Some(sentence(&why));
                }
            }
        }
    }

    // Properties.

    pub(super) fn show_properties(&mut self, key: &str) {
        let Some(folder) = self.folder(key) else {
            return;
        };
        let mut new = Vec::new();
        for entry in folder.chosen() {
            new.push(Properties {
                path: folder.path.join(&entry.name),
                kind: entry.kind,
                folder: entry.folder,
                link: entry.link.clone(),
                changed: entry.changed,
                facts: None,
                turn: 0,
            });
        }
        if new.is_empty() {
            new.push(Properties {
                path: folder.path.clone(),
                kind: Kind::Folder,
                folder: true,
                link: None,
                changed: 0,
                facts: None,
                turn: 0,
            });
        }
        // Ten windows at once is a slip and not a wish.
        for mut properties in new.into_iter().take(10) {
            let key = format!("properties:{}", self.home.key(&properties.path));
            if self.window(&key).is_some() {
                self.raise = Some(key);
                continue;
            }
            properties.turn = self.turn();
            self.ask(Ask::Measure {
                path: properties.path.clone(),
                turn: properties.turn,
            });
            self.windows.push(Window {
                key,
                parent: None,
                what: Show::Properties(Box::new(properties)),
            });
        }
    }

    pub(super) fn measured(&mut self, turn: u64, facts: Facts) {
        for window in &mut self.windows {
            if let Show::Properties(properties) = &mut window.what
                && properties.turn == turn
            {
                properties.facts = Some(facts.clone());
            }
        }
    }

    pub(super) fn measure_again(&mut self) {
        let open: Vec<(PathBuf, u64)> = self
            .windows
            .iter()
            .filter_map(|window| match &window.what {
                Show::Properties(properties) => Some((properties.path.clone(), properties.turn)),
                _ => None,
            })
            .collect();
        for (path, turn) in open {
            self.ask(Ask::Measure { path, turn });
        }
    }

    pub(super) fn click_properties(&mut self, key: &str, id: &str) {
        if id == "properties.close" {
            self.close(key);
            return;
        }
        let Some(Show::Properties(properties)) =
            self.window_mut(key).map(|window| &mut window.what)
        else {
            return;
        };
        let Some(facts) = properties.facts.as_mut().filter(|facts| facts.own) else {
            return;
        };
        match id {
            "properties.change" => facts.change = !facts.change,
            "properties.run" => facts.run = !facts.run,
            _ => return,
        }
        let ask = Ask::Rights {
            path: properties.path.clone(),
            change: facts.change,
            run: facts.run,
        };
        self.ask(ask);
    }
}
