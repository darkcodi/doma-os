//! What the windows know and do.
//!
//! The journal is read when the window opens, when somebody scrolls to its end, and when they ask for it: **Refresh**, another
//! log or another filter. It isn't followed, as in Windows 2000, so no line moves away under the pointer.

use crate::as_root::{self, AsRoot, Said};
use crate::help::{self, About, Help};
use crate::journal::{End, Journal, Limit, PAGE, Page, Query, Unit};
use crate::line::{Line, Log};
use crate::rows::Rows;
use crate::view;
use doma_about::ask::{Code, Entry, Failure};
use doma_about::chooser::{self, Chooser, Step};
use doma_about::ui;
use doma_bus::SessionProxy;
use doma_toolkit::*;
use jiff::{ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "events",
    name: "Event Viewer",
};

/// How long after a letter the search begins, so that it doesn't begin with each one.
const TYPING: Duration = Duration::from_millis(250);
/// The next page is read when so many rows are left below what shows.
const AHEAD: usize = 60;
/// So many pages are read without anybody scrolling. The same line a hundred thousand times is one row, and never fills a window.
const IN_VAIN: usize = 4;
/// What **Save** writes at most. That is some 20 MB.
const FILE: Limit = Limit {
    lines: 100_000,
    time: Duration::from_secs(120),
};

/// What the choices **From** and **To** of the filter mean.
pub const FROM: [&str; 6] = [
    "The first event",
    "Seven days ago",
    "Yesterday",
    "Today",
    "The last start",
    "One hour ago",
];
pub const TO: [&str; 3] = [
    "The last event",
    "The end of yesterday",
    "The end of the day before",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// Errors, warnings, information.
    pub kinds: [bool; 3],
    /// Only the lines of one service. Services leads here with it.
    pub unit: Option<Unit>,
    pub source: Option<String>,
    pub words: String,
    /// Places in [`FROM`] and [`TO`].
    pub from: usize,
    pub to: usize,
}

impl Default for Filter {
    fn default() -> Filter {
        Filter {
            kinds: [true; 3],
            unit: None,
            source: None,
            words: String::new(),
            from: 0,
            to: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    /// The properties of the row that is selected.
    Properties,
    Filter,
    Help,
}

/// What goes into a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Saving {
    List,
    Help,
}

/// What Event Viewer remembers.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Preferences {
    #[serde(skip_serializing_if = "Option::is_none")]
    log: Option<Log>,
    everything: bool,
    oldest_first: bool,
    unfolded: bool,
    columns: serde_json::Value,
}

impl Preferences {
    fn log(&self) -> Option<Log> {
        self.log
            .or_else(|| (!self.everything).then_some(Log::System))
    }

    fn columns(&self) -> Columns {
        // The usual order is always newest first, so the same choice gives
        // the same saved columns before and after reloading the profile.
        let mut columns = view::columns().sorted_backwards_by("date");
        if self.oldest_first {
            columns = columns.restored(&serde_json::json!({"sort": "date", "backwards": false}));
        }
        columns.restored(&self.columns)
    }
}

pub enum Msg {
    /// A page for the question with this number.
    Read(u64, Vec<Line>, Result<Page, String>),
    /// The window shows nearly the last line.
    More,
    /// Nobody has typed since this one.
    Typed(u64),
    Names(Vec<String>),
    Helped(u64, Result<Help, String>),
    Listed(String, Result<Vec<Entry>, Failure>),
    Saved(Result<String, String>),
    /// What has become root, for the question with this number.
    Rooted(u64, Result<Said, String>),
    /// Nobody may be root any more because of that permission, or it can't be taken back.
    TakenBack(Result<(), String>),
    /// The guard has asked about a refusal, or can't.
    Allowed(Result<(), String>),
    Opened(Option<&'static str>),
}

pub struct Viewer {
    journal: Journal,
    sender: Sender<Msg>,
    /// `None` is all of them.
    pub(crate) log: Option<Log>,
    /// **As root** in place of a log.
    pub(crate) root: Option<AsRoot>,
    /// A link from Services searches all logs without changing this choice.
    preferred_log: Option<Log>,
    pub(crate) filter: Filter,
    pub(crate) columns: Columns,
    pub(crate) lines: Vec<Line>,
    pub(crate) rows: Rows,
    pub(crate) folds: bool,
    pub(crate) row: Option<usize>,
    /// How far the journal was read. `None` until the first page is there.
    pub(crate) page: Option<Page>,
    pub(crate) reading: bool,
    /// The view has asked for more.
    asked: Cell<bool>,
    /// The last row that showed, and how many pages were read since then.
    since: Cell<(usize, usize)>,
    /// Every question has a number, and an answer to an older one is dropped.
    number: u64,
    stop: Arc<AtomicBool>,
    typed: u64,
    /// The line that was selected before a refresh.
    again: Option<Line>,
    /// This person may read what the system has written.
    pub(crate) is_whole: bool,
    pub(crate) sources: Vec<String>,
    pub(crate) dialog: Option<Dialog>,
    /// Which text for help: the choices, and which of them.
    pub(crate) abouts: Vec<About>,
    pub(crate) about: usize,
    pub(crate) help: Option<Result<Help, String>>,
    helps: u64,
    pub(crate) chooser: Option<Chooser>,
    saving: Saving,
    /// Something that the status bar says once.
    pub(crate) note: Option<String>,
    pub(crate) trouble: Option<(&'static str, String)>,
}

impl Viewer {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Viewer {
        Viewer::with(Journal::new(), start, cx)
    }

