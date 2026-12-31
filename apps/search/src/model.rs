//! What Search knows, shows and does.
//!
//! The model waits for nothing. What happens comes in as [`Input`], in any order, and what it wants done goes out as
//! [`Effect`]. An answer may come late, more than once or never: apps, windows and settings are here already and show at
//! once, and files join them when they come.

use crate::apps::{App, Apps, Picture, TABS};
use crate::files::{Found, Hit};
use crate::learn::Learned;
use crate::rank::{Fit, Kind, Query, file_points};
use crate::sum::{self, Notation};
use doma_explorer::home::icon_in_home;
use doma_explorer::kinds::{self, kind_of};
use doma_profile::{FolderState, folder_state};
use doma_settings::{panel::HOME as CONTROL_PANEL, places::PLACES};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ops::Range;

/// Lines at most. The first result takes two, and so does the first one of each group, because its heading stands above it.
/// Who doesn't find it among these types another letter.
pub const LINES: usize = 13;
/// Apps before anything is typed.
const FIRST: usize = 6;
/// Search comes back open after the desktop was replaced, but not at the next sign-in. Seconds.
const RECENT: i64 = 600;
/// Longer text isn't looked for.
const LONGEST: usize = 500;

/// A window, as the compositor describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub active: bool,
    /// It belongs to another window, and shows with that one.
    pub dialog: bool,
}

/// Something in a menu of the app in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The ID of the menu item.
    pub id: String,
    pub name: String,
    /// The menu it is in, such as `File`.
    pub menu: String,
    pub keys: Option<String>,
}

/// An entry of Doma Keys, by its name. Nothing secret is in here, and still it is nobody else's business that it is there. So it is here only
/// while Search is open, and no choice of one is remembered on the disk.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// `sam`, `github.com`
    pub about: String,
    pub picture: &'static str,
    /// What opens its window there.
    pub words: Vec<String>,
}

/// How many, and not which: what comes in can end up in a log.
impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Entry(…)")
    }
}

/// Something happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// Somebody asked for Search, or for putting it away.
    Toggle,
    /// From the Start menu, with what was typed there and the display it was on.
    Begin {
        typed: String,
        display: Option<String>,
    },
    Displays(Vec<String>),
    /// `Esc`, a click elsewhere, or the lock screen.
    Close,
    Type(String),
    /// One row down, or up with -1. After the last one comes the first.
    Move(i32),
    /// The pointer moved over a row.
    Point(usize),
    /// `Return`, or a click on a row.
    Choose(Option<usize>),
    /// Shows where the file or folder in this row is, instead of opening it.
    ShowPlace(usize),

    Apps(Vec<App>),
    /// All windows. The active one stays the one in front while Search is open.
    Windows(Vec<Window>),
    WindowChanged(Window),
    WindowClosed(u64),
    /// The commands of the app in front. Empty if it has none to offer.
    Commands {
        request: u64,
        commands: Vec<Command>,
    },
    Files(Found),
    /// What Doma Keys has, after [`Effect::Opened`]. Nothing comes while it is locked.
    Entries(Vec<Entry>),
    /// The profile was read.
    Profile {
        /// The folders that are kept.
        keep: Vec<String>,
        /// The apps that the owner chose.
        apps: Vec<String>,
        /// Whether files may be indexed. A switch in Control Panel.
        index: bool,
    },
    /// The session is locked, or open again.
    Locked(bool),
    /// Something that was chosen didn't work. The sentence says why.
    Failed {
        name: String,
        why: String,
    },
}

/// Something to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Search was opened: files can be looked at again.
    Opened,
    /// Nobody waits for answers any more.
    Closed,
    AskFiles {
        request: u64,
        query: Query,
        chosen: HashMap<String, i32>,
    },
    /// Begin to look through the files, or stop that and forget them.
    Index(bool),
    /// Ask the window in front for the commands in its menus.
    AskCommands {
        request: u64,
        window: u64,
    },
    /// Start an app or show it, with these files or addresses. `name` is for the message if that fails.
    Open {
        app: String,
        files: Vec<String>,
        name: String,
    },
    ShowWindow(u64),
    RunCommand {
        window: u64,
        command: String,
    },
    Copy(String),
    /// Tell the owner, although Search is closed.
    Tell {
        title: String,
        text: String,
    },
}

