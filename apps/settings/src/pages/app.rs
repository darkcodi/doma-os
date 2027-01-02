//! The properties of apps: where one is from, and everything that it may do. Each app has a window of its own. What is changed there
//! counts with **OK** or **Apply**, as in every property sheet, and [`Draft`] holds it until then.

use super::permissions::change_for;
use super::permissions::lines::{About, Said, choices};
use crate::chooser::{Chooser, Listed, Wanted};
use crate::desk::Desk;
use crate::faces::{Faces, Found};
use crate::folders::Folders;
use crate::page::{Cx, Page, Watch, Wish};
use crate::places;
use crate::program::{Here, Numbers, Program, Programs, shown};
use crate::service::Fault;
use crate::view;
use doma_limits::Limits;
use doma_permission_windows::rules::{address_in, lasting};
use doma_permission_windows::{Draft, Permissions as Service, Problem, words};
use doma_permissions::{App, Change, From, Kind, Level, May, written};
use doma_taskbar::model::apps::Catalog;
use doma_toolkit::{Columns, Event, View, ViewCx, WindowSpec};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// What it is and where its program is.
    #[default]
    General,
    /// What it may do.
    Permissions,
}

/// Every app has both.
pub const TABS: [Tab; 2] = [Tab::General, Tab::Permissions];

/// What they are called in an address: `doma:settings/app/firefox?permissions`. The last three open a list, too. They were tabs once, and
/// `general` was the first one, with the permissions. The permission service still says so.
const KEYS: [(&str, Tab, Option<Kind>); 6] = [
    ("app", Tab::General, None),
    ("permissions", Tab::Permissions, None),
    ("general", Tab::Permissions, None),
    ("internet", Tab::Permissions, Some(Kind::Internet)),
    ("folders", Tab::Permissions, Some(Kind::Folders)),
    ("programs", Tab::Permissions, Some(Kind::Programs)),
];

type Spot = (Tab, Option<Kind>);

fn spot(key: &str) -> Option<Spot> {
    let known = KEYS.iter().find(|(name, ..)| *name == key);
    known.map(|(_, tab, list)| (*tab, *list))
}

impl Tab {
    pub fn title(self) -> &'static str {
        match self {
            Tab::General => "General",
            Tab::Permissions => "Permissions",
        }
    }
}

pub fn is_domas(app: &str) -> bool {
    Catalog::own(app).is_some()
}

pub enum Msg {
    /// The answers may be different.
    Changed,
    Read(String, Result<Box<App>, Problem>),
    Found(Found),
    /// What there is to know about the program.
    Looked(String, Box<Program>),
    /// What took longer.
    Counted(String, Numbers),
    Shown(String, Result<(), Fault>),
    Done(String, Result<bool, Problem>),
    Restarted(String, Result<(), Problem>),
    Listed(String, Listed),
}

/// A line in one of the lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub about: About,
    pub what: String,
    /// Only for programs.
    pub from: String,
    pub said: Said,
    pub for_now: bool,
    pub last: Option<i64>,
}

impl Row {
    pub fn answer(&self) -> String {
        match self.for_now {
            true => format!("{}, for now", self.said.words()),
            false => self.said.words().into(),
        }
    }
}

/// The small window that changes a line, or adds one for a file that was just chosen.
pub struct Small {
    pub about: About,
    pub answer: usize,
    pub problem: Option<String>,
}

/// The window of one app.
#[derive(Default)]
pub struct Sheet {
    /// What its windows and messages go by: the ID of the app, and for the window of a process that nobody has recognized, its number, too.
    pub key: String,
    pub app: String,
    /// The process whose window says that it belongs to the app. Whether that is true is known once somebody has looked.
    process: Option<u32>,
    /// It isn't. This window is about that program then.
    pub is_stranger: bool,
    pub tab: Tab,
    /// The right whose list is open in a window of its own.
    pub list: Option<Kind>,
    /// `None` until somebody has looked.
    pub program: Option<Program>,
    pub numbers: Numbers,
    looked: bool,
    /// `None` until the service has answered.
    pub draft: Option<Draft>,
    /// The lines of the three lists: addresses, files and folders, programs.
    rows: [Vec<Row>; 3],
    selected: [Option<About>; 3],
    pub columns: [Option<Columns>; 3],
    /// The address in the field.
    pub typed: String,
    pub typed_problem: Option<String>,
    pub small: Option<Small>,
    pub chooser: Option<Chooser>,
    /// What didn't work.
    pub trouble: Option<String>,
    /// The changes are on their way.
    pub busy: bool,
    /// It closes when they have arrived.
    closing: bool,
    /// The app runs and has to be started again.
    pub restart: bool,
    reading: bool,
    again: bool,
    /// Changes of a window that was open when Control Panel was replaced.
    brought: Vec<Change>,
}