    pub fn with(journal: Journal, start: Start, cx: &mut Cx<Msg>) -> Viewer {
        let preferences: Preferences = cx.preferences_as();
        let log = preferences.log();
        let mut app = Viewer {
            journal,
            sender: cx.sender(),
            log,
            root: None,
            preferred_log: log,
            filter: Filter::default(),
            columns: preferences.columns(),
            lines: Vec::new(),
            rows: Rows::default(),
            folds: !preferences.unfolded,
            row: None,
            page: None,
            reading: false,
            asked: Cell::new(false),
            since: Cell::default(),
            number: 0,
            stop: Arc::default(),
            typed: 0,
            again: None,
            is_whole: true,
            sources: Vec::new(),
            dialog: None,
            abouts: Vec::new(),
            about: 0,
            help: None,
            helps: 0,
            chooser: None,
            saving: Saving::List,
            note: None,
            trouble: None,
        };
        app.go_to(&start.args);
        app.read_anew(cx);
        app
    }

    /// `doma:events/service/docker` shows the lines of that service, from all logs. Returns whether it was such an address.
    fn go_to(&mut self, args: &[String]) -> bool {
        // The lists of the guard.
        for (address, place) in [
            ("doma:events/as-root", view::Place::AsRoot),
            ("doma:events/protected-files", view::Place::Protected),
        ] {
            if args.iter().any(|word| word == address) {
                self.root = place.kept().map(AsRoot::of);
                self.filter = Filter::default();
                return true;
            }
        }
        let place = args
            .iter()
            .find_map(|word| word.strip_prefix("doma:events/service/"));
        let Some(place) = place.filter(|place| !place.is_empty()) else {
            return false;
        };
        let own = place.strip_prefix("session/");
        let (name, session) = (own.unwrap_or(place).to_owned(), own.is_some());
        self.log = None;
        self.root = None;
        self.filter = Filter {
            unit: Some(Unit { name, session }),
            ..Filter::default()
        };
        true
    }

    // --- Reading --------------------------------------------------------------------------------------------------------

    fn is_oldest_first(&self) -> bool {
        self.columns.sort().is_some_and(|(_, backwards)| !backwards)
    }

    pub(crate) fn query(&self, now: &ZonedDateTime) -> Query {
        let day = |ago: i64| {
            let day = now.date().checked_sub(ago.days()).ok()?;
            let begin = day.to_zoned_datetime(now.time_zone().clone()).ok()?;
            Some(begin.timestamp().as_microsecond())
        };
        const HOUR: i64 = 3_600_000_000;
        Query {
            log: self.log,
            kinds: self.filter.kinds,
            source: self.filter.source.clone(),
            unit: self.filter.unit.clone(),
            words: self.filter.words.trim().into(),
            since: match self.filter.from {
                1 => day(7),
                2 => day(1),
                3 => day(0),
                5 => Some(now.timestamp().as_microsecond() - HOUR),
                _ => None,
            },
            until: match self.filter.to {
                1 => day(0),
                2 => day(1),
                _ => None,
            },
            this_start: self.filter.from == 4,
            oldest_first: self.is_oldest_first(),
        }
    }