/// What a row does.
#[derive(Debug, Clone, PartialEq)]
enum Act {
    Open { app: String, files: Vec<String> },
    Show(u64),
    Run(u64, String),
    Copy(String),
}

/// One row, ready to be drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub picture: Picture,
    pub name: String,
    /// The parts of the name that fit, to be stressed.
    pub marks: Vec<Range<usize>>,
    /// Where it is, or what it belongs to.
    pub detail: String,
    /// Won't be there after the next restart.
    pub temporary: bool,
    act: Act,
    /// What the choice is remembered by. Sums aren't remembered.
    key: Option<String>,
    points: i32,
}

/// What is there instead of rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Results,
    Nothing,
    /// The answer takes a moment. Too short a moment to say anything about it.
    Waiting,
    /// The home folder is still being looked through, which can take a while after sign-in.
    Looking,
}

pub struct Model {
    open: bool,
    displays: Vec<String>,
    pub(crate) display: Option<String>,
    locked: bool,
    typed: String,
    query: Query,
    rows: Vec<Row>,
    at: usize,
    /// The owner chose the row. It stays the chosen one when others join.
    moved: bool,
    /// `Return` came before there was anything to open.
    eager: bool,

    notation: Notation,
    apps: Apps,
    /// The names of the apps in the profile, in its order.
    own_choice: Vec<String>,
    /// The folders that are kept. `None` until the profile was read.
    keep: Option<Vec<String>>,
    index: bool,
    windows: Vec<Window>,
    /// The window that was active last. It is still the one in front while Search or the taskbar has the keyboard.
    last_active: Option<u64>,
    /// The one in front when Search opened.
    front: Option<u64>,
    commands: Vec<Command>,
    entries: Vec<Entry>,
    hits: Vec<Hit>,
    /// The hits are for the present text.
    answered: bool,
    /// All files are known.
    complete: bool,

    /// Counts questions, so that late answers to earlier ones are known.
    request: u64,
    asked_files: u64,
    asked_commands: u64,
    learned: Learned,
    now: i64,
}

impl Model {
    /// Starts with what an earlier Search has saved, if there is any.
    pub fn new(saved: Option<&Value>, notation: Notation) -> Model {
        let saved = saved.unwrap_or(&Value::Null);
        let mut model = Model {
            open: false,
            displays: Vec::new(),
            display: None,
            locked: false,
            typed: String::new(),
            query: Query::default(),
            rows: Vec::new(),
            at: 0,
            moved: false,
            eager: false,
            notation,
            apps: Apps::new(Vec::new()),
            own_choice: Vec::new(),
            keep: None,
            index: true,
            windows: Vec::new(),
            last_active: None,
            front: None,
            commands: Vec::new(),
            entries: Vec::new(),
            hits: Vec::new(),
            answered: true,
            complete: false,
            // The toolkit counts its own questions to the compositor from 1.
            request: 1 << 32,
            asked_files: 0,
            asked_commands: 0,
            learned: Learned::read(&saved["learned"]),
            // The time of the last thing that happened before the restart.
            now: saved["at"].as_i64().unwrap_or(0),
        };
        // The desktop was replaced while Search was open.
        if let Some(typed) = saved["open"].as_str() {
            model.open = true;
            model.set_text(typed);
        }
        model
    }