impl Sheet {
    fn new(app: &str, process: Option<u32>) -> Sheet {
        Sheet {
            key: match process {
                Some(process) => format!("{app}?{process}"),
                None => app.into(),
            },
            app: app.into(),
            process,
            ..Sheet::default()
        }
    }

    /// The list that shows: 0 has the addresses, 1 the files and folders, 2 the programs.
    pub fn list(&self) -> Option<usize> {
        match self.list? {
            Kind::Internet => Some(0),
            Kind::Folders => Some(1),
            Kind::Programs => Some(2),
            _ => None,
        }
    }

    /// The lines of the list that shows.
    pub fn rows(&self) -> &[Row] {
        self.list().map_or(&[], |list| &self.rows[list])
    }

    pub fn at(&self) -> Option<usize> {
        let about = self.selected[self.list()?].as_ref()?;
        self.rows().iter().position(|row| row.about == *about)
    }

    pub fn row(&self) -> Option<&Row> {
        self.rows().get(self.at()?)
    }

    pub fn is_changed(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::is_changed)
    }

    /// Whether single answers count. A legacy app may still use the owner's home.
    pub fn is_limited(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| !draft.app().everything)
    }

    /// What one of Doma's own apps gives up by itself each time it opens.
    pub fn limits(&self) -> Option<&'static Limits> {
        doma_limits::of(&self.app).filter(|_| !self.is_stranger)
    }

    pub fn level(&self, kind: Kind) -> Level {
        let is_given_up = self.limits().is_some_and(|limits| match kind {
            Kind::Internet | Kind::Home => true,
            Kind::Programs => !limits.opens_others,
            _ => false,
        });
        if is_given_up {
            return Level::No;
        }
        self.draft
            .as_ref()
            .map_or(kind.at_first(), |draft| lasting(draft.app(), kind))
    }

    pub fn own_programs(&self) -> Level {
        match &self.draft {
            Some(draft) if !draft.app().everything => draft.app().own_programs(),
            _ => Level::Yes,
        }
    }

    pub fn select(&mut self, at: Option<usize>) {
        let about = at
            .and_then(|at| self.rows().get(at))
            .map(|row| row.about.clone());
        if let Some(tab) = self.list() {
            self.selected[tab] = about;
        }
    }

    pub fn choices(&self) -> Vec<Said> {
        self.small
            .as_ref()
            .map_or_else(Vec::new, |small| choices(&small.about))
    }

    /// Makes the lines anew.
    fn work_out(&mut self, faces: &Faces) {
        let Some(app) = self.draft.as_ref().map(Draft::app) else {
            return;
        };
        let level = |allow: bool| Said::Level(if allow { Level::Yes } else { Level::No });
        let addresses = app.addresses.iter().map(|line| Row {
            about: About::Address(line.address.clone()),
            what: words::plain(&line.address),
            from: String::new(),
            said: level(line.allow),
            for_now: line.until_closed,
            last: line.last_used,
        });
        let files = app.files.iter().map(|line| Row {
            about: About::File {
                path: line.path.clone(),
                is_folder: line.is_folder,
            },
            what: words::place(&line.path),
            from: String::new(),
            said: Said::May(line.may),
            for_now: line.until_closed,
            last: line.last_used,
        });
        let name = faces.name(app);
        let programs = app.programs.iter().map(|line| {
            let (own, usual) = match line.from {
                From::App => (true, app.own_programs()),
                From::YourApps => (false, lasting(app, Kind::Programs)),
            };
            let known = faces.name_of(&line.program).filter(|_| !own);
            Row {
                about: About::Program(line.program.clone(), line.from),
                what: known.unwrap_or_else(|| words::plain(&line.program)),
                from: if own {
                    name.clone()
                } else {
                    "Your apps".into()
                },
                // Nobody has decided about it, and what counts for all of them counts for it.
                said: Said::Level(line.answer.unwrap_or(usual)),
                for_now: line.until_closed,
                last: line.last_started,
            }
        });
        let opens = app.open_with.iter().map(|line| Row {
            about: About::OpenWith(line.program.clone()),
            what: super::permissions::lines::open_with(faces, &line.program),
            from: "Your apps".into(),
            said: Said::Level(app.open_level(&line.program)),
            for_now: line.until_closed,
            last: line.last_started,
        });
        self.rows = [
            addresses.collect(),
            files.collect(),
            programs.chain(opens).collect(),
        ];
        for (rows, columns) in self.rows.iter_mut().zip(&self.columns) {
            let sort = columns.as_ref().and_then(Columns::sort);
            let (column, backwards) = sort.unwrap_or(("what", false));
            rows.sort_by_cached_key(|row| {
                // `*.blender.org` stands where people look for it.
                let what = row.what.trim_start_matches("*.").to_lowercase();
                match column {
                    "last" => (row.last.unwrap_or(i64::MIN), String::new(), what),
                    "from" => (0, row.from.to_lowercase(), what),
                    "answer" => (0, row.answer(), what),
                    _ => (0, what, String::new()),
                }
            });
            if backwards {
                rows.reverse();
            }
        }
    }
}

