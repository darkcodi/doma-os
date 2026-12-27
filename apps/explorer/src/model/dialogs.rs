//! Messages, and the question for a new name or a password.

use super::*;
use crate::kinds::Kind;
use std::path::Component;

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
    Trash(Vec<PathBuf>),
    /// This archive, and every later one with a double-click.
    Extract(PathBuf),
    /// Exactly these, and nothing that came in since the question.
    Erase(Vec<Trashed>),
    EraseCleared(Vec<String>),
    EraseFiles(Vec<PathBuf>),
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
    /// These get the same name, with numbers.
    pub others: Vec<PathBuf>,
    /// What is in the field.
    pub name: String,
    pub busy: bool,
}

/// What has a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Locked {
    /// By its ID.
    Drive(String),
    /// And the folder it is extracted to.
    Archive { archive: PathBuf, into: PathBuf },
}

/// The question for the password of a drive or an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unlock {
    pub what: Locked,
    pub title: String,
    pub password: Password,
    /// Why the last one didn't work.
    pub problem: Option<String>,
    pub busy: bool,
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
            Then::Trash(paths) => self.throw_away(parent.as_deref(), paths),
            Then::Extract(archive) => self.extract_from_now_on(archive, parent.as_deref()),
            Then::Erase(items) => self.erase(items),
            Then::EraseCleared(ids) => self.ask(Ask::EraseCleared(ids)),
            Then::EraseFiles(paths) => self.erase_files(parent.as_deref(), paths),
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

    /// A link was opened, and what it leads to isn't there.
    pub(super) fn leads_nowhere(&mut self, link: &Path, to: &Path) {
        // A short way starts where the link is.
        let mut there = PathBuf::new();
        for part in link.parent().unwrap_or(link).join(to).components() {
            match part {
                Component::ParentDir => {
                    there.pop();
                }
                part => there.push(part),
            }
        }
        let name = name_of(link);
        self.alert(
            None,
            Alert {
                title: name.clone(),
                icon: "warn",
                text: format!("What {name} leads to isn't there."),
                more: format!(
                    "It is a link to {}, and nothing is there now.",
                    crate::home::shown(there.as_os_str())
                ),
                buttons: vec![
                    AlertButton::plain("Delete the link", Then::Trash(vec![link.to_owned()])),
                    AlertButton::main("Cancel", Then::Nothing),
                ],
            },
        );
    }

    pub(super) fn not_opened(&mut self, path: &Path, why: NotOpened) {
        let name = name_of(path);
        let kind = match why {
            NotOpened::NoApp(kind) => kind,
            NotOpened::Link(to) => return self.leads_nowhere(path, &to),
            NotOpened::Because(why) => {
                let text = format!("{name} can't be opened.");
                return self.sorry(&name, text, &sentence(&why));
            }
        };
        if crate::kinds::is_archive(&name) {
            return self.open_archive(path);
        }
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
            what: Locked::Drive(drive.id.clone()),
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
                let password = unlock.password.clone();
                match unlock.what.clone() {
                    Locked::Drive(drive) => self.ask(Ask::Unlock { drive, password }),
                    Locked::Archive { archive, into } => {
                        let parent = self.window(key).and_then(|window| window.parent.clone());
                        self.close(key);
                        self.extract(archive, into, Some(password), parent.as_deref());
                    }
                }
            }
            "unlock.cancel" => self.close(key),
            _ => {}
        }
    }

    pub(super) fn unlocked(&mut self, drive: &str, result: Result<(), String>) {
        let Some(key) = self.windows.iter().find_map(|window| match &window.what {
            Show::Unlock(unlock) if unlock.what == Locked::Drive(drive.into()) => {
                Some(window.key.clone())
            }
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
}