    /// From the beginning. What shows stays until there is something new.
    fn read_anew(&mut self, cx: &mut Cx<Msg>) {
        self.since.set((0, 0));
        self.page = None;
        self.note = None;
        self.is_whole = self.journal.is_whole();
        self.read_on(cx);
    }

    fn read_on(&mut self, cx: &mut Cx<Msg>) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        self.number += 1;
        self.reading = true;
        if let Some(kind) = self.root.as_ref().map(|root| root.kind) {
            let (journal, number, now) = (self.journal, self.number, cx.now().clone());
            let read = as_root::read(journal, kind, now);
            return cx.spawn(async move { Msg::Rooted(number, read.await) });
        }
        let (journal, number, stop) = (self.journal, self.number, self.stop.clone());
        let query = self.query(cx.now());
        let after = self.page.as_ref().and_then(|page| page.cursor.clone());
        cx.work(move || {
            let mut lines = Vec::new();
            let page = journal.read(&query, after.as_deref(), PAGE, &stop, |line| {
                lines.push(line);
                Ok(())
            });
            Msg::Read(number, lines, page.map_err(|error| error.to_string()))
        });
    }

    fn read(&mut self, lines: Vec<Line>, page: Result<Page, String>, cx: &mut Cx<Msg>) {
        self.reading = false;
        self.asked.set(false);
        let is_first = self.page.is_none();
        if is_first {
            self.lines.clear();
            self.rows.clear();
            self.row = None;
        }
        self.page = Some(page.unwrap_or_else(|error| {
            // Without the right to read any of it, that is what `journalctl` says.
            if self.is_whole {
                tracing::error!("the journal can't be read: {error}");
                self.trouble = Some(("The journal can't be read", error));
            }
            Page {
                cursor: None,
                reached: None,
                end: End::Whole,
            }
        }));
        self.lines.extend(lines);
        self.rows.arrange(&self.lines, self.folds);
        if is_first {
            let again = self.again.take();
            let same = again.and_then(|line| self.lines.iter().position(|other| *other == line));
            self.select_line(same.unwrap_or(0));
            if let Some(row) = self.row {
                cx.reveal(view::MAIN, view::LIST, row);
            }
        }
        if is_first && self.sources.is_empty() {
            let journal = self.journal;
            cx.work(move || Msg::Names(journal.names().unwrap_or_default().sources));
        }
    }

    /// Whether there may be more behind the last line.
    pub(crate) fn has_more(&self) -> bool {
        self.page
            .as_ref()
            .is_some_and(|page| page.end != End::Whole)
    }

    /// Many pages have brought nothing new to look at, because the same line fills all of them.
    pub(crate) fn has_stopped(&self) -> bool {
        self.page.as_ref().is_some_and(|page| page.end == End::Full)
            && self.since.get().1 >= IN_VAIN
    }

    /// Asked while the list is drawn, with the last row that shows. A search that has stopped goes on only when somebody says
    /// so.
    pub(crate) fn shows(&self, last: usize) {
        let is_near = last + AHEAD >= self.rows.all.len();
        let is_full = self.page.as_ref().is_some_and(|page| page.end == End::Full);
        let (before, pages) = self.since.get();
        let pages = if last == before { pages } else { 0 };
        self.since.set((last, pages));
        if is_near && is_full && pages < IN_VAIN && !self.reading && !self.asked.replace(true) {
            self.since.set((last, pages + 1));
            self.sender.send(Msg::More);
        }
    }

    // --- The selection --------------------------------------------------------------------------------------------------

    /// The first line of a row.
    pub(crate) fn line_at(&self, row: usize) -> Option<&Line> {
        self.lines.get(self.rows.all.get(row)?.lines.start)
    }

    pub(crate) fn line(&self) -> Option<&Line> {
        self.line_at(self.row?)
    }

    fn select_line(&mut self, line: usize) {
        self.row = self
            .rows
            .all
            .iter()
            .position(|row| row.lines.contains(&line));
    }

    /// What shows, and which row of it is selected.
    fn selection(&mut self) -> (usize, &mut Option<usize>) {
        match &mut self.root {
            Some(root) => (root.rows.len(), &mut root.row),
            None => (self.rows.all.len(), &mut self.row),
        }
    }

