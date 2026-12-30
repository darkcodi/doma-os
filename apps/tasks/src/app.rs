//! What the windows of Task Manager have in common: what was read last, what is chosen, and when to look again.

use crate::history::{History, used};
use crate::outside::{self, Here, Outside};
use crate::problems::{self, Order};
use crate::{sheet, startup, view, words};
use doma_bus::types::{Noticed, StartupList, Watched};
use doma_desktop::{LockState, ToCompositor, ToProgram, Topic, WindowAction};
use doma_processes::{Desktop, Look, Process, Thread, cpu_usage};
use doma_profile::Startup;
use doma_screens::protocol::Window;
use doma_taskbar::model::apps::{App as Installed, Catalog, Icon};
use doma_taskbar::pictures::Pictures;
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "tasks",
    name: "Task Manager",
};
pub const MAIN: &str = "tasks";
pub(crate) const QUESTION: &str = "end";
pub(crate) const TROUBLE: &str = "trouble";
pub(crate) const NEW: &str = "new-task";

/// How long an app may take to close before somebody is asked whether to end it.
/// If it doesn't even answer, the compositor notices after five, and then the taskbar asks.
const CLOSES_WITHIN: Duration = Duration::from_secs(6);

/// A process, so that it can't be mistaken for a later one with its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whom {
    pub key: (i32, u64),
    pub name: String,
    pub user: u32,
    /// One of Doma's own apps, which the session manager would start again if it was just killed.
    pub is_doma_app: bool,
}

pub enum Msg {
    Looked(Box<Look>),
    /// Threads and open files of a process.
    Details((i32, u64), Vec<Thread>, Option<Vec<String>>),
    /// Something was ended, held or opened. If not, this is why.
    Done(Result<(), String>),
    Open(String, Vec<String>, String),
    Apps(Catalog),
    Pictures(Vec<(PathBuf, Option<Picture>)>),
    /// It is time to look again, unless something came in between.
    Again(u64),
    /// This window was asked to close a while ago.
    Closing(u64),
    /// What the watcher knows. `None` if it doesn't answer.
    Watched(Option<Box<Watched>>),
    /// What starts at sign-in. `None` if the profile can't be read.
    Startup(Option<StartupList>),
}

/// How often the numbers change while somebody can see them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Speed {
    High,
    #[default]
    Normal,
    Low,
    Paused,
}

impl Speed {
    pub const ALL: [(Speed, &str, &str); 4] = [
        (Speed::High, "tasks.speed.high", "High"),
        (Speed::Normal, "tasks.speed.normal", "Normal"),
        (Speed::Low, "tasks.speed.low", "Low"),
        (Speed::Paused, "tasks.speed.paused", "Paused"),
    ];

    fn pause(self) -> Option<Duration> {
        match self {
            Speed::High => Some(Duration::from_millis(500)),
            Speed::Normal => Some(Duration::from_secs(1)),
            Speed::Low => Some(Duration::from_secs(4)),
            Speed::Paused => None,
        }
    }
}

/// The pages of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tab {
    #[default]
    Applications,
    Processes,
    Performance,
    Startup,
    Problems,
}

impl Tab {
    pub const ALL: [(Tab, &str, &str); 5] = [
        (Tab::Applications, "tasks.applications-tab", "Applications"),
        (Tab::Processes, "tasks.processes-tab", "Processes"),
        (Tab::Performance, "tasks.performance-tab", "Performance"),
        (Tab::Startup, "tasks.startup-tab", "Startup"),
        (Tab::Problems, "tasks.problems-tab", "Problems"),
    ];
}

/// The pages of its properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    General,
    /// Only if the watcher has something to say.
    Signs,
    Threads,
    Files,
}

/// Properties of one process, in a window of their own.
pub(crate) struct Sheet {
    pub key: (i32, u64),
    pub page: Page,
    pub threads: Vec<Thread>,
    /// `None` if only root may know.
    pub files: Option<Vec<String>>,
}

/// What is about to end, once somebody says yes.
pub(crate) struct Ending {
    pub question: words::Question,
    whom: Vec<Whom>,
    /// The app behind a window. It was asked to close already, or can't hear that.
    is_app: bool,
}

/// Choices in the profile. The disabled startup entries travel with the enabled ones.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Choices {
    tab: Tab,
    speed: Speed,
    system: bool,
    more: BTreeSet<String>,
    applications: Json,
    processes: Json,
    problems: Json,
    startups: Json,
}