pub struct Properties {
    service: Arc<dyn Service>,
    pub faces: Faces,
    programs: Arc<dyn Programs>,
    folders: Folders,
    /// The one that somebody asked for last is at the end.
    sheets: Vec<Sheet>,
    watch: Option<Watch>,
}

/// The windows of an app: `app.of:firefox` for its properties. Every key begins with that of the page.
pub const OF: &str = "app.of:";
/// A list of its own, where **Permissions** has a button for it.
pub const LIST: &str = "app.list:";
pub const SMALL: &str = "app.small:";
pub const CHOOSER: &str = "app.choose:";
pub const AGAIN: &str = "app.restart:";

impl Properties {
    pub fn new(service: Arc<dyn Service>, faces: Faces, folders: Folders) -> Properties {
        let programs = Here::new(faces.places().clone());
        Properties {
            service,
            faces,
            programs: Arc::new(programs),
            folders,
            sheets: Vec::new(),
            watch: None,
        }
    }

    /// The same with facts from somewhere else.
    pub fn with_programs(self, programs: Arc<dyn Programs>) -> Properties {
        Properties { programs, ..self }
    }

    pub fn sheets(&self) -> &[Sheet] {
        &self.sheets
    }

    pub fn sheet(&self, key: &str) -> Option<&Sheet> {
        self.sheets.iter().find(|sheet| sheet.key == key)
    }