    fn step(&mut self, down: bool, cx: &mut Cx<Msg>) {
        let (count, selected) = self.selection();
        let Some(row) = *selected else { return };
        let to = if down { row + 1 } else { row.saturating_sub(1) };
        if to < count {
            *selected = Some(to);
            cx.reveal(view::MAIN, view::LIST, to);
        }
    }

    fn fold(&mut self, row: Option<usize>) {
        let line = self
            .row
            .and_then(|row| self.rows.all.get(row))
            .map(|row| row.lines.start);
        match row {
            Some(row) => self.rows.turn(row),
            None => self.folds = !self.folds,
        }
        self.rows.arrange(&self.lines, self.folds);
        if let Some(line) = line {
            self.select_line(line);
        }
    }

    /// Whether a row is selected that has properties.
    pub(crate) fn has_row(&self) -> bool {
        match &self.root {
            Some(root) => root.entry().is_some(),
            None => self.line().is_some(),
        }
    }

    /// The refusal in the selected row that the guard can still ask about.
    pub(crate) fn can_allow(&self) -> Option<u64> {
        self.root.as_ref()?.can_allow()
    }

    // --- Copy for help --------------------------------------------------------------------------------------------------

    fn ask_for_help(&mut self, cx: &mut Cx<Msg>) {
        let line = self.line().cloned();
        self.abouts = line
            .map(|line| About::Around(Box::new(line)))
            .into_iter()
            .collect();
        self.abouts.push(About::LastHour);
        self.abouts.push(About::ThisStart);
        self.abouts.push(About::List(self.query(cx.now())));
        self.about = 0;
        self.dialog = Some(Dialog::Help);
        self.make_help(cx);
    }

    fn make_help(&mut self, cx: &mut Cx<Msg>) {
        let Some(about) = self.abouts.get(self.about).cloned() else {
            return;
        };
        self.help = None;
        self.helps += 1;
        let (journal, number) = (self.journal, self.helps);
        let (now, zone) = (
            cx.now().timestamp().as_microsecond(),
            cx.now().time_zone().clone(),
        );
        cx.work(move || {
            let help = help::make(journal, &about, now, &zone);
            Msg::Helped(number, help.map_err(|error| error.to_string()))
        });
    }

    // --- Files ----------------------------------------------------------------------------------------------------------

    fn choose_file(&mut self, saving: Saving, cx: &mut Cx<Msg>) {
        let (title, name) = match saving {
            Saving::List => ("Save Events As", "Events"),
            Saving::Help => ("Save Text For Help As", "For help"),
        };
        let name = format!("{name} {}.txt", cx.now().strftime("%Y-%m-%d %H.%M"));
        let documents = home().join("Documents");
        let folder = if documents.is_dir() {
            "~/Documents"
        } else {
            "~"
        };
        self.chooser = Some(Chooser::new(title, "Save", chooser::What::New, folder).named(&name));
        self.saving = saving;
        self.look_into(cx);
    }

    fn look_into(&mut self, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &self.chooser {
            let folder = chooser.folder.clone();
            cx.work(move || {
                let entries = entries(&folder).map_err(|error| Failure {
                    code: Code::Unavailable,
                    text: format!("This folder can't be opened: {error}"),
                });
                Msg::Listed(folder, entries)
            });
        }
    }

    fn choose(&mut self, act: chooser::Act, cx: &mut Cx<Msg>) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        match chooser.act(act) {
            Step::Stay => {}
            Step::Look => self.look_into(cx),
            Step::Cancelled => self.chooser = None,
            Step::Chosen(paths) => {
                self.chooser = None;
                if let Some(path) = paths.into_iter().next() {
                    self.write(path, cx);
                }
            }
        }
    }

