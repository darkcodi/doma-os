//! App Permissions: every answer of every app, by what it is about. `doma-permission-service` keeps them, and a click counts at once.

pub mod lines;

use crate::chooser::{Chooser, Listed, Wanted};
use crate::desk::Desk;
use crate::faces::{Faces, Found};
use crate::folders::Folders;
use crate::page::{Cx, Latest, Page, WINDOW, Watch, Wish};
use crate::places;
use crate::service::Fault;
use crate::view;
use doma_permission_windows::rules::address_in;
use doma_permission_windows::{Permissions as Service, Problem, words};
use doma_permissions::{
    Address, App, Change, Everywhere, FileRule, From, Kind, Level, Program, written,
};
use doma_toolkit::{Columns, Event, Selection, View, ViewCx, WindowSpec};
use lines::{About, Line, Said, choices, has_things};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The order on the left.
pub const KINDS: [Kind; 8] = [
    Kind::Internet,
    Kind::Folders,
    Kind::Programs,
    Kind::Home,
    Kind::Screen,
    Kind::Camera,
    Kind::Microphone,
    Kind::Clipboard,
];

pub enum Msg {
    /// The answers may be different.
    Changed,
    Read(Result<(Vec<App>, Everywhere), Problem>),
    Found(Found),
    /// Folders on the disk with the name that somebody searches for.
    Folders(u64, Vec<String>),
    /// A change of this app has been made, or not.
    Done(String, Result<bool, Problem>),
    Everywhere(Result<(), Problem>),
    Restarted(Result<(), Problem>),
    Listed(Listed),
}

/// The small window behind **Add…** and **Change…**.
pub struct Dialog {
    /// The line that changes. `None`: a new one.
    pub line: Option<Line>,
    /// For a new one: which of [`Permissions::could_have`].
    pub app: Option<usize>,
    /// What was typed: an address or a program.
    pub typed: String,
    /// The chosen file or folder.
    pub place: Option<(PathBuf, bool)>,
    /// Which of [`Permissions::choices`].
    pub answer: usize,
    /// Why it can't be.
    pub problem: Option<String>,
}

pub struct Permissions {
    service: Arc<dyn Service>,
    pub faces: Faces,
    folders: Folders,
    /// `None` until somebody has answered.
    apps: Option<Vec<App>>,
    pub everywhere: Everywhere,
    /// Nobody answers, in a sentence.
    pub gone: Option<String>,
    pub kind: Kind,
    pub words: String,
    /// The folders on the disk with this name.
    on_disk: Vec<String>,
    searches: Latest,
    /// The number of the search that counts, for the thread that looks.
    searching: Arc<AtomicU64>,
    /// All of this kind, and those that show.
    all: Vec<Line>,
    shown: Vec<Line>,
    selected: Option<usize>,
    /// The order and the widths, one for kinds with things and one for the others.
    pub columns: [Option<Columns>; 2],
    pub dialog: Option<Dialog>,
    pub chooser: Option<Chooser>,
    /// These run and have to be started again: ID and name.
    restart: VecDeque<(String, String)>,
    reading: bool,
    /// Something has changed while the answers were read.
    again: bool,
    watch: Option<Watch>,
}

impl Permissions {
    pub fn new(service: Arc<dyn Service>, faces: Faces, folders: Folders) -> Permissions {
        Permissions {
            service,
            faces,
            folders,
            apps: None,
            everywhere: Everywhere::default(),
            gone: None,
            kind: Kind::Internet,
            words: String::new(),
            on_disk: Vec::new(),
            searches: Latest::default(),
            searching: Arc::default(),
            all: Vec::new(),
            shown: Vec::new(),
            selected: None,
            columns: [None, None],
            dialog: None,
            chooser: None,
            restart: VecDeque::new(),
            reading: false,
            again: false,
            watch: None,
        }
    }