pub struct TaskManager {
    outside: Box<dyn Outside>,
    pub(crate) look: Option<Look>,
    /// How many logical processors each process used since the last look.
    pub(crate) shares: HashMap<i32, f64>,
    pub(crate) history: History,
    /// All windows, the oldest first.
    windows: Vec<Window>,
    locked: bool,
    shown: bool,
    looking: bool,
    /// Counts the reasons to look, so that an alarm that was set before the last one does nothing.
    turn: u64,
    pub(crate) speed: Speed,
    /// A balloon or Go to process can temporarily show another page or more rows.
    chosen_tab: Tab,
    chosen_system: bool,
    pub(crate) tab: Tab,
    /// The window that somebody has chosen, and the one that they came from. See [`TaskManager::task`].
    task: Option<u64>,
    from: Option<u64>,
    pub(crate) process: Option<(i32, u64)>,
    /// Those of the system show as well.
    pub(crate) system: bool,
    /// Columns that aren't there from the start.
    pub(crate) more: BTreeSet<String>,
    pub(crate) applications: Columns,
    pub(crate) processes: Columns,
    pub(crate) watched: Option<Watched>,
    /// What is chosen of what was noticed.
    problem: Option<u32>,
    pub(crate) problems: Columns,
    /// What the profile starts at sign-in, and what was turned off here.
    entries: Option<StartupList>,
    /// Whether anybody follows the profile already.
    follows_profile: bool,
    /// The chosen row of them.
    pub(crate) startup: Option<usize>,
    pub(crate) startups: Columns,
    /// The window with all apps is open, with this one chosen.
    adding: Option<Option<usize>>,
    pub(crate) catalog: Catalog,
    pictures: Pictures,
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) ending: Option<Ending>,
    pub(crate) trouble: Option<String>,
    /// What was typed for a new task.
    pub(crate) new: Option<String>,
}

impl TaskManager {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> TaskManager {
        TaskManager::with(Here::default(), start, cx)
    }