    /// What is still needed after a start: the answers for a Search that was open.
    pub fn begin(&mut self, now: i64) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.open &= (now - self.now).abs() < RECENT;
        self.now = now;
        if self.open {
            effects.push(Effect::Opened);
            self.ask_files(&mut effects);
            self.rebuild();
        } else {
            self.set_text("");
        }
        effects
    }

    /// Everything that has to survive a restart.
    pub fn save(&self) -> Value {
        json!({
            "at": self.now,
            "open": self.open.then_some(&self.typed),
            "learned": self.learned.save(),
        })
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn typed(&self) -> &str {
        &self.typed
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The row that `Return` opens. Below the number of rows, or 0.
    pub fn at(&self) -> usize {
        self.at
    }

    pub fn status(&self) -> Status {
        if !self.rows.is_empty() {
            Status::Results
        } else if !self.answered {
            Status::Waiting
        } else if !self.complete && !self.query.is_empty() {
            Status::Looking
        } else {
            Status::Nothing
        }
    }

    /// Whether what shows is everything there is. False while files are still being found.
    pub fn is_complete(&self) -> bool {
        self.complete || !self.answered || self.query.is_empty()
    }

    /// Whether the first row is the answer to what was typed, and larger than the others.
    pub fn has_best(&self) -> bool {
        !self.query.is_empty() && !self.rows.is_empty()
    }

    /// What `Return` does with the chosen row: the word on the button.
    pub fn verb(&self) -> &'static str {
        match self.rows.get(self.at).map(|row| row.kind) {
            Some(Kind::Sum) => "Copy",
            _ => "Open",
        }
    }

    /// Takes in what happened at this time, in seconds since 1970, and says what to do.
    pub fn handle(&mut self, input: Input, now: i64) -> Vec<Effect> {
        self.now = now;
        let mut effects = Vec::new();
        match input {
            Input::Toggle if self.open => self.close(&mut effects),
            Input::Toggle => self.show(None, &mut effects),
            Input::Begin { typed, display } => {
                if !self.open {
                    self.show(display, &mut effects);
                }
                if self.open {
                    self.set_text(&typed);
                    self.ask_files(&mut effects);
                    self.rebuild();
                }
            }
            Input::Close => self.close(&mut effects),
            Input::Type(typed) if self.open && typed != self.typed => {
                self.set_text(&typed);
                self.ask_files(&mut effects);
                self.rebuild();
            }
            Input::Type(_) => {}
            Input::Move(by) => self.go(by),
            Input::Point(row) if row < self.rows.len() => {
                self.moved |= row != self.at;
                self.at = row;
            }
            Input::Point(_) => {}
            Input::Choose(row) => self.choose(row, &mut effects),
            Input::ShowPlace(row) => self.show_place(row, &mut effects),

            Input::Apps(apps) => {
                self.apps = Apps::new(apps);
                self.rebuild();
            }
            Input::Displays(displays) => {
                // A bar bound to a missing display would stay invisible until it came back.
                if self
                    .display
                    .as_ref()
                    .is_some_and(|name| !displays.contains(name))
                {
                    self.close(&mut effects);
                }
                self.displays = displays;
            }
            Input::Windows(windows) => {
                self.windows = windows;
                self.windows_changed();
            }
            Input::WindowChanged(window) => {
                if window.active {
                    self.windows.iter_mut().for_each(|w| w.active = false);
                }
                match self.windows.iter_mut().find(|w| w.id == window.id) {
                    Some(known) => *known = window,
                    None => self.windows.push(window),
                }
                self.windows_changed();
            }
            Input::WindowClosed(id) => {
                self.windows.retain(|w| w.id != id);
                self.windows_changed();
            }
            Input::Commands { request, commands } => {
                if self.open && request == self.asked_commands {
                    self.commands = commands;
                    self.rebuild();
                }
            }
            Input::Entries(entries) => {
                if self.open {
                    self.entries = entries;
                    self.rebuild();
                }
            }
            Input::Files(found) => {
                if self.open && found.request == self.asked_files {
                    self.hits = found.hits;
                    self.answered = true;
                    self.complete = found.complete;
                    self.rebuild();
                    if self.eager && !self.rows.is_empty() {
                        self.choose(None, &mut effects);
                    }
                    self.eager &= !self.complete;
                }
            }
            Input::Profile { keep, apps, index } => {
                self.keep = Some(keep);
                self.own_choice = apps;
                if index != self.index {
                    self.index = index;
                    effects.push(Effect::Index(index));
                    self.hits.clear();
                    self.ask_files(&mut effects);
                }
                self.rebuild();
            }
            Input::Locked(locked) => {
                self.locked = locked;
                if locked {
                    self.close(&mut effects);
                }
            }
            Input::Failed { name, why } => effects.push(Effect::Tell {
                title: format!("{name} didn't open"),
                text: why,
            }),
        }
        effects
    }

    fn show(&mut self, display: Option<String>, effects: &mut Vec<Effect>) {
        if self.locked {
            return;
        }
        self.open = true;
        self.display =
            display.filter(|name| self.displays.is_empty() || self.displays.contains(name));
        self.set_text("");
        self.front = self.last_active;
        effects.push(Effect::Opened);
        if let Some(window) = self.front {
            self.request += 1;
            self.asked_commands = self.request;
            effects.push(Effect::AskCommands {
                request: self.request,
                window,
            });
        }
        self.rebuild();
    }

    fn close(&mut self, effects: &mut Vec<Effect>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.display = None;
        self.set_text("");
        // What was found is out of date the next time, and only takes up memory until then.
        self.rows = Vec::new();
        self.hits = Vec::new();
        self.commands = Vec::new();
        self.entries = Vec::new();
        self.front = None;
        effects.push(Effect::Closed);
    }

    fn set_text(&mut self, typed: &str) {
        self.typed = typed.into();
        let end = typed.floor_char_boundary(LONGEST);
        self.query = Query::new(&typed[..end]);
        self.at = 0;
        self.moved = false;
        self.eager = false;
    }

    fn ask_files(&mut self, effects: &mut Vec<Effect>) {
        // Answers to earlier questions don't count from here on.
        self.request += 1;
        self.asked_files = self.request;
        if self.query.is_empty() || !self.index {
            self.hits.clear();
            self.answered = true;
            self.complete |= !self.index;
            return;
        }
        // What was found for the text before stays if it still fits, so that rows don't flicker while typing.
        let query = &self.query;
        self.hits
            .retain_mut(|hit| match query.fit(hit.name(), folder_of(&hit.path)) {
                Some(fit) => {
                    hit.points = file_points(fit, depth(&hit.path), hit.name());
                    true
                }
                None => false,
            });
        self.answered = false;
        let points = self.learned.points(&self.query, self.now);
        let chosen: HashMap<String, i32> = points
            .into_iter()
            .filter_map(|(key, points)| Some((key.strip_prefix("file:")?.to_string(), points)))
            .collect();
        for hit in &mut self.hits {
            hit.points += chosen.get(&hit.path).copied().unwrap_or(0);
        }
        effects.push(Effect::AskFiles {
            request: self.request,
            query: self.query.clone(),
            chosen,
        });
    }

    fn windows_changed(&mut self) {
        let is_there = |id: &u64| self.windows.iter().any(|w| w.id == *id);
        let active = self.windows.iter().find(|w| w.active).map(|w| w.id);
        self.last_active = active.or(self.last_active.filter(is_there));
        if self.front.is_some() && !self.front.as_ref().is_some_and(is_there) {
            self.front = None;
            self.commands.clear();
        }
        self.rebuild();
    }

    fn go(&mut self, by: i32) {
        let rows = self.rows.len() as i64;
        if rows > 0 {
            self.at = (self.at as i64 + i64::from(by)).rem_euclid(rows) as usize;
            self.moved = true;
        }
    }

    /// The file or folder in a row.
    pub fn file_in(&self, row: usize) -> Option<&str> {
        let row = self.rows.get(row)?;
        match &row.act {
            Act::Open { files, .. } if matches!(row.kind, Kind::File | Kind::Folder) => {
                files.first().map(String::as_str)
            }
            _ => None,
        }
    }

    /// Explorer opens the folder that something is in, and selects it there.
    fn show_place(&mut self, row: usize, effects: &mut Vec<Effect>) {
        let Some(file) = self.file_in(row).filter(|_| self.open) else {
            return;
        };
        let files = vec![format!("doma:explorer/show/{file}")];
        self.close(effects);
        effects.push(Effect::Open {
            app: "explorer".into(),
            files,
            name: "Doma Explorer".into(),
        });
    }

    fn choose(&mut self, row: Option<usize>, effects: &mut Vec<Effect>) {
        if !self.open {
            return;
        }
        let there = self.rows.get(row.unwrap_or(self.at));
        if row.is_none() && !self.moved && !self.eager {
            // Files are on their way, and they fit better than what is there: nothing, or a far-fetched guess.
            let good = Kind::File.points() + Fit::Start.points();
            let waits = !self.answered || (there.is_none() && !self.complete);
            if waits && !self.query.is_empty() && there.is_none_or(|row| row.points < good) {
                self.eager = true;
                return;
            }
        }
        let Some(row) = there.cloned() else {
            return;
        };
        if let Some(key) = &row.key {
            self.learned.choose(&self.query, key, self.now);
        }
        // Search goes away first, so that the focus is back where it was when something opens.
        self.close(effects);
        effects.push(match row.act {
            Act::Open { app, files } => Effect::Open {
                // What would be missing is the app that shows it.
                name: match row.kind {
                    Kind::Setting if app == "settings" => CONTROL_PANEL.into(),
                    Kind::Entry => "Doma Keys".into(),
                    // A tab of another window, and its name is beside it.
                    Kind::Setting => row.detail,
                    _ => row.name,
                },
                app,
                files,
            },
            Act::Show(window) => Effect::ShowWindow(window),
            Act::Run(window, command) => Effect::RunCommand { window, command },
            Act::Copy(text) => Effect::Copy(text),
        });
    }

    /// Finds everything again. The chosen row stays chosen if the owner has chosen it.
    fn rebuild(&mut self) {
        if !self.open {
            return;
        }
        let chosen = self
            .rows
            .get(self.at)
            .filter(|_| self.moved)
            .map(|row| row.act.clone());
        self.rows = if self.query.is_empty() {
            self.first_apps()
        } else {
            self.find()
        };
        let again = chosen.and_then(|act| self.rows.iter().position(|row| row.act == act));
        self.moved = again.is_some();
        self.at = again.unwrap_or(0);
    }

    /// Before anything is typed: what was opened most, then the apps in the profile, then Doma's own.
    fn first_apps(&self) -> Vec<Row> {
        const THEN: &[&str] = &["explorer", "terminal", "software", "settings"];
        let points = self.learned.points(&self.query, self.now);
        let points_of = |app: &App| points.get(format!("app:{}", app.id).as_str()).copied();
        let mut used: Vec<(&App, i32)> = self
            .apps
            .shown()
            .filter_map(|app| Some((app, points_of(app)?)))
            .collect();
        used.sort_by_key(|(_, points)| std::cmp::Reverse(*points));
        let named = self.own_choice.iter().map(String::as_str);
        let others = named
            .chain(THEN.iter().copied())
            .filter_map(|name| self.apps.find(name).filter(|app| !app.hidden));
        let mut rows: Vec<Row> = Vec::new();
        for app in used.iter().map(|(app, _)| *app).chain(others) {
            let row = app_row(app, 0, Vec::new());
            if rows.len() < FIRST && rows.iter().all(|r| r.key != row.key) {
                rows.push(row);
            }
        }
        rows
    }

    fn find(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        rows.extend(self.sum());
        self.find_apps(&mut rows);
        self.find_windows(&mut rows);
        self.find_settings(&mut rows);
        self.find_tabs(&mut rows);
        self.find_commands(&mut rows);
        self.find_entries(&mut rows);
        let points = self.learned.points(&self.query, self.now);
        for row in &mut rows {
            let key = row.key.as_deref();
            row.points += key.and_then(|key| points.get(key)).copied().unwrap_or(0);
        }
        // Files come with these points already.
        rows.extend(self.hits.iter().map(|hit| self.file_row(hit)));
        rows.sort_by_key(|row| (std::cmp::Reverse(row.points), row.kind));
        in_groups(rows)
    }

    fn sum(&self) -> Option<Row> {
        let answer = sum::answer(&self.typed, self.notation)?;
        Some(Row {
            kind: Kind::Sum,
            picture: Picture::look("sum"),
            name: answer.text,
            marks: Vec::new(),
            detail: answer.asked,
            temporary: false,
            act: Act::Copy(answer.copy),
            key: None,
            points: Kind::Sum.points(),
        })
    }

    fn find_apps(&self, rows: &mut Vec<Row>) {
        for app in self.apps.shown() {
            if let Some(fit) = self.fit(&app.name, "", &app.words, true) {
                let points = Kind::App.points() + fit.points();
                rows.push(app_row(app, points, self.query.marks(&app.name)));
            }
        }
    }

    fn find_windows(&self, rows: &mut Vec<Row>) {
        for window in self.windows.iter().filter(|window| !window.dialog) {
            let app = self.apps.find(&window.app);
            let app_name = match app {
                Some(app) => app.name.clone(),
                None => capital(window.app.rsplit('.').next().unwrap_or_default()),
            };
            let title = match one_line(&window.title) {
                title if title.is_empty() => app_name.clone(),
                title => title,
            };
            let by_title = self.query.fit(&title, &app_name);
            // The windows of an app are found by its name, right after the app itself.
            let by_app = self.query.fit(&app_name, "").map(|fit| fit.max(Fit::Start));
            let Some(fit) = by_title.into_iter().chain(by_app).min() else {
                continue;
            };
            rows.push(Row {
                kind: Kind::Window,
                picture: app.map_or_else(|| Picture::look("app"), |app| app.picture.clone()),
                marks: self.query.marks(&title),
                detail: if app_name == title {
                    String::new()
                } else {
                    app_name
                },
                name: title,
                temporary: false,
                act: Act::Show(window.id),
                key: Some(format!("window:{}", window.app)),
                points: Kind::Window.points() + fit.points(),
            });
        }
    }

    fn find_settings(&self, rows: &mut Vec<Row>) {
        for place in PLACES {
            let page = place.page_name();
            let Some(fit) = self.fit(
                place.title,
                // Its old name still leads there.
                &format!("{CONTROL_PANEL} Settings {page}"),
                place.words,
                true,
            ) else {
                continue;
            };
            // “Monitor” on its own names the display. It also finds Build Monitor.
            let fit = if (place.page, place.place) == ("display", "settings")
                && self.query.fit("monitor", "") == Some(Fit::Exact)
            {
                Fit::Exact
            } else {
                fit
            };
            rows.push(Row {
                kind: Kind::Setting,
                picture: Picture::look(place.page),
                name: place.title.into(),
                marks: self.query.marks(place.title),
                detail: if place.place.is_empty() {
                    CONTROL_PANEL.into()
                } else {
                    format!("{CONTROL_PANEL}, {page}")
                },
                temporary: false,
                act: Act::Open {
                    app: "settings".into(),
                    files: vec![place.address()],
                },
                key: Some(format!("setting:{}/{}", place.page, place.place)),
                points: Kind::Setting.points() + fit.points(),
            });
        }
    }

    /// Tabs of other windows than Control Panel.
    fn find_tabs(&self, rows: &mut Vec<Row>) {
        for tab in TABS {
            let Some(app) = self.apps.find(tab.app) else {
                continue;
            };
            let Some(fit) = self.fit(tab.name, &app.name, tab.words, true) else {
                continue;
            };
            rows.push(Row {
                kind: Kind::Setting,
                picture: app.picture.clone(),
                name: tab.name.into(),
                marks: self.query.marks(tab.name),
                detail: app.name.clone(),
                temporary: false,
                act: Act::Open {
                    app: tab.app.into(),
                    files: vec![tab.address.into()],
                },
                key: Some(format!("setting:{}", tab.address)),
                points: Kind::Setting.points() + fit.points(),
            });
        }
    }

    fn find_entries(&self, rows: &mut Vec<Row>) {
        for entry in &self.entries {
            let Some(fit) = self.query.fit(&entry.name, &entry.about) else {
                continue;
            };
            rows.push(Row {
                kind: Kind::Entry,
                picture: Picture::look(entry.picture),
                name: entry.name.clone(),
                marks: self.query.marks(&entry.name),
                detail: entry.about.clone(),
                temporary: false,
                act: Act::Open {
                    app: "keys".into(),
                    files: entry.words.clone(),
                },
                // A list of what somebody signs in to must not lie in the home folder.
                key: None,
                points: Kind::Entry.points() + fit.points(),
            });
        }
    }

    fn find_commands(&self, rows: &mut Vec<Row>) {
        let Some(front) = self
            .front
            .and_then(|id| self.windows.iter().find(|w| w.id == id))
        else {
            return;
        };
        let app = self.apps.find(&front.app);
        let app_name = app.map_or(front.app.as_str(), |app| app.name.as_str());
        for command in &self.commands {
            let name = command.name.trim_end_matches('…').trim_end();
            let detail = match command.menu.as_str() {
                "" => app_name.to_string(),
                menu => format!("{app_name}, {menu}"),
            };
            if let Some(fit) = self.query.fit(name, &detail) {
                rows.push(Row {
                    kind: Kind::Command,
                    picture: app.map_or_else(|| Picture::look("app"), |app| app.picture.clone()),
                    name: name.into(),
                    marks: self.query.marks(name),
                    detail,
                    temporary: false,
                    act: Act::Run(front.id, command.id.clone()),
                    key: Some(format!("command:{}/{}", front.app, command.id)),
                    points: Kind::Command.points() + fit.points(),
                });
            }
        }
    }

    fn file_row(&self, hit: &Hit) -> Row {
        let name = hit.name().to_string();
        // A file lasts as long as the folder it is in.
        let lasting = if hit.folder {
            &hit.path
        } else {
            parent(&hit.path)
        };
        Row {
            kind: if hit.folder { Kind::Folder } else { Kind::File },
            picture: Picture::look(match (hit.folder, parent(&hit.path)) {
                (true, "~") => icon_in_home(&name),
                (true, _) => "folder",
                (false, _) => picture_of(&name),
            }),
            marks: self.query.marks(&name),
            detail: match folder_of(&hit.path) {
                "" => "Home".into(),
                folder => folder.into(),
            },
            // Without the profile, nobody knows. Then nothing is claimed.
            temporary: self
                .keep
                .as_ref()
                .is_some_and(|keep| folder_state(keep, lasting) == FolderState::Temporary),
            // Explorer opens a folder itself, and knows which app opens what.
            act: Act::Open {
                app: "explorer".into(),
                files: vec![hit.path.clone()],
            },
            key: Some(format!("file:{}", hit.path)),
            points: hit.points,
            name,
        }
    }

    /// How well something with several names fits. `near` allows a slip of the finger.
    fn fit(&self, name: &str, place: &str, words: &[impl AsRef<str>], near: bool) -> Option<Fit> {
        let fit = self.query.fit(name, place);
        if fit.is_some_and(|fit| fit < Fit::Alias) {
            return fit;
        }
        if self.query.fits_alias(words) {
            return Some(Fit::Alias);
        }
        fit.or_else(|| (near && self.query.is_near(name)).then_some(Fit::Near))
    }
}