    fn write(&mut self, path: String, cx: &mut Cx<Msg>) {
        let zone = cx.now().time_zone().clone();
        let (journal, query) = (self.journal, self.query(cx.now()));
        let root = self.root.as_ref().filter(|_| self.saving == Saving::List);
        let root = root.map(|root| {
            let entries = (0..root.rows.len()).filter_map(|row| root.at(row));
            let lines = entries.map(|entry| as_root::as_row(entry, &zone));
            let lines = std::iter::once(as_root::heads(root.kind)).chain(lines);
            lines.collect::<Vec<_>>().join("\n") + "\n"
        });
        let text = match (self.saving, &self.help) {
            _ if root.is_some() => root,
            (Saving::Help, Some(Ok(help))) => Some(help.text.clone()),
            (Saving::Help, _) => return,
            (Saving::List, _) => None,
        };
        self.note = Some("Saving...".into());
        let is_help = self.saving == Saving::Help;
        if is_help {
            self.dialog = None;
        }
        cx.work(move || {
            let written = || -> io::Result<String> {
                // It has names in it that other accounts have no business with.
                let mut file = fs::OpenOptions::new();
                let file = file
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(real(&path))?;
                let mut file = io::BufWriter::new(file);
                if let Some(text) = text {
                    file.write_all(text.as_bytes())?;
                    file.flush()?;
                    return Ok(match is_help {
                        true => format!("The text is in {path}"),
                        false => format!("The list is in {path}"),
                    });
                }
                let mut count = 0;
                writeln!(file, "Type\tDate\tTime\tSource\tLog\tMessage")?;
                let page = journal.read(&query, None, FILE, &Arc::default(), |line| {
                    count += 1;
                    writeln!(file, "{}", view::as_row(&line, &zone))
                })?;
                file.flush()?;
                Ok(match page.end {
                    End::Whole => format!("{} are in {path}", view::events(count)),
                    _ => format!("The first {} are in {path}", view::events(count)),
                })
            };
            Msg::Saved(written().map_err(|error| error.to_string()))
        });
    }

    fn open(&self, app: &'static str, cx: &mut Cx<Msg>) {
        cx.spawn(async move {
            let opened = async {
                let bus = zbus::Connection::session().await?;
                SessionProxy::new(&bus).await?.open(app, &[], "").await
            };
            Msg::Opened(
                match tokio::time::timeout(Duration::from_secs(5), opened).await {
                    Ok(Ok(_)) => None,
                    Ok(Err(error)) => {
                        tracing::warn!("{app} can't be opened: {error}");
                        Some("The part of Doma that starts apps said no.")
                    }
                    Err(_) => Some("The part of Doma that starts apps doesn't answer."),
                },
            )
        });
    }

    /// Something in the filter is different.
    fn filter(&mut self, change: impl FnOnce(&mut Filter), cx: &mut Cx<Msg>) {
        change(&mut self.filter);
        if let Some(root) = &mut self.root {
            return root.arrange(&self.filter, cx.now());
        }
        self.again = self.line().cloned();
        self.read_anew(cx);
    }

    fn close_dialog(&mut self) {
        self.dialog = None;
        self.help = None;
    }
}

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| "/".into())
}

/// The chooser writes the home folder as `~`, and the folder above all others as nothing.
fn real(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) => home().join(rest.trim_start_matches('/')),
        None if path.is_empty() => "/".into(),
        None => path.into(),
    }
}

fn entries(folder: &str) -> io::Result<Vec<Entry>> {
    let entries = fs::read_dir(real(folder))?.flatten().map(|entry| {
        let about = fs::metadata(entry.path());
        Entry {
            name: entry.file_name().to_string_lossy().into_owned(),
            folder: about.as_ref().is_ok_and(|about| about.is_dir()),
            size: about.map_or(0, |about| about.len()),
        }
    });
    Ok(entries.collect())
}

