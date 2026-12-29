//! The tab **Apps** in the properties of a folder: which apps can reach it. `doma-permission-service` keeps the answers. What is
//! changed here counts with **OK** or **Apply**, like everything else in the sheet.

use super::*;
use doma_permission_windows::rules::{covers, lasting};
use doma_permission_windows::{Draft, words};
use doma_permissions::{App, Change, Everywhere, FileRule, Kind, Level, May, written};

/// An app with what is known about it, and its icon.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub app: App,
    pub icon: AppIcon,
}

/// All apps with an answer and all that are installed, and what counts for all of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answers {
    pub apps: Vec<Known>,
    pub everywhere: Everywhere,
}

/// What **OK** sends.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rights {
    pub changes: Vec<(String, Vec<Change>)>,
    /// **No app may ask for this folder**, or not any more.
    pub closed: Option<(String, bool)>,
}

/// An app that can reach the folder, or that has a no for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reaches {
    pub app: String,
    pub name: String,
    pub icon: AppIcon,
    /// `None`: the app may do everything.
    pub may: Option<May>,
    /// The answer is for this folder around it, or for everything, and not for this one.
    pub through: Option<String>,
    pub last: Option<i64>,
}

impl Reaches {
    pub fn answer(&self) -> &'static str {
        self.may.map_or("Everything", words::may)
    }
}

/// The tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    /// As the answers write it.
    path: String,
    /// `None` until somebody has answered.
    apps: Option<Vec<(Draft, AppIcon)>>,
    everywhere: Everywhere,
    closes: Option<bool>,
    /// Nobody answers, in a sentence.
    pub gone: Option<Sentence>,
    pub rows: Vec<Reaches>,
    selected: Option<String>,
    turn: u64,
}

/// The small window behind **Add…** and **Change…**.
#[derive(Debug, Clone, PartialEq)]
pub struct Right {
    /// The window with the tab.
    sheet: String,
    /// The app whose answer changes. Without one, it is chosen from `apps`.
    pub changes: Option<String>,
    /// IDs and names.
    pub apps: Vec<(String, String)>,
    pub chosen: Option<usize>,
    /// Which of [`words::mays`].
    pub answer: usize,
    pub problem: Option<Sentence>,
}

impl Reach {
    fn new(path: String, turn: u64) -> Reach {
        Reach {
            path,
            apps: None,
            everywhere: Everywhere::default(),
            closes: None,
            gone: None,
            rows: Vec::new(),
            selected: None,
            turn,
        }
    }

    pub fn is_there(&self) -> bool {
        self.apps.is_some()
    }

    /// The box **No app may ask for this folder**. It is fixed if that is so for a folder around it.
    pub fn closed(&self) -> Tick {
        let own = self.everywhere.closed_folders.contains(&self.path);
        let around = self.everywhere.closed_folders.iter();
        let around = around
            .filter(|folder| **folder != self.path && covers(folder, &self.path))
            .max_by_key(|folder| folder.len());
        Tick {
            on: around.is_some() || self.closes.unwrap_or(own),
            partly: false,
            fixed: around.is_some(),
            note: around.map_or_else(String::new, |folder| {
                format!("It is so for {}.", words::place(folder))
            }),
        }
    }