    pub fn is_loading(&self) -> bool {
        self.apps.is_none() && self.gone.is_none()
    }

    pub fn is_there(&self) -> bool {
        self.apps.is_some() && self.gone.is_none()
    }

    pub fn lines(&self) -> &[Line] {
        &self.shown
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn line(&self) -> Option<&Line> {
        self.shown.get(self.selected?)
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    /// The app that has to be started again now, if there is one.
    pub fn restart(&self) -> Option<&str> {
        self.restart.front().map(|(_, name)| &**name)
    }

    /// If nothing of this kind fits the words but something of another one does.
    pub fn elsewhere(&self) -> Option<Kind> {
        let apps = self.apps.as_ref()?;
        let others = KINDS.into_iter().filter(|kind| *kind != self.kind);
        let mut others = others.filter(|kind| has_things(*kind));
        others.find(|kind| {
            let all = lines::lines(apps, &self.everywhere, *kind, &self.faces);
            !lines::found(&all, apps, *kind, &self.words, &self.on_disk).is_empty()
        })
    }

    // Reading.

    fn read(&mut self, cx: &mut Cx<Msg>) {
        if self.reading {
            self.again = true;
            return;
        }
        self.reading = true;
        let (apps, everywhere) = (self.service.apps(), self.service.everywhere());
        cx.ask(async move {
            let read = async { Ok((apps.await?, everywhere.await?)) };
            Msg::Read(read.await)
        });
    }

    fn has_read(&mut self, read: Result<(Vec<App>, Everywhere), Problem>, cx: &mut Cx<Msg>) {
        self.reading = false;
        match read {
            Ok((apps, everywhere)) => {
                if let Some(look) = self.faces.look_for(&apps) {
                    cx.block(move || Msg::Found(look()));
                }
                self.gone = None;
                self.apps = Some(apps);
                self.everywhere = everywhere;
            }
            Err(Problem(why)) => {
                self.gone = Some(why);
                self.apps = None;
            }
        }
        self.work_out();
        if std::mem::take(&mut self.again) {
            self.read(cx);
        }
    }

    /// Makes the lines anew. What was selected stays selected.
    fn work_out(&mut self) {
        let apps = self.apps.as_deref().unwrap_or_default();
        self.all = lines::lines(apps, &self.everywhere, self.kind, &self.faces);
        self.narrow();
    }

    fn narrow(&mut self) {
        let before = self
            .line()
            .map(|line| (line.app.clone(), line.about.clone()));
        let at = self.selected;
        let apps = self.apps.as_deref().unwrap_or_default();
        self.shown = lines::found(&self.all, apps, self.kind, &self.words, &self.on_disk);
        let columns = self.columns[usize::from(has_things(self.kind))].as_ref();
        if let Some((column, backwards)) = columns.and_then(Columns::sort) {
            lines::sort(&mut self.shown, column, backwards);
        }
        let same = before.and_then(|(app, about)| {
            let is_it = |line: &Line| line.app == app && line.about == about;
            self.shown.iter().position(is_it)
        });
        // It is gone, and the next one stands in its place.
        let last = self.shown.len().checked_sub(1);
        self.selected = same.or(at.and_then(|at| Some(at.min(last?))));
    }

    // What somebody does.

    pub fn choose_kind(&mut self, kind: Kind) {
        if self.kind != kind {
            self.kind = kind;
            self.selected = None;
            self.work_out();
        }
    }

    pub fn select(&mut self, selection: &Selection) {
        self.selected = selection.single().filter(|at| *at < self.shown.len());
    }

    pub fn set_columns(&mut self, columns: Columns) {
        self.columns[usize::from(has_things(self.kind))] = Some(columns);
        self.narrow();
    }

    pub fn search(&mut self, words: String, cx: &mut Cx<Msg>) {
        self.words = words;
        self.on_disk.clear();
        let turn = self.searches.next();
        self.searching.store(turn, Ordering::Relaxed);
        let wanted = self.words.trim().to_lowercase();
        // One letter is in the name of nearly every folder.
        if wanted.chars().nth(1).is_some() && !wanted.contains('/') {
            let (home, now) = (self.folders.home.clone(), self.searching.clone());
            cx.block(move || {
                let counts = || now.load(Ordering::Relaxed) == turn;
                Msg::Folders(turn, folders_named(&home, &wanted, counts))
            });
        }
        self.narrow();
    }

    /// The apps that a new line can be for. One that may do everything has no use for it.
    pub fn could_have(&self) -> Vec<App> {
        let known = self.apps.as_deref().unwrap_or_default();
        let new = self.faces.installed();
        let new = new.filter(|app| known.iter().all(|known| known.app != app.app));
        let known = known.iter().filter(|app| !app.everything).map(|app| App {
            app: app.app.clone(),
            name: self.faces.name(app),
            ..App::default()
        });
        let mut all: Vec<App> = known.chain(new).collect();
        all.sort_by_cached_key(|app| (app.name.to_lowercase(), app.app.clone()));
        all
    }

    /// The answers in the small window.
    pub fn choices(&self) -> Vec<Said> {
        let Some(dialog) = &self.dialog else {
            return Vec::new();
        };
        match &dialog.line {
            Some(line) => line.choices(),
            None => choices(&match self.kind {
                Kind::Internet | Kind::Home => About::Address(String::new()),
                Kind::Folders => About::File {
                    path: String::new(),
                    is_folder: dialog
                        .place
                        .as_ref()
                        .is_none_or(|(_, is_folder)| *is_folder),
                },
                Kind::Programs => About::Program(String::new(), From::YourApps),
                _ => About::Rest,
            }),
        }
    }

    pub fn add(&mut self) {
        // The app of the selected line is the most likely one.
        let app = self.line().map(|line| line.app.clone());
        let all = self.could_have();
        let app = app.and_then(|app| all.iter().position(|one| one.app == app));
        self.dialog = Some(Dialog {
            line: None,
            app,
            typed: String::new(),
            place: None,
            answer: 0,
            problem: None,
        });
        let usual = |said: &Said| *said == Said::Level(Level::Yes);
        let yes = self.choices().iter().position(usual);
        if let Some(dialog) = &mut self.dialog {
            dialog.answer = yes.unwrap_or(0);
        }
    }

    pub fn change(&mut self, cx: &mut Cx<Msg>) {
        let Some(line) = self.line().cloned() else {
            return;
        };
        let answer = line.choices().iter().position(|said| *said == line.said);
        match line.about {
            About::Everything => self.open_app(cx),
            About::Closed(_) => {}
            _ => {
                self.dialog = Some(Dialog {
                    line: Some(line),
                    app: None,
                    typed: String::new(),
                    place: None,
                    answer: answer.unwrap_or(0),
                    problem: None,
                });
            }
        }
    }

    pub fn can_change(&self) -> bool {
        self.line()
            .is_some_and(|line| !matches!(line.about, About::Closed(_)))
    }

    /// The properties of the app of the selected line.
    pub fn open_app(&mut self, cx: &mut Cx<Msg>) {
        if let Some(line) = self.line().filter(|line| !line.app.is_empty()) {
            let app = &line.app;
            cx.wish(Wish::Go(format!(
                "doma:settings/{}/{app}?permissions",
                places::APP
            )));
        }
    }

    pub fn remove(&mut self, cx: &mut Cx<Msg>) {
        let Some(line) = self.line().cloned() else {
            return;
        };
        let change = match line.about {
            About::Address(address) => match self.kind {
                Kind::Home => Change::RemoveDeviceAtHome { address },
                _ => Change::RemoveAddress { address },
            },
            About::File { path, .. } => Change::RemoveFile { path },
            About::Program(program, from) => Change::RemoveProgram { program, from },
            About::OpenWith(with) => Change::OpenWith { with, level: None },
            About::Closed(path) => {
                let mut everywhere = self.everywhere.clone();
                everywhere.closed_folders.retain(|closed| *closed != path);
                return self.set_everywhere(everywhere, cx);
            }
            About::Everything | About::Own | About::Rest => return,
        };
        self.send(line.app, change, cx);
    }

    /// The camera or the microphone, for all apps.
    pub fn turn_off(&mut self, off: bool, cx: &mut Cx<Msg>) {
        let mut everywhere = self.everywhere.clone();
        match self.kind {
            Kind::Camera => everywhere.camera_off = off,
            Kind::Microphone => everywhere.microphone_off = off,
            _ => return,
        }
        self.set_everywhere(everywhere, cx);
    }

    fn set_everywhere(&mut self, everywhere: Everywhere, cx: &mut Cx<Msg>) {
        let done = self.service.set_everywhere(everywhere.clone());
        // The box shows the click at once. If it is refused, the next look says what is so.
        self.everywhere = everywhere;
        self.work_out();
        cx.ask(async move { Msg::Everywhere(done.await) });
    }

    fn send(&mut self, app: String, change: Change, cx: &mut Cx<Msg>) {
        let done = self.service.change(app.clone(), vec![change]);
        cx.ask(async move { Msg::Done(app, done.await) });
    }

    // The small window.

    pub fn close_dialog(&mut self) {
        self.dialog = None;
        self.chooser = None;
    }

    pub fn browse(&mut self, folder: bool, cx: &mut Cx<Msg>) {
        let wanted = if folder { Wanted::Folder } else { Wanted::File };
        let home = self.folders.home.clone();
        self.chooser = Some(Chooser::new(wanted, home, cx, Msg::Listed));
    }

    pub fn up(&mut self, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &mut self.chooser {
            chooser.up(cx, Msg::Listed);
        }
    }

    pub fn pick(&mut self, path: &Path, cx: &mut Cx<Msg>) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        let folder = chooser.wanted == Wanted::Folder;
        let Some(path) = chooser.choose(path, cx, Msg::Listed) else {
            return;
        };
        self.chooser = None;
        if let Some(dialog) = &mut self.dialog {
            dialog.place = Some((path, folder));
            dialog.problem = None;
        }
        let most = self.choices().len().saturating_sub(1);
        if let Some(dialog) = &mut self.dialog {
            // A file has one answer less.
            dialog.answer = dialog.answer.min(most);
        }
    }

    /// Whether there is enough for **OK**.
    pub fn is_complete(&self) -> bool {
        self.dialog.as_ref().is_some_and(|dialog| {
            dialog.line.is_some()
                || dialog.app.is_some()
                    && match self.kind {
                        Kind::Folders => dialog.place.is_some(),
                        kind if has_things(kind) => !dialog.typed.trim().is_empty(),
                        _ => true,
                    }
        })
    }

    pub fn finish(&mut self, cx: &mut Cx<Msg>) {
        let said = self.choices();
        let Some(dialog) = &self.dialog else { return };
        let Some(said) = said.get(dialog.answer).copied() else {
            return;
        };
        if !self.is_complete() {
            return;
        }
        let (app, about) = match &dialog.line {
            Some(line) => (line.app.clone(), line.about.clone()),
            None => {
                let app = dialog
                    .app
                    .and_then(|at| self.could_have().into_iter().nth(at));
                let Some(app) = app else { return };
                match self.typed(dialog) {
                    Ok(about) => (app.app, about),
                    Err(why) => return self.refuse(why),
                }
            }
        };
        let own = self.apps.iter().flatten().find(|one| one.app == app);
        let change = change_for(own, self.kind, about, said);
        // What can't be is said here, where it can be typed again.
        let mut trial = own.cloned().unwrap_or_default();
        if let Err(why) = trial.apply(std::slice::from_ref(&change)) {
            return self.refuse(why);
        }
        self.close_dialog();
        self.send(app, change, cx);
    }

    fn refuse(&mut self, why: String) {
        if let Some(dialog) = &mut self.dialog {
            dialog.problem = Some(why);
        }
    }

    /// What the new line is about.
    fn typed(&self, dialog: &Dialog) -> Result<About, String> {
        Ok(match self.kind {
            Kind::Internet | Kind::Home => About::Address(address_in(&dialog.typed).to_owned()),
            Kind::Programs => {
                let typed = dialog.typed.trim();
                // Somebody may write the name of an app, and the answer needs its ID.
                let installed = self.faces.installed().find(|app| {
                    app.app == typed || app.name.to_lowercase() == typed.to_lowercase()
                });
                let program = installed.map_or(typed.to_owned(), |app| app.app);
                About::Program(program, From::YourApps)
            }
            Kind::Folders => {
                let place = dialog.place.as_ref();
                let (path, is_folder) = place.ok_or("Choose a file or a folder.")?;
                let path = written(path, &self.folders.home)
                    .ok_or("This name can't be written down, so no app can get it here.")?;
                About::File {
                    path,
                    is_folder: *is_folder,
                }
            }
            _ => About::Rest,
        })
    }

    // Starting an app again.

    fn done(&mut self, app: String, done: Result<bool, Problem>, cx: &mut Cx<Msg>) {
        match done {
            Ok(true) if self.restart.iter().all(|(waits, _)| *waits != app) => {
                let known = self.apps.iter().flatten().find(|one| one.app == app);
                let name = known.map_or_else(|| words::plain(&app), |app| self.faces.name(app));
                self.restart.push_back((app, name));
            }
            Ok(_) => {}
            Err(Problem(why)) => cx.report(Fault::new(why)),
        }
        self.read(cx);
    }

    pub fn answer_restart(&mut self, now: bool, cx: &mut Cx<Msg>) {
        let Some((app, _)) = self.restart.pop_front().filter(|_| now) else {
            return;
        };
        let done = self.service.restart(app);
        cx.ask(async move { Msg::Restarted(done.await) });
    }
}

/// What the service has to do for an answer. When a line was used last stays.
pub fn change_for(app: Option<&App>, kind: Kind, about: About, said: Said) -> Change {
    let level = match said {
        Said::Level(level) => level,
        Said::May(_) => Level::Yes,
    };
    match (about, said) {
        (About::File { path, is_folder }, Said::May(may)) => {
            let old = app.and_then(|app| app.files.iter().find(|old| old.path == path));
            let last_used = old.and_then(|old| old.last_used);
            Change::File {
                file: FileRule {
                    path,
                    may,
                    is_folder,
                    last_used,
                    until_closed: false,
                },
            }
        }
        (About::Address(address), _) => {
            let own = app.map(|app| match kind {
                Kind::Home => &app.at_home,
                _ => &app.addresses,
            });
            let old = own.and_then(|own| own.iter().find(|old| old.address == address));
            let address = Address {
                last_used: old.and_then(|old| old.last_used),
                address,
                allow: level == Level::Yes,
                until_closed: false,
            };
            match kind {
                Kind::Home => Change::DeviceAtHome { address },
                _ => Change::Address { address },
            }
        }
        (About::OpenWith(with), _) => Change::OpenWith {
            with,
            level: Some(level),
        },
        (About::Program(program, from), _) => {
            let own = app.map(|app| app.programs.iter());
            let is_it = |old: &&Program| old.program == program && old.from == from;
            let old = own.and_then(|mut own| own.find(is_it));
            Change::Program {
                program: Program {
                    last_started: old.and_then(|old| old.last_started),
                    program,
                    from,
                    answer: Some(level),
                    until_closed: false,
                },
            }
        }
        (About::Own, _) => Change::OwnPrograms { level },
        _ => Change::Level { kind, level },
    }
}

/// So many folders are looked at, and so many of them are an answer. A home folder can have a million.
const MOST_READ: usize = 20_000;
const MOST_FOUND: usize = 50;

/// The folders in Home with this in their name, in the form of the answers. Those that are close to it come first. Hidden ones belong
/// to apps, and links lead elsewhere.
fn folders_named(home: &Path, wanted: &str, counts: impl Fn() -> bool) -> Vec<String> {
    let mut next = VecDeque::from([home.to_owned()]);
    let mut found = Vec::new();
    for _ in 0..MOST_READ {
        let Some(folder) = next.pop_front().filter(|_| counts()) else {
            break;
        };
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
                continue;
            };
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            if name.to_lowercase().contains(wanted) {
                found.extend(written(&entry.path(), home));
                if found.len() == MOST_FOUND {
                    return found;
                }
            }
            next.push_back(entry.path());
        }
    }
    found
}