    /// With another computer, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> TaskManager {
        let saved: Choices = cx.preferences_as();
        let mut app = TaskManager {
            outside: Box::new(outside),
            look: None,
            shares: HashMap::new(),
            history: History::default(),
            windows: Vec::new(),
            locked: false,
            shown: true,
            looking: false,
            turn: 0,
            speed: saved.speed,
            chosen_tab: saved.tab,
            chosen_system: saved.system,
            tab: saved.tab,
            task: None,
            from: None,
            process: None,
            system: saved.system,
            applications: view::applications_columns().restored(&saved.applications),
            processes: view::processes_columns(&saved.more).restored(&saved.processes),
            more: saved.more,
            watched: None,
            problem: None,
            problems: problems::columns().restored(&saved.problems),
            entries: None,
            follows_profile: false,
            startup: None,
            startups: startup::columns().restored(&saved.startups),
            adding: None,
            catalog: Catalog::default(),
            pictures: Pictures::default(),
            sheets: Vec::new(),
            ending: None,
            trouble: None,
            new: None,
        };
        cx.desktop(ToCompositor::Watch {
            what: vec![Topic::Windows, Topic::Lock],
        });
        app.outside.apps(cx);
        app.look(cx);
        app.outside.watcher(cx);
        app.show(&start.args);
        app.follow_profile(cx);
        app
    }

    /// A balloon of the watcher's leads to its page.
    fn show(&mut self, words: &[String]) {
        if words.iter().any(|word| word == "problems") {
            (self.tab, self.problem) = (Tab::Problems, None);
        }
    }

    /// Only once somebody wants to see what starts.
    fn follow_profile(&mut self, cx: &mut Cx<Msg>) {
        if self.tab == Tab::Startup && !std::mem::replace(&mut self.follows_profile, true) {
            self.outside.startup(cx);
        }
    }

    pub(crate) fn startup_rows(&self) -> Option<Vec<(&Startup, bool)>> {
        let entries = self.entries.as_ref()?;
        Some(startup::rows(&entries.on, &entries.off))
    }

    /// Turns the chosen one on or off.
    fn turn_startup(&mut self, cx: &mut Cx<Msg>) {
        let chosen = self.startup;
        let chosen = chosen.and_then(|at| self.startup_rows()?.get(at).copied());
        let Some((entry, starts)) = chosen.map(|(entry, starts)| (entry.clone(), starts)) else {
            return;
        };
        if let Some(entries) = &self.entries {
            self.outside
                .set_startup(entries.target.clone(), entry, !starts, cx);
        }
    }

    fn add_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), &event.what) {
            (startup::APPS, What::Select(chosen)) => self.adding = Some(chosen.lead),
            ("add.ok", What::Activate) | (startup::APPS, What::Open(_)) => {
                let at = self.adding.take().flatten();
                let app = at.and_then(|at| Some(startup::choice(self).get(at)?.id.clone()));
                let entry = Startup {
                    open: app,
                    run: None,
                };
                if let Some(entries) = &self.entries
                    && entry.open.is_some()
                    && !entries.on.contains(&entry)
                {
                    self.outside
                        .set_startup(entries.target.clone(), entry, true, cx);
                }
            }
            ("add.cancel", What::Activate) | (_, What::Close | What::Cancel) => self.adding = None,
            _ => {}
        }
    }

    /// Whether somebody can see the numbers.
    fn is_seen(&self) -> bool {
        self.shown && !self.locked
    }

    fn look(&mut self, cx: &mut Cx<Msg>) {
        self.turn += 1;
        if !self.looking {
            self.looking = true;
            self.outside.look(cx);
            for sheet in self
                .sheets
                .iter()
                .filter(|sheet| matches!(sheet.page, Page::Threads | Page::Files))
            {
                if let Some(process) = self.find(sheet.key) {
                    let whom = Whom::from(process);
                    self.outside.details(whom, cx);
                }
            }
        }
    }

    /// The next look comes by itself, as long as somebody sees it.
    fn go_on(&mut self, cx: &mut Cx<Msg>) {
        self.turn += 1;
        if let Some(pause) = self.speed.pause().filter(|_| self.is_seen()) {
            cx.after(pause, Msg::Again(self.turn));
        }
    }

    /// The window can be seen again, or not any more.
    fn seen(&mut self, before: bool, cx: &mut Cx<Msg>) {
        match (before, self.is_seen()) {
            (false, true) => {
                self.history.gap();
                self.shares.clear();
                if self.speed != Speed::Paused {
                    self.look(cx);
                }
            }
            // The alarm that is set does nothing any more.
            (true, false) => self.turn += 1,
            _ => {}
        }
    }

    fn looked(&mut self, now: Look, cx: &mut Cx<Msg>) {
        self.looking = false;
        // What was measured over a time in which nobody looked says little about now.
        let before = self.look.take().filter(|before| {
            let pause = self.speed.pause().unwrap_or(Duration::MAX);
            now.at.saturating_duration_since(before.at) < pause.saturating_mul(4)
        });
        self.history.add(before.as_ref(), &now);
        self.shares = before
            .as_ref()
            .map(|before| cpu_usage(before, &now))
            .unwrap_or_default();
        self.sheets.retain(|sheet| {
            now.get(sheet.key.0)
                .is_some_and(|process| process.start == sheet.key.1)
        });
        // The first one has nothing to compare with, so the second one comes soon.
        let is_first = before.is_none();
        self.look = Some(now);
        if is_first && self.is_seen() && self.speed != Speed::Paused {
            self.turn += 1;
            cx.after(Duration::from_millis(200), Msg::Again(self.turn));
        } else {
            self.go_on(cx);
        }
    }

    pub(crate) fn find(&self, key: (i32, u64)) -> Option<&Process> {
        let process = self.look.as_ref()?.get(key.0)?;
        (process.start == key.1).then_some(process)
    }

    /// The windows that somebody could mean, sorted as the list is. What doesn't respond is at the top.
    pub(crate) fn tasks(&self) -> Vec<(&Window, Installed)> {
        let windows = self
            .windows
            .iter()
            .filter(|window| window.parent.is_none())
            // The taskbar's windows are questions, such as the one about an app that doesn't answer.
            .filter(|window| ![APP.id, "taskbar"].contains(&&*window.app));
        let mut tasks: Vec<_> = windows
            .map(|window| (window, self.catalog.of_window(&window.app)))
            .collect();
        let (by, backwards) = self.applications.sort().unwrap_or(("task", false));
        tasks.sort_by_cached_key(|(window, app)| {
            let title = words::title(window, &app.name).to_lowercase();
            (
                if by == "status" {
                    window.app.clone()
                } else {
                    String::new()
                },
                title,
                window.id,
            )
        });
        if backwards {
            tasks.reverse();
        }
        // Whoever comes because of one that is stuck finds it at the top.
        tasks.sort_by_key(|(window, _)| !window.silent);
        tasks
    }

    /// The window that is chosen, or that somebody most likely means.
    pub(crate) fn task(&self) -> Option<&Window> {
        let tasks = self.tasks();
        let of = |id: Option<u64>| tasks.iter().find(|(window, _)| Some(window.id) == id);
        let silent = || tasks.iter().find(|(window, _)| window.silent);
        let found = of(self.task).or_else(silent);
        let found = found.or_else(|| of(self.from)).or_else(|| tasks.first());
        found.map(|(window, _)| *window)
    }

    /// The processes that the list shows, in its order.
    pub(crate) fn rows(&self) -> Vec<&Process> {
        let Some(look) = &self.look else {
            return Vec::new();
        };
        let desktop = look.desktop();
        let wanted = |process: &&Process| {
            self.system || desktop.has_opened(process) || self.has_a_window(process, &desktop)
        };
        let mut rows: Vec<&Process> = look.processes.iter().filter(wanted).collect();
        let (by, backwards) = self.processes.sort().unwrap_or(("cpu", true));
        let share = |process: &Process| {
            (self.shares.get(&process.pid).copied().unwrap_or(0.0) * 10_000.0) as u64
        };
        rows.sort_by(|a, b| {
            let number = |value: fn(&Process) -> u64| value(a).cmp(&value(b));
            let order = match by {
                "pid" => a.pid.cmp(&b.pid),
                "cpu" => share(a).cmp(&share(b)).then(a.used.cmp(&b.used)),
                "time" => number(|process| process.used),
                "memory" => number(|process| process.memory),
                "threads" => number(|process| process.threads.into()),
                "user" => number(|process| process.user.into()),
                "status" => self.state(a).cmp(self.state(b)),
                _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            };
            let order = if backwards { order.reverse() } else { order };
            order
                .then_with(|| a.name.cmp(&b.name))
                .then(a.pid.cmp(&b.pid))
        });
        rows
    }

    /// Whether it shows a window of an app, although it wasn't started as one. The desktop is the same program as the windows of
    /// Explorer. Others in the group of the desktop only show windows for somebody else, such as for older apps.
    fn has_a_window(&self, process: &Process, desktop: &Desktop) -> bool {
        let own = process.name.strip_prefix("doma-");
        let of_it = |window: &&Window| window.pid == Some(process.pid as u32);
        self.windows.iter().filter(of_it).any(|window| {
            self.catalog.find(&window.app).is_some()
                && (own == Some(&window.app) || !desktop.is_in(process))
        })
    }

    /// What there is to say about a process, in one or two words.
    pub(crate) fn state(&self, process: &Process) -> &'static str {
        match process.state {
            _ if process.is_held() => "Stopped",
            _ if self.is_silent(process) => "Not responding",
            'Z' => "Ended",
            _ => "",
        }
    }

    /// Whether it has a window and doesn't answer.
    fn is_silent(&self, process: &Process) -> bool {
        let mut windows = self.windows.iter();
        windows.any(|window| window.silent && window.pid == Some(process.pid as u32))
    }

    /// How busy all processors together are, from 0 to 1. `None` until there were two looks.
    pub(crate) fn busy(&self) -> Option<f32> {
        let last = |(busy, _): &(crate::history::Line, _)| busy.values().last().copied();
        let cores: Vec<f32> = self
            .history
            .cores
            .iter()
            .filter_map(last)
            .filter(|share| !share.is_nan())
            .collect();
        (!cores.is_empty()).then(|| cores.iter().sum::<f32>() / cores.len() as f32)
    }

    /// Seconds since a process started.
    pub(crate) fn runs_for(&self, process: &Process) -> Option<u64> {
        let up = self.look.as_ref()?.computer.up;
        Some((up - process.start as f64 / doma_processes::TICKS).max(0.0) as u64)
    }

    pub(crate) fn used(&self) -> f64 {
        self.look.as_ref().map_or(0.0, used)
    }

    /// The window of a process, or of the one that has started it: Firefox shows each page with another process.
    fn window_of(&self, process: &Process) -> Option<&Window> {
        let own = |pid: i32| {
            let mut windows = self.windows.iter();
            windows.find(|window| window.pid == Some(pid as u32))
        };
        let above = |process: &&Process| self.look.as_ref()?.get(process.parent);
        let mut line = std::iter::successors(Some(process), above).take(8);
        line.find_map(|process| own(process.pid))
    }

    /// The icon of a process: that of the app whose window it has, or one that has its name.
    pub(crate) fn icon_of(&self, process: &Process, size: f32) -> View {
        let window = self.window_of(process);
        let app = window.map_or_else(|| process.name.to_string(), |window| window.app.clone());
        let app = app.strip_prefix("doma-").unwrap_or(&app);
        self.icon(&self.catalog.of_window(app).icon, size)
    }

    /// That of an app, by one of its names.
    pub(crate) fn app_icon(&self, app: &str) -> Icon {
        self.catalog.of_window(app).icon
    }

    pub(crate) fn icon(&self, icon: &Icon, size: f32) -> View {
        match icon {
            Icon::Look(name) => doma_toolkit::icon(name.as_str(), size),
            Icon::File(path) => match self.pictures.get(path) {
                Some(picture) => image(picture, Fit::Whole).size(size, size).rigid(),
                None => doma_toolkit::icon("app", size),
            },
        }
    }

    /// Reads the icons that the windows need and that nobody has read yet.
    fn read_pictures(&mut self, cx: &mut Cx<Msg>) {
        let noticed = self.watched.iter().flat_map(|watched| &watched.noticed);
        let noticed = noticed.map(|noticed| self.app_icon(&noticed.app));
        let tasks = self.tasks().into_iter().map(|(_, app)| app.icon);
        let starts = self
            .entries
            .iter()
            .flat_map(|entries| entries.on.iter().chain(&entries.off));
        let starts = starts.filter_map(|entry| Some(self.app_icon(entry.open.as_deref()?)));
        let all = self.adding.is_some().then(|| startup::choice(self));
        let all = all.into_iter().flatten().map(|app| app.icon.clone());
        let icons: Vec<PathBuf> = tasks
            .chain(noticed)
            .chain(starts)
            .chain(all)
            .filter_map(|icon| match icon {
                Icon::File(path) => Some(path),
                Icon::Look(_) => None,
            })
            .collect();
        let missing = self.pictures.missing(&icons);
        if !missing.is_empty() {
            self.pictures.begun(&missing);
            self.outside.pictures(missing, cx);
        }
    }

    fn act(&self, window: u64, action: WindowAction, cx: &mut Cx<Msg>) {
        cx.desktop(ToCompositor::Window { id: window, action });
    }

    /// Asks the app to close its window. If it hasn't after a while, or if it doesn't answer anyway, somebody is asked.
    fn end_task(&mut self, cx: &mut Cx<Msg>) {
        let Some((id, silent)) = self.task().map(|window| (window.id, window.silent)) else {
            return;
        };
        if silent {
            return self.ask_about_app(id, words::silent);
        }
        self.act(id, WindowAction::Close, cx);
        cx.after(CLOSES_WITHIN, Msg::Closing(id));
    }

    fn closing(&mut self, id: u64) {
        let is_silent = |window: &Window| window.id == id && window.silent;
        // The app has a question of its own, or the taskbar asks already.
        let is_asked = |window: &Window| window.parent == Some(id) || is_silent(window);
        if !self.windows.iter().any(is_asked) {
            self.ask_about_app(id, words::still_open);
        }
    }

    /// Whether to end the app behind a window.
    fn ask_about_app(&mut self, id: u64, question: fn(&str) -> words::Question) {
        let Some(window) = self.windows.iter().find(|window| window.id == id) else {
            return;
        };
        let name = self.catalog.of_window(&window.app).name;
        let pid = window.pid;
        if let Some(process) = pid.and_then(|pid| self.look.as_ref()?.get(pid as i32)) {
            self.ending = Some(Ending {
                question: question(&name),
                whom: vec![Whom::from(process)],
                is_app: true,
            });
        }
    }

    fn end_process(&mut self, key: Option<(i32, u64)>, with_all: bool) {
        let Some((process, look)) = key.and_then(|key| self.find(key)).zip(self.look.as_ref())
        else {
            return;
        };
        let whom: Vec<Whom> = match with_all {
            true => look
                .below(process.pid)
                .into_iter()
                .map(Whom::from)
                .collect(),
            false => vec![Whom::from(process)],
        };
        self.ending = Some(Ending {
            question: words::process(process, whom.len()),
            whom,
            is_app: false,
        });
    }

    /// The entry that somebody has chosen, or else the latest one.
    pub(crate) fn problem(&self) -> Option<&Noticed> {
        let all = &self.watched.as_ref()?.noticed;
        let chosen = all.iter().find(|noticed| Some(noticed.id) == self.problem);
        chosen.or(all.first())
    }

    /// What the watcher has to say about a process.
    pub(crate) fn noticed_about(&self, (pid, start): (i32, u64)) -> Option<&Noticed> {
        let mut all = self.watched.iter().flat_map(|watched| &watched.noticed);
        all.find(|noticed| (noticed.pid, noticed.start) == (pid, start))
    }

    /// Leaves the app of an entry alone from now on, or looks after it again.
    fn leave_alone(&mut self, key: Option<(i32, u64)>, cx: &mut Cx<Msg>) {
        let noticed = match key {
            Some(key) => self.noticed_about(key),
            None => self.problem(),
        };
        let Some((noticed, watched)) = noticed.zip(self.watched.as_ref()) else {
            return;
        };
        let order = Order::LeaveAlone {
            app: noticed.app.clone(),
            name: noticed.name.clone(),
            on: !watched.left_alone.contains_key(&noticed.app),
        };
        self.outside.order(order, cx);
    }

    fn show_properties(&mut self, key: Option<(i32, u64)>, page: Page, cx: &mut Cx<Msg>) {
        let Some(process) = key.and_then(|key| self.find(key)) else {
            return;
        };
        let key = process.key();
        if self.sheets.iter().any(|sheet| sheet.key == key) {
            return cx.raise(sheet::window(key));
        }
        self.sheets.push(Sheet {
            key,
            page,
            threads: Vec::new(),
            files: Some(Vec::new()),
        });
        self.history.processes.entry(key).or_default();
    }

    fn sheet_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let Some(at) = self
            .sheets
            .iter()
            .position(|sheet| sheet::window(sheet.key) == event.window)
        else {
            return;
        };
        let key = self.sheets[at].key;
        match (event.id.as_str(), &event.what) {
            (sheet::TABS, What::Change(Value::Choice(tab))) => {
                if let Some((page, ..)) = sheet::pages(self, key).get(*tab) {
                    self.sheets[at].page = *page;
                }
                if let Some(whom) = self.find(key).map(Whom::from) {
                    self.outside.details(whom, cx);
                }
            }
            ("process.end", What::Activate) => self.end_process(Some(key), false),
            ("process.put-back", What::Activate) => {
                if let Some(id) = self.noticed_about(key).map(|noticed| noticed.id) {
                    self.outside.order(Order::PutBack(id), cx);
                }
            }
            ("process.leave-alone", What::Activate) => self.leave_alone(Some(key), cx),
            ("", What::Close | What::Cancel) | ("process.close", What::Activate) => {
                self.sheets.remove(at);
                self.history.processes.remove(&key);
            }
            _ => {}
        }
    }

    fn question_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), &event.what) {
            ("end.now", What::Activate) => {
                let Some(Ending { whom, is_app, .. }) = self.ending.take() else {
                    return;
                };
                match is_app {
                    true => whom
                        .into_iter()
                        .for_each(|app| self.outside.end_app(app, cx)),
                    false => self.outside.end(whom, cx),
                }
            }
            ("end.cancel", What::Activate) | (_, What::Close | What::Cancel) => self.ending = None,
            _ => {}
        }
    }

    fn new_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), &event.what) {
            ("new.name", What::Change(Value::Text(text))) => self.new = Some(text.clone()),
            ("new.ok", What::Activate) => {
                let line = self.new.take().unwrap_or_default();
                let mut words = line.split_whitespace().map(str::to_owned);
                if let Some(app) = words.next() {
                    self.outside.open(app, words.collect(), cx);
                }
            }
            ("new.cancel", What::Activate) | (_, What::Close | What::Cancel) => self.new = None,
            _ => {}
        }
    }

    fn main_event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            ("", What::Close) | ("tasks.close", What::Activate) => cx.quit(),
            ("", What::Shown(shown)) => {
                let before = self.is_seen();
                self.shown = shown;
                self.seen(before, cx);
            }
            (view::TABS, What::Change(Value::Choice(at))) => {
                if let Some((tab, ..)) = Tab::ALL.get(at) {
                    self.tab = *tab;
                    self.chosen_tab = *tab;
                    cx.preferences_changed();
                    self.follow_profile(cx);
                }
            }
            (view::APPLICATIONS, What::Select(chosen)) => {
                let task = chosen.lead.and_then(|at| Some(self.tasks().get(at)?.0.id));
                self.task = task.or(self.task);
            }
            (id, What::Columns(columns)) => {
                match id {
                    view::APPLICATIONS => self.applications = columns,
                    view::PROCESSES => self.processes = columns,
                    startup::LIST => self.startups = columns,
                    problems::LIST => self.problems = columns,
                    _ => return,
                }
                cx.preferences_changed();
            }
            (view::PROCESSES, What::Select(chosen)) => {
                self.process = chosen.lead.and_then(|at| Some(self.rows().get(at)?.key()));
            }
            (view::PROCESSES, What::Open(_)) | ("tasks.properties", What::Activate) => {
                self.show_properties(self.process, Page::General, cx)
            }
            (startup::LIST, What::Select(chosen)) => self.startup = chosen.lead,
            ("tasks.startup.turn", What::Activate) => self.turn_startup(cx),
            ("tasks.startup.add", What::Activate) => {
                self.adding = Some(None);
                self.read_pictures(cx);
            }
            ("tasks.startup.services", What::Activate) => {
                self.outside.open("services".into(), Vec::new(), cx);
            }
            (problems::LIST, What::Select(chosen)) => {
                let all = self.watched.iter().flat_map(|watched| &watched.noticed);
                let all: Vec<u32> = all.map(|noticed| noticed.id).collect();
                self.problem = chosen.lead.and_then(|at| all.get(at).copied());
            }
            ("tasks.why", What::Activate) | (problems::LIST, What::Open(_)) => {
                let key = self.problem().map(|noticed| (noticed.pid, noticed.start));
                self.show_properties(key, Page::Signs, cx);
            }
            ("tasks.end-it", What::Activate) => {
                let key = self.problem().map(|noticed| (noticed.pid, noticed.start));
                self.end_process(key, false);
            }
            ("tasks.put-back", What::Activate) => {
                if let Some(id) = self.problem().map(|noticed| noticed.id) {
                    self.outside.order(Order::PutBack(id), cx);
                }
            }
            ("tasks.leave-alone", What::Activate) => self.leave_alone(None, cx),
            ("tasks.clear", What::Activate) => self.outside.order(Order::Clear, cx),
            ("tasks.by-itself", What::Change(Value::Bool(on))) => {
                self.outside.order(Order::Lower(on), cx)
            }
            ("tasks.end-task", What::Activate) => self.end_task(cx),
            ("tasks.switch", What::Activate) | (view::APPLICATIONS, What::Open(_)) => {
                if let Some(id) = self.task().map(|window| window.id) {
                    self.act(id, WindowAction::Activate, cx);
                }
            }
            ("tasks.to-process", What::Activate) => {
                let pid = self.task().and_then(|window| window.pid);
                let process = pid.and_then(|pid| self.look.as_ref()?.get(pid as i32));
                if let Some(key) = process.map(Process::key) {
                    (self.tab, self.process) = (Tab::Processes, Some(key));
                    // Some windows are shown by a part of the desktop.
                    self.system |= !self.rows().iter().any(|row| row.key() == key);
                    if let Some(at) = self.rows().iter().position(|row| row.key() == key) {
                        cx.reveal(MAIN, view::PROCESSES, at);
                    }
                }
            }
            ("tasks.new", What::Activate) => {
                self.new.get_or_insert_default();
            }
            ("tasks.end-process", What::Activate) => self.end_process(self.process, false),
            ("tasks.end-tree", What::Activate) => self.end_process(self.process, true),
            ("tasks.hold", What::Activate) => {
                if let Some(process) = self.process.and_then(|key| self.find(key)) {
                    let (whom, on) = (Whom::from(process), !process.is_held());
                    self.outside.hold(whom, on, cx);
                }
            }
            ("tasks.system", What::Change(Value::Bool(on))) => {
                self.system = on;
                self.chosen_system = on;
                cx.preferences_changed();
            }
            ("tasks.refresh", What::Activate) => self.look(cx),
            ("tasks.about", What::Activate) => self.outside.open("about".into(), Vec::new(), cx),
            (id, What::Activate) => {
                if let Some((speed, ..)) = Speed::ALL.iter().find(|speed| speed.1 == id) {
                    self.speed = *speed;
                    self.go_on(cx);
                    cx.preferences_changed();
                } else if let Some(column) = id.strip_prefix("tasks.column.") {
                    if !self.more.remove(column) {
                        self.more.insert(column.to_owned());
                    }
                    let widths = self.processes.saved();
                    self.processes = view::processes_columns(&self.more).restored(&widths);
                    cx.preferences_changed();
                }
            }
            (_, What::Key(press)) if press.key == Key::Delete => match self.tab {
                Tab::Applications => self.end_task(cx),
                Tab::Processes => self.end_process(self.process, false),
                Tab::Performance | Tab::Startup | Tab::Problems => {}
            },
            _ => {}
        }
    }
}