    pub fn at(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| row.app == *selected)
    }

    pub fn row(&self) -> Option<&Reaches> {
        self.rows.get(self.at()?)
    }

    /// An answer for a folder around this one is changed there. One for only this folder goes before it.
    pub fn can_change(&self) -> bool {
        self.row().is_some_and(|row| row.may.is_some())
    }

    pub fn can_remove(&self) -> bool {
        self.row()
            .is_some_and(|row| row.may.is_some() && row.through.is_none())
    }

    pub fn is_changed(&self) -> bool {
        self.wants_closed().is_some()
            || self
                .apps
                .iter()
                .flatten()
                .any(|(draft, _)| draft.is_changed())
    }

    fn wants_closed(&self) -> Option<bool> {
        let is = self.everywhere.closed_folders.contains(&self.path);
        self.closes.filter(|closes| *closes != is)
    }

    /// The icons of these apps, which somebody has to read.
    pub(super) fn icons(&self) -> impl Iterator<Item = &AppIcon> {
        self.rows.iter().map(|row| &row.icon)
    }

    fn know(&mut self, answers: Answers) {
        let mut before = self.apps.take().unwrap_or_default();
        let apps = answers.apps.into_iter().map(|known| {
            let old = before
                .iter()
                .position(|(draft, _)| draft.app().app == known.app.app);
            let draft = match old.map(|at| before.swap_remove(at).0) {
                Some(mut draft) => {
                    draft.read_again(known.app);
                    draft
                }
                None => Draft::new(known.app),
            };
            (draft, known.icon)
        });
        self.apps = Some(apps.collect());
        self.everywhere = answers.everywhere;
        self.gone = None;
        self.work_out();
    }

    fn work_out(&mut self) {
        let apps = self.apps.iter().flatten();
        let mut rows: Vec<Reaches> = apps
            .filter_map(|(draft, icon)| {
                let app = draft.app();
                let (may, through, last) = match app.file_rule(&self.path) {
                    _ if app.everything => (None, None, app.last_opened),
                    Some(rule) => {
                        let around = rule.path != self.path;
                        let through = around.then(|| words::name_of(&rule.path));
                        (Some(rule.may), through, rule.last_used)
                    }
                    None if lasting(app, Kind::Folders) == Level::Yes => {
                        let all = "All folders".to_owned();
                        (Some(May::ReadAndChange), Some(all), None)
                    }
                    None => return None,
                };
                Some(Reaches {
                    app: app.app.clone(),
                    name: words::app(app),
                    icon: icon.clone(),
                    may,
                    through,
                    last,
                })
            })
            .collect();
        rows.sort_by_cached_key(|row| (row.name.to_lowercase(), row.app.clone()));
        self.rows = rows;
    }

    /// Changes the answer of an app for this folder. The error is a sentence.
    fn answer(&mut self, app: &str, may: Option<May>) -> Result<(), Sentence> {
        let mut apps = self.apps.iter_mut().flatten();
        let Some((draft, _)) = apps.find(|(draft, _)| draft.app().app == app) else {
            return Ok(());
        };
        let path = self.path.clone();
        let own = draft.app().files.iter().find(|rule| rule.path == path);
        let last_used = own.and_then(|rule| rule.last_used);
        draft.change(match may {
            Some(may) => Change::File {
                file: FileRule {
                    path,
                    may,
                    is_folder: true,
                    last_used,
                    until_closed: false,
                },
            },
            None => Change::RemoveFile { path },
        })?;
        self.work_out();
        Ok(())
    }

    /// What there is to do. From now on, it counts here.
    fn take_changes(&mut self) -> Rights {
        let closed = self.wants_closed();
        let mut changes = Vec::new();
        for (draft, _) in self.apps.iter_mut().flatten() {
            if draft.is_changed() {
                changes.push((draft.app().app.clone(), draft.changes().to_vec()));
                draft.applied();
            }
        }
        if let Some(closed) = closed {
            self.everywhere
                .closed_folders
                .retain(|own| *own != self.path);
            if closed {
                self.everywhere.closed_folders.push(self.path.clone());
            }
        }
        self.closes = None;
        Rights {
            changes,
            closed: closed.map(|closed| (self.path.clone(), closed)),
        }
    }
}

impl Explorer {
    /// The tab is in front for the first time.
    pub(super) fn look_who_reaches(&mut self, key: &str) {
        let turn = self.turn();
        let home = self.home.path().to_owned();
        let Some(sheet) = self.sheet_mut(key).filter(|sheet| sheet.reach.is_none()) else {
            return;
        };
        let path = sheet.one().and_then(|one| written(&one.path, &home));
        let Some(path) = path else { return };
        sheet.reach = Some(Reach::new(path, turn));
        self.ask(Ask::Apps { turn });
    }

    /// Some answer is different now. Only an open tab wants to know.
    pub(super) fn rights_changed(&mut self) {
        let sheets = self.sheets_mut();
        let turns: Vec<u64> = sheets
            .filter_map(|sheet| Some(sheet.reach.as_ref()?.turn))
            .collect();
        for turn in turns {
            self.ask(Ask::Apps { turn });
        }
    }

    pub(super) fn know_apps(&mut self, turn: u64, answers: Result<Box<Answers>, Sentence>) {
        let mut all = self.sheets_mut().filter_map(|sheet| sheet.reach.as_mut());
        let Some(reach) = all.find(|reach| reach.turn == turn) else {
            return;
        };
        match answers {
            Ok(answers) => reach.know(*answers),
            Err(why) => {
                // What was changed waits here for the service.
                reach.rows.clear();
                reach.gone = Some(why);
            }
        }
    }

    /// The tab of a sheet, once somebody has looked at it.
    pub fn reach(&self, key: &str) -> Option<&Reach> {
        match &self.window(key)?.what {
            Show::Properties(sheet) => sheet.reach.as_ref(),
            _ => None,
        }
    }

    fn reach_mut(&mut self, key: &str) -> Option<&mut Reach> {
        self.sheet_mut(key)?.reach.as_mut()
    }

    pub(super) fn select_app(&mut self, key: &str, at: Option<usize>) {
        if let Some(reach) = self.reach_mut(key) {
            let row = at.and_then(|at| reach.rows.get(at));
            reach.selected = row.map(|row| row.app.clone());
        }
    }