/// The best row, and below it the others in groups. The group with the best row comes first, and what doesn't fit into the
/// window is left out.
fn in_groups(sorted: Vec<Row>) -> Vec<Row> {
    let mut rows = sorted.into_iter();
    let Some(best) = rows.next() else {
        return Vec::new();
    };
    let mut lines = 2;
    let mut groups: Vec<Vec<Row>> = Vec::new();
    for row in rows {
        let own = groups
            .iter_mut()
            .find(|group| group[0].kind.group() == row.kind.group());
        lines += if own.is_some() { 1 } else { 2 };
        if lines > LINES {
            break;
        }
        match own {
            Some(group) => group.push(row),
            None => groups.push(vec![row]),
        }
    }
    std::iter::once(best)
        .chain(groups.into_iter().flatten())
        .collect()
}

fn app_row(app: &App, points: i32, marks: Vec<Range<usize>>) -> Row {
    Row {
        kind: Kind::App,
        picture: app.picture.clone(),
        name: app.name.clone(),
        marks,
        detail: String::new(),
        temporary: false,
        act: Act::Open {
            app: app.id.clone(),
            files: Vec::new(),
        },
        key: Some(format!("app:{}", app.id)),
        points,
    }
}

/// `~/Projects/film` for `~/Projects/film/robot.blend`
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("~", |(parent, _)| parent)
}

/// `Projects/film` for `~/Projects/film/robot.blend`, and nothing for what is right in the home folder.
fn folder_of(path: &str) -> &str {
    parent(path).strip_prefix("~/").unwrap_or_default()
}

/// How many folders below the home folder.
fn depth(path: &str) -> usize {
    path.matches('/').count().saturating_sub(1)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => "App".into(),
    }
}

/// The drawing for a file, by its name.
fn picture_of(name: &str) -> &'static str {
    use kinds::Kind;
    match kind_of(name, false) {
        Kind::Folder => "folder",
        Kind::Text => "text",
        Kind::Settings => "toml",
        Kind::Image => "image",
        Kind::Video => "video",
        Kind::Audio => "audio",
        Kind::Table => "table",
        Kind::Pdf => "pdf",
        Kind::Document => "document",
        Kind::Slides => "slides",
        Kind::Model => "model",
        Kind::Archive => "archive",
        Kind::Key => "key-file",
        Kind::Font => "font",
        Kind::Program => "program",
        Kind::Disk => "disk-image",
        Kind::Other => "file",
    }
}

#[cfg(test)]
mod tests;