impl App for TaskManager {
    type Msg = Msg;
    const PREFERENCES: &'static str = APP.id;

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let choices: Choices = cx.preferences_as();
        if self.chosen_tab != choices.tab {
            (self.tab, self.chosen_tab) = (choices.tab, choices.tab);
            self.follow_profile(cx);
        }
        if self.chosen_system != choices.system {
            (self.system, self.chosen_system) = (choices.system, choices.system);
        }
        if self.speed != choices.speed {
            self.speed = choices.speed;
            self.go_on(cx);
        }
        self.more = choices.more;
        self.applications = view::applications_columns().restored(&choices.applications);
        self.processes = view::processes_columns(&self.more).restored(&choices.processes);
        self.problems = problems::columns().restored(&choices.problems);
        self.startups = startup::columns().restored(&choices.startups);
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let mut all = vec![view::spec()];
        for sheet in &self.sheets {
            if let Some(process) = self.find(sheet.key) {
                all.push(sheet::spec(process));
            }
        }
        if self.new.is_some() {
            all.push(view::new_spec());
        }
        if self.adding.is_some() {
            all.push(startup::add_spec());
        }
        if self.ending.is_some() {
            all.push(WindowSpec::alert(QUESTION, APP.name, MAIN));
        }
        if self.trouble.is_some() {
            all.push(WindowSpec::alert(TROUBLE, APP.name, MAIN));
        }
        all
    }

    /// Half a window of nothing isn't worth opening. The first look takes a few thousandths of a second.
    fn not_yet(&self, window: &str) -> bool {
        window == MAIN && self.look.is_none()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            MAIN => view::main(self, cx),
            QUESTION => self
                .ending
                .as_ref()
                .map(|ending| view::question(&ending.question))
                .unwrap_or_default(),
            TROUBLE => view::trouble(self.trouble.as_deref().unwrap_or_default()),
            startup::ADD => startup::add(self, self.adding.flatten(), cx),
            NEW => view::new_task(self.new.as_deref().unwrap_or_default()),
            _ => {
                let sheet = self
                    .sheets
                    .iter()
                    .find(|sheet| sheet::window(sheet.key) == window);
                sheet
                    .map(|sheet| sheet::view(self, sheet, cx))
                    .unwrap_or_default()
            }
        }
    }

    fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
        view::row_menu(self, id)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match event.window.as_str() {
            MAIN => self.main_event(event, cx),
            QUESTION => self.question_event(&event, cx),
            NEW => self.new_event(&event, cx),
            startup::ADD => self.add_event(&event, cx),
            TROUBLE => {
                if matches!(event.what, What::Activate | What::Close | What::Cancel) {
                    self.trouble = None;
                }
            }
            _ => self.sheet_event(&event, cx),
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Looked(look) => self.looked(*look, cx),
            Msg::Details(key, threads, files) => {
                if let Some(sheet) = self.sheets.iter_mut().find(|sheet| sheet.key == key) {
                    (sheet.threads, sheet.files) = (threads, files);
                }
            }
            Msg::Done(done) => {
                self.trouble = done.err();
                if self.is_seen() {
                    self.look(cx);
                }
            }
            Msg::Open(app, files, token) => {
                cx.spawn(async move { Msg::Done(outside::open(app, files, token).await) });
            }
            Msg::Apps(catalog) => {
                self.catalog = catalog;
                self.read_pictures(cx);
            }
            Msg::Pictures(read) => self.pictures.learn(read),
            Msg::Again(turn) => {
                if turn == self.turn && self.is_seen() {
                    self.look(cx);
                }
            }
            Msg::Closing(id) => self.closing(id),
            Msg::Startup(entries) => {
                if self.entries != entries {
                    // An old row number must never act on a different command.
                    self.startup = None;
                    if self.entries.as_ref().map(|e| &e.target)
                        != entries.as_ref().map(|e| &e.target)
                    {
                        self.adding = None;
                    }
                    self.entries = entries;
                    self.read_pictures(cx);
                }
            }
            Msg::Watched(watched) => {
                self.watched = watched.map(|watched| *watched);
                self.read_pictures(cx);
            }
        }
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        match line {
            ToProgram::Windows { list } => {
                self.windows.clone_from(list);
                // The one that somebody came from, because Task Manager itself isn't there yet.
                let active = list
                    .iter()
                    .find(|window| window.active && window.app != APP.id);
                let from = active.map(|window| window.parent.unwrap_or(window.id));
                self.from = self.from.or(from);
                self.read_pictures(cx);
            }
            ToProgram::WindowChanged { window } => {
                match self.windows.iter_mut().find(|known| known.id == window.id) {
                    Some(known) => *known = window.clone(),
                    None => self.windows.push(window.clone()),
                }
                self.read_pictures(cx);
            }
            ToProgram::WindowClosed { id } => self.windows.retain(|window| window.id != *id),
            ToProgram::Lock { state } => {
                let before = self.is_seen();
                self.locked = *state != LockState::Open;
                self.seen(before, cx);
            }
            _ => {}
        }
    }

    fn called(&mut self, words: Vec<String>, _: &mut Cx<Msg>) {
        self.show(&words);
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        match list {
            view::PROCESSES => {
                let pid = name
                    .strip_prefix("tasks.process.")
                    .and_then(|pid| pid.parse().ok());
                let rows = self.rows();
                rows.iter()
                    .position(|row| pid == Some(row.pid) || *row.name == *name)
            }
            view::APPLICATIONS => self
                .tasks()
                .iter()
                .position(|(window, app)| words::title(window, &app.name) == name),
            _ => None,
        }
    }

    fn preferences(&self) -> Json {
        let saved = Choices {
            tab: self.chosen_tab,
            speed: self.speed,
            system: self.chosen_system,
            more: self.more.clone(),
            applications: self.applications.saved(),
            processes: self.processes.saved(),
            problems: self.problems.saved(),
            startups: self.startups.saved(),
        };
        serde_json::to_value(saved).unwrap_or_default()
    }
}