    pub fn sheet_mut(&mut self, key: &str) -> Option<&mut Sheet> {
        self.sheets.iter_mut().find(|sheet| sheet.key == key)
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    /// What never runs in a room: one of Doma's own apps, a part of the system, or a program that nobody opened as an app.
    pub fn is_free(&self, sheet: &Sheet) -> bool {
        sheet.is_stranger || is_domas(&sheet.app) || self.faces.is_of_the_system(&sheet.app)
    }

    /// What people call the app.
    pub fn name(&self, sheet: &Sheet) -> String {
        if sheet.is_stranger {
            return self.name_of_stranger(sheet);
        }
        if let Some(own) = Catalog::own(&sheet.app) {
            return own.name;
        }
        match &sheet.draft {
            Some(draft) => self.faces.name(draft.app()),
            None => {
                let known = self.faces.name_of(&sheet.app);
                known.unwrap_or_else(|| words::plain(&sheet.app))
            }
        }
    }

    /// What the window says that it belongs to, as on its button in the taskbar. If it says nothing, the name of the file.
    fn name_of_stranger(&self, sheet: &Sheet) -> String {
        if !sheet.app.is_empty() {
            let known = self.faces.name_of(&sheet.app);
            return known.unwrap_or_else(|| Catalog::default().of_window(&sheet.app).name);
        }
        let path = sheet.program.as_ref();
        let path = path.and_then(|program| program.path.as_ref().ok());
        let name = path.and_then(|path| Some(shown(Path::new(path.file_name()?))));
        words::plain(&name.unwrap_or_else(|| "App".into()))
    }

    // Reading.

    fn read(&mut self, key: &str, cx: &mut Cx<Msg>) {
        let programs = self.programs.clone();
        let Some(sheet) = self.sheets.iter_mut().find(|sheet| sheet.key == key) else {
            return;
        };
        let (key, app, process) = (key.to_owned(), sheet.app.clone(), sheet.process);
        if !std::mem::replace(&mut sheet.looked, true) {
            let (key, app) = (key.clone(), app.clone());
            cx.block(move || Msg::Looked(key, Box::new(programs.look(&app, process))));
        }
        if sheet.is_stranger || is_domas(&app) {
            let own = App {
                app,
                decided: true,
                everything: true,
                ..App::default()
            };
            return self.has_read(&key, Ok(Box::new(own)), cx);
        }
        // The answers of an app say nothing about a window that may not be its own.
        if process.is_some() && sheet.program.is_none() {
            return;
        }
        if sheet.reading {
            sheet.again = true;
            return;
        }
        sheet.reading = true;
        let asked = self.service.app(app);
        cx.ask(async move { Msg::Read(key, asked.await.map(Box::new)) });
    }

    /// The program is found. The rest takes longer.
    fn has_looked(&mut self, key: &str, program: Program, cx: &mut Cx<Msg>) {
        let programs = self.programs.clone();
        let Some(sheet) = self.sheet_mut(key) else {
            return;
        };
        let was_unsure = sheet.process.is_some();
        sheet.is_stranger = was_unsure && !program.is_apps;
        sheet.program = Some(program.clone());
        let counted = key.to_owned();
        cx.block(move || Msg::Counted(counted, programs.count(&program)));
        if was_unsure {
            self.read(key, cx);
        }
    }

    fn read_all(&mut self, cx: &mut Cx<Msg>) {
        let all: Vec<String> = self.sheets.iter().map(|sheet| sheet.key.clone()).collect();
        all.iter().for_each(|key| self.read(key, cx));
    }

    fn has_read(&mut self, id: &str, read: Result<Box<App>, Problem>, cx: &mut Cx<Msg>) {
        if let Ok(app) = &read
            && let Some(look) = self.faces.look_for(std::slice::from_ref(app))
        {
            cx.block(move || Msg::Found(look()));
        }
        let faces = &self.faces;
        let Some(sheet) = self.sheets.iter_mut().find(|sheet| sheet.key == id) else {
            return;
        };
        sheet.reading = false;
        match read {
            Ok(app) => {
                // Its ID is the one that was asked for, whatever the answer says.
                let app = App {
                    app: sheet.app.clone(),
                    ..*app
                };
                match &mut sheet.draft {
                    Some(draft) => draft.read_again(app),
                    None => sheet.draft = Some(Draft::new(app)),
                }
                if let Some(draft) = &mut sheet.draft {
                    for change in std::mem::take(&mut sheet.brought) {
                        // What can't be any more was changed by somebody else.
                        let _ = draft.change(change);
                    }
                }
                sheet.trouble = None;
                sheet.work_out(faces);
            }
            Err(Problem(why)) => sheet.trouble = Some(why),
        }
        if std::mem::take(&mut sheet.again) {
            self.read(id, cx);
        }
    }

    // What somebody does.

    /// **Open in Explorer**
    pub fn show_file(&self, app: &str, file: PathBuf, cx: &mut Cx<Msg>) {
        let (app, shown) = (app.to_owned(), self.programs.show(file));
        cx.ask(async move { Msg::Shown(app, shown.await) });
    }

    /// Opens the window of an app, or brings it to the front. With the number of a process, it is about a window that says it belongs to
    /// this app.
    fn open(&mut self, app: &str, spot: Option<Spot>, process: Option<u32>, cx: &mut Cx<Msg>) {
        let unsure = process.filter(|process| !self.programs.is_surely(app, *process));
        let new = Sheet::new(app, unsure);
        let key = new.key.clone();
        let there = self.sheets.iter().position(|sheet| sheet.key == key);
        let mut sheet = there.map_or(new, |at| self.sheets.remove(at));
        if let Some((tab, list)) = spot {
            (sheet.tab, sheet.list) = (tab, list);
        }
        self.sheets.push(sheet);
        if there.is_none() {
            self.read(&key, cx);
        }
        cx.wish(Wish::Raise(format!("{OF}{key}")));
    }

    pub fn close(&mut self, key: &str) {
        self.sheets.retain(|sheet| sheet.key != key);
    }

    /// Changes something in a window. `false`, and the reason, if it can't be.
    pub fn change(&mut self, app: &str, change: Change) -> Result<(), String> {
        let faces = &self.faces;
        let sheet = self.sheets.iter_mut().find(|sheet| sheet.key == app);
        let Some(sheet) = sheet else {
            return Ok(());
        };
        if let Some(draft) = &mut sheet.draft {
            draft.change(change)?;
            sheet.work_out(faces);
        }
        Ok(())
    }

    pub fn set_columns(&mut self, app: &str, columns: Columns) {
        let faces = &self.faces;
        let sheet = self.sheets.iter_mut().find(|sheet| sheet.key == app);
        if let Some(sheet) = sheet
            && let Some(tab) = sheet.list()
        {
            sheet.columns[tab] = Some(columns);
            sheet.work_out(faces);
        }
    }

    /// **Allow** and **Don't allow** beside the field for an address.
    pub fn add_address(&mut self, app: &str, allow: bool) {
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        let typed = address_in(&sheet.typed).to_owned();
        let level = if allow { Level::Yes } else { Level::No };
        let known = sheet.draft.as_ref().map(Draft::app);
        let about = About::Address(typed);
        let change = change_for(known, Kind::Internet, about, Said::Level(level));
        let done = self.change(app, change);
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        match done {
            Ok(()) => {
                sheet.typed.clear();
                sheet.typed_problem = None;
                // The new one is the last of the app, wherever it stands in the list.
                let new = sheet.draft.as_ref().and_then(|d| d.app().addresses.last());
                sheet.selected[0] = new.map(|new| About::Address(new.address.clone()));
            }
            Err(why) => sheet.typed_problem = Some(why),
        }
    }

    /// **Allow**, **Don't allow** and **Ask me** below the list of programs.
    pub fn answer_program(&mut self, app: &str, level: Level) {
        let Some(sheet) = self.sheet(app) else { return };
        let known = sheet.draft.as_ref().map(Draft::app);
        if let Some(row) = sheet.row() {
            let said = Said::Level(level);
            let change = change_for(known, Kind::Programs, row.about.clone(), said);
            let _ = self.change(app, change);
        }
    }

    pub fn change_row(&mut self, app: &str) {
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        if let Some(row) = sheet.row().cloned() {
            let answer = choices(&row.about)
                .iter()
                .position(|said| *said == row.said);
            sheet.small = Some(Small {
                about: row.about,
                answer: answer.unwrap_or(0),
                problem: None,
            });
        }
    }

    pub fn remove_row(&mut self, app: &str) {
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        let (Some(at), Some(row)) = (sheet.at(), sheet.row().cloned()) else {
            return;
        };
        let change = match row.about {
            About::Address(address) => Change::RemoveAddress { address },
            About::File { path, .. } => Change::RemoveFile { path },
            _ => return,
        };
        let _ = self.change(app, change);
        if let Some(sheet) = self.sheet_mut(app) {
            // The next one is selected, so that several can go one after the other.
            let last = sheet.rows().len().checked_sub(1);
            sheet.select(last.map(|last| at.min(last)));
        }
    }

    pub fn finish_small(&mut self, app: &str) {
        let Some(sheet) = self.sheet(app) else { return };
        let Some(small) = &sheet.small else { return };
        let Some(said) = choices(&small.about).get(small.answer).copied() else {
            return;
        };
        let kind = match small.about {
            About::Address(_) => Kind::Internet,
            _ => Kind::Folders,
        };
        let about = small.about.clone();
        let known = sheet.draft.as_ref().map(Draft::app);
        let change = change_for(known, kind, about.clone(), said);
        let done = self.change(app, change);
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        match (done, &mut sheet.small) {
            (Ok(()), _) => {
                sheet.small = None;
                if let Some(tab) = sheet.list() {
                    sheet.selected[tab] = Some(about);
                }
            }
            (Err(why), Some(small)) => small.problem = Some(why),
            _ => {}
        }
    }

    // Choosing a file or a folder.

    pub fn browse(&mut self, app: &str, folder: bool, cx: &mut Cx<Msg>) {
        let wanted = if folder { Wanted::Folder } else { Wanted::File };
        let home = self.folders.home.clone();
        let id = app.to_owned();
        let chooser = Chooser::new(wanted, home, cx, move |listed| {
            Msg::Listed(id.clone(), listed)
        });
        if let Some(sheet) = self.sheet_mut(app) {
            sheet.chooser = Some(chooser);
        }
    }

    pub fn up(&mut self, app: &str, cx: &mut Cx<Msg>) {
        let id = app.to_owned();
        if let Some(chooser) = self.sheet_mut(app).and_then(|sheet| sheet.chooser.as_mut()) {
            chooser.up(cx, move |listed| Msg::Listed(id.clone(), listed));
        }
    }

    pub fn pick(&mut self, app: &str, path: &Path, cx: &mut Cx<Msg>) {
        let (id, home) = (app.to_owned(), self.folders.home.clone());
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        let Some(chooser) = &mut sheet.chooser else {
            return;
        };
        let is_folder = chooser.wanted == Wanted::Folder;
        let wrap = move |listed| Msg::Listed(id.clone(), listed);
        let Some(path) = chooser.choose(path, cx, wrap) else {
            return;
        };
        let Some(path) = written(&path, &home) else {
            let why = "This name can't be written down, so no app can get it here.";
            return chooser.refuse(why.into());
        };
        sheet.chooser = None;
        // What it may already is chosen, and reading otherwise.
        let known = sheet
            .rows()
            .iter()
            .find_map(|row| match (&row.about, row.said) {
                (About::File { path: known, .. }, Said::May(may)) if *known == path => Some(may),
                _ => None,
            });
        let about = About::File { path, is_folder };
        let known = Said::May(known.unwrap_or(May::Read));
        sheet.small = Some(Small {
            answer: choices(&about)
                .iter()
                .position(|said| *said == known)
                .unwrap_or(0),
            about,
            problem: None,
        });
    }

    // OK and Apply.

    pub fn apply(&mut self, app: &str, close: bool, cx: &mut Cx<Msg>) {
        let service = self.service.clone();
        let Some(sheet) = self.sheet_mut(app).filter(|sheet| !sheet.busy) else {
            return;
        };
        let changes = sheet
            .draft
            .as_ref()
            .map_or(&[][..], Draft::changes)
            .to_vec();
        if changes.is_empty() {
            if close {
                self.close(app);
            }
            return;
        }
        (sheet.busy, sheet.closing) = (true, close);
        let (id, done) = (app.to_owned(), service.change(sheet.app.clone(), changes));
        cx.ask(async move { Msg::Done(id, done.await) });
    }

    fn done(&mut self, app: &str, done: Result<bool, Problem>, cx: &mut Cx<Msg>) {
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        sheet.busy = false;
        let closing = std::mem::take(&mut sheet.closing);
        match done {
            Ok(runs) => {
                if let Some(draft) = &mut sheet.draft {
                    draft.applied();
                }
                sheet.trouble = None;
                sheet.restart = runs;
                // The question comes first.
                sheet.closing = closing && runs;
                if closing && !runs {
                    return self.close(app);
                }
                self.read(app, cx);
            }
            Err(Problem(why)) => sheet.trouble = Some(why),
        }
    }

    pub fn answer_restart(&mut self, app: &str, now: bool, cx: &mut Cx<Msg>) {
        let service = self.service.clone();
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        let done = now.then(|| service.restart(sheet.app.clone()));
        sheet.restart = false;
        match done {
            Some(done) => {
                let id = app.to_owned();
                cx.ask(async move { Msg::Restarted(id, done.await) });
            }
            None if sheet.closing => self.close(app),
            None => {}
        }
    }

    fn restarted(&mut self, app: &str, done: Result<(), Problem>) {
        let Some(sheet) = self.sheet_mut(app) else {
            return;
        };
        let closing = std::mem::take(&mut sheet.closing);
        match done {
            Ok(()) if closing => self.close(app),
            Ok(()) => {}
            Err(Problem(why)) => sheet.trouble = Some(why),
        }
    }
}

/// `firefox?internet`: the ID of the app, where some letters are written as numbers, and maybe a tab. The menu of a window says
/// `firefox?process=4711`, because a window can say that it belongs to any app, or to none.
fn read_place(place: &str) -> Option<(String, Option<Spot>, Option<u32>)> {
    let (app, more) = place.split_once('?').unwrap_or((place, ""));
    let mut bytes = Vec::new();
    let mut rest = app.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'%' => {
                let number = [rest.next()?, rest.next()?];
                u8::from_str_radix(std::str::from_utf8(&number).ok()?, 16).ok()?
            }
            byte => byte,
        });
    }
    let app = String::from_utf8_lossy(&bytes);
    let process = more.strip_prefix("process=");
    let process: Option<u32> = process.and_then(|process| process.parse().ok());
    if process.is_some() {
        // Whatever it calls itself, it has a program.
        return Some((app.chars().take(255).collect(), None, process));
    }
    let is_fine = std::str::from_utf8(&bytes).is_ok()
        && !app.is_empty()
        && app.len() <= 255
        && !app.chars().any(char::is_control);
    is_fine.then(|| (app.into_owned(), spot(more), None))
}