    pub(super) fn click_apps(&mut self, key: &str, id: &str) {
        let Some(reach) = self.reach_mut(key).filter(|reach| reach.is_there()) else {
            return;
        };
        let row = reach.row().cloned();
        match (id, row) {
            ("properties.apps.close-folder", _) => {
                let closed = reach.closed();
                if !closed.fixed {
                    reach.closes = Some(!closed.on);
                }
            }
            ("properties.apps.remove", Some(row)) if reach.can_remove() => {
                // Nothing can be wrong with taking something away.
                let _ = reach.answer(&row.app, None);
            }
            ("properties.apps.change", Some(row)) if reach.can_change() => {
                let is = |may: &May| Some(*may) == row.may;
                let right = Right {
                    sheet: key.into(),
                    apps: vec![(row.app.clone(), row.name)],
                    changes: Some(row.app),
                    chosen: Some(0),
                    answer: words::mays(true).iter().position(is).unwrap_or(0),
                    problem: None,
                };
                self.show_right(key, right);
            }
            ("properties.apps.add", _) => {
                // One that has an answer for this folder is changed and not added.
                let others = reach.apps.iter().flatten().filter(|(draft, _)| {
                    let row = |row: &Reaches| row.app == draft.app().app && row.through.is_none();
                    !reach.rows.iter().any(row)
                });
                let mut apps: Vec<(String, String)> = others
                    .map(|(draft, _)| (draft.app().app.clone(), words::app(draft.app())))
                    .collect();
                apps.sort_by_cached_key(|(id, name)| (name.to_lowercase(), id.clone()));
                let right = Right {
                    sheet: key.into(),
                    changes: None,
                    apps,
                    chosen: None,
                    answer: 0,
                    problem: None,
                };
                self.show_right(key, right);
            }
            _ => {}
        }
    }

    fn show_right(&mut self, key: &str, right: Right) {
        let turn = self.turn();
        self.windows.push(Window {
            key: format!("right-{turn}"),
            parent: Some(key.into()),
            what: Show::Right(right),
        });
    }

    fn right_mut(&mut self, key: &str) -> Option<&mut Right> {
        match &mut self.window_mut(key)?.what {
            Show::Right(right) => Some(right),
            _ => None,
        }
    }

    /// Another app in the list of the small window.
    pub fn choose_right(&mut self, key: &str, at: usize) {
        if let Some(right) = self.right_mut(key) {
            right.chosen = (at < right.apps.len()).then_some(at);
            right.problem = None;
        }
    }

    pub(super) fn click_right(&mut self, key: &str, id: &str) {
        let Some(right) = self.right_mut(key) else {
            return;
        };
        if let Some(at) = id.strip_prefix("right.answer.") {
            right.answer = at.parse().unwrap_or(right.answer);
            right.problem = None;
            return;
        }
        if id != "right.ok" {
            return self.close(key);
        }
        let app = right.chosen.and_then(|at| right.apps.get(at));
        let may = words::mays(true).get(right.answer).copied();
        let (Some((app, _)), Some(may)) = (app.cloned(), may) else {
            return;
        };
        let sheet = right.sheet.clone();
        let Some(reach) = self.reach_mut(&sheet) else {
            return self.close(key);
        };
        match reach.answer(&app, Some(may)) {
            Ok(()) => {
                reach.selected = Some(app);
                self.close(key);
            }
            Err(why) => {
                if let Some(right) = self.right_mut(key) {
                    right.problem = Some(why);
                }
            }
        }
    }

    /// What was changed on the tab goes to the service.
    pub(super) fn apply_reach(&mut self, key: &str) {
        let Some(reach) = self.reach_mut(key).filter(|reach| reach.is_changed()) else {
            return;
        };
        let rights = reach.take_changes();
        self.ask(Ask::ChangeApps(Box::new(rights)));
    }

    /// The answers have changed, or not. These apps run and have to be started again: IDs and names.
    pub(super) fn apps_changed(&mut self, result: Result<Vec<(String, String)>, Sentence>) {
        match result {
            Ok(apps) => {
                for (app, name) in apps {
                    let (text, more) = words::restart(&words::plain(&name));
                    let alert = Alert {
                        title: "Properties".into(),
                        icon: "restart",
                        text,
                        more: more.into(),
                        buttons: vec![
                            AlertButton::main("Later", Then::Nothing),
                            AlertButton::plain("Restart now", Then::Restart(app)),
                        ],
                    };
                    self.alert(None, alert);
                }
            }
            Err(why) => {
                self.sorry(
                    "Properties",
                    "The apps may do what they could.".into(),
                    &why,
                );
                // The tab shows again what is so.
                self.rights_changed();
            }
        }
    }
}