impl App for Viewer {
    type Msg = Msg;
    const PREFERENCES: &'static str = APP.id;

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(Preferences {
            log: self.preferred_log,
            everything: self.preferred_log.is_none(),
            oldest_first: self.is_oldest_first(),
            unfolded: !self.folds,
            columns: self.columns.saved(),
        })
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let preferences: Preferences = cx.preferences_as();
        let before = (self.log, self.is_oldest_first());
        if self.preferred_log != preferences.log() {
            self.preferred_log = preferences.log();
            self.log = self.preferred_log;
        }
        self.columns = preferences.columns();
        let folds = !preferences.unfolded;
        if self.folds != folds {
            self.fold(None);
        }
        if before != (self.log, self.is_oldest_first()) {
            self.read_anew(cx);
        }
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = vec![view::spec()];
        windows.extend(self.dialog.map(view::dialog_spec));
        let above = if self.dialog.is_some() {
            view::DIALOG
        } else {
            view::MAIN
        };
        let chooser = self.chooser.as_ref();
        windows
            .extend(chooser.map(|chooser| ui::chooser_window(view::CHOOSER, chooser, Some(above))));
        if self.trouble.is_some() {
            windows.push(WindowSpec::alert(view::TROUBLE, APP.name, view::MAIN));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match (window, self.dialog, &self.chooser, &self.trouble) {
            (view::MAIN, ..) => view::main(self, cx),
            (view::DIALOG, Some(Dialog::Properties), ..) => view::properties(self, cx),
            (view::DIALOG, Some(Dialog::Filter), ..) => view::filter(self),
            (view::DIALOG, Some(Dialog::Help), ..) => view::help(self),
            (view::CHOOSER, _, Some(chooser), _) => ui::chooser_view(chooser, cx),
            (view::TROUBLE, _, _, Some((what, why))) => {
                let ok = button("alert.ok", "OK").on_return().on_escape();
                alert("alert", "warning", *what, why.as_str(), [ok])
            }
            _ => View::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let id = event.id.as_str();
        match event.window.as_str() {
            view::CHOOSER => {
                let chooser = self.chooser.as_ref();
                let act = match event.what {
                    What::Cancel => Some(chooser::Act::Cancel),
                    ref what => chooser.and_then(|chooser| ui::chooser_event(chooser, id, what)),
                };
                if let Some(act) = act {
                    self.choose(act, cx);
                }
                return;
            }
            view::TROUBLE => {
                if matches!(event.what, What::Activate | What::Close | What::Cancel) {
                    self.trouble = None;
                }
                return;
            }
            _ => {}
        }
        match event.what {
            What::Close | What::Cancel if event.window == view::DIALOG => self.close_dialog(),
            What::Close => cx.quit(),
            What::Select(rows) if id == view::TREE => {
                let place = rows.single();
                let place = place.and_then(|row| view::places().get(row).copied());
                let kept = place.and_then(view::Place::kept);
                if let Some(kind) = kept {
                    if self.root.as_ref().is_some_and(|root| root.kind == kind) {
                        return;
                    }
                    self.root = Some(AsRoot::of(kind));
                    self.filter = Filter::default();
                    self.close_dialog();
                    self.read_anew(cx);
                } else if let Some(view::Place::Log(log)) = place
                    && (log != self.log || self.root.is_some())
                {
                    if self.root.take().is_some() {
                        self.filter = Filter::default();
                    }
                    self.log = log;
                    self.preferred_log = log;
                    cx.preferences_changed();
                    self.read_anew(cx);
                }
            }
            What::Select(rows) if id == view::LIST => *self.selection().1 = rows.single(),
            What::Open(_) if id == view::LIST => self.dialog = Some(Dialog::Properties),
            What::Columns(columns) if id == view::LIST && self.root.is_some() => {
                if let Some(root) = &mut self.root {
                    root.columns = columns;
                    root.arrange(&self.filter, cx.now());
                }
            }
            What::Columns(columns) if id == view::LIST => {
                let before = self.is_oldest_first();
                self.columns = columns;
                cx.preferences_changed();
                if before != self.is_oldest_first() {
                    self.read_anew(cx);
                }
            }
            What::Change(Value::Text(words)) if id == "events.contains" => {
                self.filter.words = words;
                self.typed += 1;
                cx.after(TYPING, Msg::Typed(self.typed));
            }
            What::Change(Value::Bool(on)) => {
                let kind = id
                    .strip_prefix("events.kind.")
                    .and_then(|at| at.parse::<usize>().ok());
                if let Some(kind) = kind.filter(|kind| *kind < 3) {
                    self.filter(|filter| filter.kinds[kind] = on, cx);
                }
            }
            What::Change(Value::Choice(at)) => match id {
                "events.source" => {
                    let source = at
                        .checked_sub(1)
                        .and_then(|at| self.sources.get(at).cloned());
                    self.filter(|filter| filter.source = source, cx);
                }
                "events.from" => self.filter(|filter| filter.from = at, cx),
                "events.to" => self.filter(|filter| filter.to = at, cx),
                "events.about-what" => {
                    self.about = at;
                    self.make_help(cx);
                }
                _ => {}
            },
            What::Activate => match id {
                "events.properties" if self.has_row() => {
                    self.dialog = Some(Dialog::Properties);
                }
                "events.filter" => self.dialog = Some(Dialog::Filter),
                "events.show-all" => self.filter(|filter| *filter = Filter::default(), cx),
                "events.only-source" => {
                    let source = self.line().map(|line| line.source.clone());
                    self.filter(|filter| filter.source = source, cx);
                }
                "events.go-on" => {
                    self.since.set((0, 0));
                    self.read_on(cx);
                }
                "events.refresh" => {
                    self.again = self.line().cloned();
                    self.sources.clear();
                    self.read_anew(cx);
                }
                "events.fold" => {
                    self.fold(None);
                    cx.preferences_changed();
                }
                "events.above" => self.step(false, cx),
                "events.below" => self.step(true, cx),
                "events.copy" => {
                    let zone = cx.now().time_zone();
                    let text = match &self.root {
                        Some(root) => root.entry().map(|entry| as_root::as_text(entry, zone)),
                        None => self.line().map(|line| view::as_text(line, zone)),
                    };
                    if let Some(text) = text {
                        cx.copy(text);
                    }
                }
                "events.save" => self.choose_file(Saving::List, cx),
                "events.help" => self.ask_for_help(cx),
                "events.save-help" => self.choose_file(Saving::Help, cx),
                "events.copy-help" => {
                    if let Some(Ok(help)) = &self.help {
                        cx.copy(help.text.as_str());
                        self.note = Some("The text for help is on the clipboard".into());
                        self.close_dialog();
                    }
                }
                "events.allow" => {
                    if let Some(id) = self.can_allow() {
                        let journal = self.journal;
                        cx.spawn(async move { Msg::Allowed(as_root::allow(journal, id).await) });
                    }
                }
                "events.close-dialog" => self.close_dialog(),
                "events.quit" => cx.quit(),
                "events.about" => self.open("about", cx),
                _ if id.starts_with(view::TAKE_BACK) => {
                    let grant = id
                        .strip_prefix(view::TAKE_BACK)
                        .and_then(|id| id.parse().ok());
                    if let (Some(grant), Some(root)) = (grant, &self.root) {
                        let (journal, kind) = (self.journal, root.kind);
                        cx.spawn(async move {
                            Msg::TakenBack(as_root::take_back(journal, kind, grant).await)
                        });
                    }
                }
                _ => {
                    let row = id.strip_prefix(view::FOLD).and_then(|row| row.parse().ok());
                    if let Some(row) = row {
                        self.fold(Some(row));
                    }
                }
            },
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Read(number, lines, page) if number == self.number => self.read(lines, page, cx),
            Msg::Helped(number, help) if number == self.helps => self.help = Some(help),
            Msg::Rooted(number, said) if number == self.number => {
                self.reading = false;
                let said = said.unwrap_or_else(|error| {
                    self.trouble = Some(("The guard of Doma doesn't answer", error));
                    Said::default()
                });
                if let Some(root) = &mut self.root {
                    root.said = Some(said);
                    root.arrange(&self.filter, cx.now());
                }
            }
            Msg::TakenBack(Ok(())) => self.read_on(cx),
            Msg::TakenBack(Err(why)) => {
                self.trouble = Some(("The permission can't be taken back", why));
            }
            Msg::Allowed(Ok(())) => self.read_on(cx),
            Msg::Allowed(Err(why)) => self.trouble = Some(("It couldn't be allowed", why)),
            Msg::Read(..) | Msg::Helped(..) | Msg::Rooted(..) => {}
            Msg::More => {
                if !self.reading && self.has_more() {
                    self.read_on(cx);
                }
            }
            Msg::Typed(number) => {
                if number == self.typed {
                    self.filter(|_| {}, cx);
                }
            }
            Msg::Names(names) => self.sources = names,
            Msg::Listed(folder, entries) => {
                if let Some(chooser) = self.chooser.as_mut().filter(|one| one.folder == folder) {
                    chooser.seen(entries);
                }
            }
            Msg::Saved(Ok(note)) => self.note = Some(note),
            Msg::Saved(Err(why)) => {
                self.note = None;
                self.trouble = Some(("The file can't be written", why));
            }
            Msg::Opened(why) => {
                self.trouble = why.map(|why| ("System Properties can't be opened", why.into()));
            }
        }
    }

    fn called(&mut self, words: Vec<String>, cx: &mut Cx<Msg>) {
        if self.go_to(&words) {
            self.close_dialog();
            self.read_anew(cx);
        }
    }

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        view::row_menu(self)
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        let row = name.strip_prefix(view::ROW)?.parse().ok()?;
        let count = match &self.root {
            Some(root) => root.rows.len(),
            None => self.rows.all.len(),
        };
        (list == view::LIST && row < count).then_some(row)
    }
}