impl Page for Properties {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        places::APP
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        let service = self.service.clone();
        self.watch =
            Some(cx.watch(|sender| service.watch(Arc::new(move || sender.send(Msg::Changed)))));
        self.read_all(cx);
    }

    fn hide(&mut self) {
        self.watch = None;
        self.sheets.clear();
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Changed => self.read_all(cx),
            Msg::Read(app, read) => self.has_read(&app, read, cx),
            Msg::Found(found) => {
                self.faces.learn(found);
                let faces = &self.faces;
                self.sheets
                    .iter_mut()
                    .for_each(|sheet| sheet.work_out(faces));
            }
            Msg::Looked(app, program) => self.has_looked(&app, *program, cx),
            Msg::Counted(app, numbers) => {
                if let Some(sheet) = self.sheet_mut(&app) {
                    sheet.numbers = numbers;
                }
            }
            Msg::Shown(app, Err(Fault { text, .. })) => {
                if let Some(sheet) = self.sheet_mut(&app) {
                    sheet.trouble = Some(text);
                }
            }
            Msg::Shown(_, Ok(())) => {}
            Msg::Done(app, done) => self.done(&app, done, cx),
            Msg::Restarted(app, done) => self.restarted(&app, done),
            Msg::Listed(app, listed) => {
                let sheet = self.sheet_mut(&app);
                if let Some(chooser) = sheet.and_then(|sheet| sheet.chooser.as_mut()) {
                    chooser.listed(listed);
                }
            }
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, cx: &mut Cx<Msg>) -> Option<String> {
        if let Some((app, spot, process)) = read_place(place) {
            self.open(&app, spot, process, cx);
        }
        None
    }

    fn save(&self) -> Value {
        let one = |sheet: &Sheet| {
            let changes = sheet.draft.as_ref().map_or(&[][..], Draft::changes);
            let place = KEYS
                .iter()
                .find(|(_, tab, list)| (*tab, *list) == (sheet.tab, sheet.list));
            let place = place.map_or("app", |(key, ..)| key);
            json!({ "app": sheet.app, "process": sheet.process, "tab": place, "typed": sheet.typed, "changes": changes })
        };
        match self.sheets.is_empty() {
            true => Value::Null,
            false => self.sheets.iter().map(one).collect(),
        }
    }

    fn restore(&mut self, saved: &Value) {
        for saved in saved.as_array().into_iter().flatten() {
            if let Some(app) = saved["app"].as_str() {
                // An older one has written the number of one of its four tabs.
                let old = saved["tab"].as_u64();
                let old = old
                    .map(|old| ["general", "internet", "folders", "programs"][old.min(3) as usize]);
                let place = old.or(saved["tab"].as_str()).and_then(spot);
                let (tab, list) = place.unwrap_or_default();
                let process = saved["process"].as_u64();
                let process = process.and_then(|process| u32::try_from(process).ok());
                self.sheets.push(Sheet {
                    tab,
                    list,
                    typed: saved["typed"].as_str().unwrap_or_default().into(),
                    brought: serde_json::from_value(saved["changes"].clone()).unwrap_or_default(),
                    ..Sheet::new(app, process)
                });
            }
        }
    }

    fn has_window(&self) -> bool {
        false
    }

    fn event(&mut self, event: &Event, _: &Desk, cx: &mut Cx<Msg>) {
        view::app::event(self, event, cx)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::app::windows(self)
    }

    fn window_view(&self, window: &str, _: &Desk, cx: &ViewCx) -> View {
        view::app::window_view(self, window, cx)
    }

    fn row_of(&self, _: &str, name: &str, _: &Desk) -> Option<usize> {
        let sheet = self.sheets.last()?;
        sheet.rows().iter().position(|row| row.what == name)
    }
}

#[cfg(test)]
mod tests;