impl Page for Permissions {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "permissions"
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        let service = self.service.clone();
        self.watch =
            Some(cx.watch(|sender| service.watch(Arc::new(move || sender.send(Msg::Changed)))));
        self.reading = false;
        self.read(cx);
    }

    fn hide(&mut self) {
        self.watch = None;
        self.close_dialog();
        self.restart.clear();
        self.words.clear();
        self.on_disk.clear();
        self.searches.forget();
        self.searching.fetch_add(1, Ordering::Relaxed);
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        // The window has closed.
        if self.watch.is_none() {
            return;
        }
        match message {
            Msg::Changed => self.read(cx),
            Msg::Read(read) => self.has_read(read, cx),
            Msg::Found(found) => {
                self.faces.learn(found);
                self.work_out();
            }
            Msg::Folders(turn, folders) => {
                if self.searches.is(turn) {
                    self.on_disk = folders;
                    self.narrow();
                }
            }
            Msg::Done(app, done) => self.done(app, done, cx),
            Msg::Everywhere(Ok(())) | Msg::Restarted(Ok(())) => {}
            Msg::Everywhere(Err(Problem(why))) => {
                cx.report(Fault::new(why));
                self.read(cx);
            }
            Msg::Restarted(Err(Problem(why))) => cx.report(Fault::new(why)),
            Msg::Listed(listed) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.listed(listed);
                }
            }
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let kind = KINDS
            .into_iter()
            .find(|kind| words::kind_key(*kind) == place)?;
        self.choose_kind(kind);
        Some(view::permissions::LIST.into())
    }

    fn save(&self) -> Value {
        json!({ "kind": words::kind_key(self.kind) })
    }

    fn restore(&mut self, saved: &Value) {
        let known = |kind: &Kind| saved["kind"].as_str() == Some(words::kind_key(*kind));
        self.kind = KINDS.into_iter().find(known).unwrap_or(self.kind);
    }

    fn takes_back(&self, id: &str, _: &Desk) -> bool {
        id == view::permissions::SEARCH && !self.words.is_empty()
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &[]
    }

    fn stands_alone(&self) -> bool {
        true
    }

    fn view(&self, _: &Desk, cx: &ViewCx) -> View {
        view::permissions::view(self, cx)
    }

    fn foot(&self, _: &Desk) -> Vec<View> {
        view::permissions::foot(self)
    }

    fn event(&mut self, event: &Event, _: &Desk, cx: &mut Cx<Msg>) {
        view::permissions::event(self, event, cx)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::permissions::windows(self, WINDOW)
    }

    fn window_view(&self, window: &str, _: &Desk, cx: &ViewCx) -> View {
        view::permissions::window_view(self, window, cx)
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        let is_it = |line: &Line| line.what == name || line.name == name;
        let all = self.shown.iter().position(is_it);
        all.filter(|_| list == view::permissions::LIST)
    }
}

#[cfg(test)]
mod tests;
