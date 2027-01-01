//! Build Monitor. The list follows one directory and reads one changed record at
//! a time. `outside` is the only part that talks to the computer. `view` and
//! `settings` make windows, `report` and `table` interpret measured work.

mod jobs;
mod layout;
mod outside;
mod report;
mod resources;
mod settings;
mod table;
mod tools;
mod view;

use doma_build_server::{BuildMode, Record, Server, Settings as Host, State, ToolProject, Wait};
use doma_toolkit::*;
use notify::RecommendedWatcher;
use outside::{Action, Done, Reader, Updates};
use table::{Grid, Page};

pub const APP: AppInfo = AppInfo {
    id: "builds",
    name: "Build Monitor",
};
const MAIN: &str = "main";
const LIST: &str = "builds.history";
const LIVE: &str = "builds.live";
const SETTINGS: &str = "builds.settings";
const WIZARD: &str = "builds.wizard";
const TURN_OFF: &str = "builds.turn-off";
const PROBLEM: &str = "builds.problem";

pub struct Message(News);

enum News {
    Changed,
    Part(Box<Updates>),
    Read(
        Option<Result<RecommendedWatcher, String>>,
        Result<(), String>,
    ),
    Action(String, Result<Done, String>),
    /// Nobody waits for the local build server any more. What Cargo goes by, and what is left of the wait.
    Stopped(Result<(Host, Option<Wait>), String>),
    Expire(u64),
    ReadingExpired(std::time::Instant),
    Opened(Result<(), String>),
    Layout(String, Box<doma_bus::preferences::Builds>),
    ProfileUnavailable(String),
    SaveLayout,
    LayoutSaved(String, Result<(), String>),
}

/// What the window asks for. A harness has nobody who does that.
#[derive(Clone, Copy)]
pub struct Hands {
    pub set: fn(&State, &Host) -> anyhow::Result<()>,
    pub stop_waiting: fn(&State) -> anyhow::Result<()>,
}

impl Default for Hands {
    fn default() -> Self {
        Self {
            set: State::set_settings,
            stop_waiting: State::stop_waiting,
        }
    }
}

#[derive(Default)]
struct Settings {
    /// What the profile says. The controls change this.
    host: Host,
    /// Whether `runs` has been read. Until then, the window claims nothing about the server.
    known: bool,
    /// What Cargo goes by. A profile that has just arrived can be ahead of it.
    runs: Host,
    wait: Option<Wait>,
    stopping: bool,
    /// Open while the window shows, so that nobody else tells the owner how the wait has ended.
    watched: Option<std::fs::File>,
    page: usize,
    projects: Vec<ToolProject>,
    /// Each with permissions of its own, so copies of one project aren’t together here.
    sandboxes: Vec<ToolProject>,
    /// Whether both lists have been read.
    listed: bool,
    resources: resources::Resources,
    tools: tools::Tools,
    remote: Option<Server>,
    preferred_remote: Option<std::net::SocketAddr>,
    wizard: Option<settings::Wizard>,
    asks_off: bool,
    invitation: Option<String>,
    version: u64,
    warning: Option<String>,
}

pub struct Monitor {
    preferences: layout::Preferences,
    reader: Option<Reader>,
    hands: Hands,
    ready: bool,
    warning: Option<String>,
    main: bool,
    settings: bool,
    options: Settings,
    busy: Option<&'static str>,
    error: Option<String>,
    records: Vec<Record>,
    current: Option<String>,
    previous: Option<String>,
    columns: Columns,
    live_columns: Columns,
    expiry: Option<std::time::Instant>,
    split: Option<f32>,
    page: Page,
    grid: Grid,
    suites: bool,
    log: Option<Words>,
    wrap: bool,
}

fn settings_requested(args: &[String]) -> bool {
    args.iter()
        .any(|s| matches!(s.as_str(), "--settings" | "doma:builds/settings"))
}

impl Monitor {
    pub fn new(start: Start, cx: &mut Cx<Message>) -> Self {
        let mut app = Self::with(start, cx, State::discover(), Hands::default());
        app.follow_profile(cx);
        app
    }

    /// Supply independent state and an isolated service manager in a harness.
    pub fn with(
        start: Start,
        cx: &mut Cx<Message>,
        state: anyhow::Result<State>,
        hands: Hands,
    ) -> Self {
        let settings = settings_requested(&start.args);
        let mut app = Self {
            preferences: layout::Preferences::default(),
            ready: false,
            main: !settings,
            settings: false,
            warning: None,
            reader: None,
            hands,
            options: Settings::default(),
            busy: None,
            error: None,
            records: vec![],
            current: None,
            previous: None,
            columns: jobs::view::columns(false, false),
            live_columns: jobs::view::columns(true, false),
            expiry: None,
            split: None,
            page: Page::Overview,
            grid: Grid::default(),
            suites: false,
            log: None,
            wrap: false,
        };
        match state {
            Ok(state) => app.reader = Some(Reader::new(state)),
            Err(e) => {
                app.ready = true;
                app.error = Some(e.to_string());
            }
        }
        app.shows_settings(settings);
        app.read(cx);
        app
    }

    fn shows_settings(&mut self, shows: bool) {
        self.settings = shows;
        let reader = self.reader.as_ref().filter(|_| shows);
        self.options.watched = reader.and_then(|reader| reader.state.watch().ok());
    }

    fn read(&mut self, cx: &mut Cx<Message>) {
        if let Some(reader) = &mut self.reader {
            let output = if self.page == Page::Output {
                self.current.as_deref()
            } else {
                None
            };
            reader.read(output, self.settings, self.main, cx);
        }
    }

    fn refresh(&mut self, cx: &mut Cx<Message>) {
        if let Some(reader) = &self.reader {
            reader.pending.refresh();
            self.read(cx);
        }
    }

    fn selected(&self) -> Option<&Record> {
        self.find(self.current.as_deref()?)
    }

    fn find(&self, id: &str) -> Option<&Record> {
        self.records.iter().find(|r| r.id == id)
    }

    fn others(&self) -> Vec<&Record> {
        let mut others: Vec<_> = self
            .records
            .iter()
            .filter(|item| item.status.is_some() && Some(&item.id) != self.current.as_ref())
            .collect();
        others.sort_by_key(|item| std::cmp::Reverse(item.started_ms));
        others
    }

    fn read_details(&mut self, preserve: bool, cx: &mut Cx<Message>) {
        let Some(item) = self.selected() else {
            self.grid = Grid::default();
            self.log = None;
            return;
        };
        if self.page == Page::Output {
            if let Some(reader) = &self.reader {
                reader.pending.log(&item.id);
                self.read(cx);
            }
            return;
        }
        if self.page == Page::Compare {
            let others = self.others();
            let first = others
                .iter()
                .find(|r| self.previous.as_ref() == Some(&r.id))
                .or_else(|| {
                    others.iter().find(|r| {
                        r.project == item.project
                            && r.args == item.args
                            && r.started_ms <= item.started_ms
                    })
                })
                .or_else(|| others.iter().find(|r| r.project == item.project))
                .or_else(|| others.first());
            self.previous = first.map(|r| r.id.clone());
        }
        let item = self.selected().unwrap();
        let before = self.previous.as_deref().and_then(|id| self.find(id));
        let mut grid = Grid::from_item(item, self.page, before, self.suites);
        if preserve {
            grid.search(std::mem::take(&mut self.grid.filter));
            if self.grid.columns.shown().count() == grid.columns.shown().count() {
                grid.sort(std::mem::take(&mut self.grid.columns));
            }
        }
        self.grid = grid;
    }

    fn apply(&mut self, updates: Updates, cx: &mut Cx<Message>) {
        if let Some(tools) = updates.tools
            && self.preferences.write.is_none()
        {
            self.options.tools.saved = tools;
        }
        if let Some(projects) = updates.catalog {
            self.options.update_catalog(projects);
        }
        if let Some(wait) = updates.wait {
            self.options.wait = wait;
        }
        if let Some((host, remote)) = updates.settings {
            self.options.known = true;
            self.options.runs = host.clone();
            if self.preferences.write.is_none() {
                self.options.preferred_remote = updates.preferred_remote;
                self.options.host = host;
            }
            if !self.options.host.enabled || !self.options.host.incoming {
                self.options.invitation = None;
            }
            match remote {
                Ok(server) => {
                    self.options.remote = server;
                    self.options.warning = None;
                }
                Err(e) => {
                    self.options.remote = None;
                    self.options.warning = Some(e);
                }
            }
        }
        let first = self.records.is_empty();
        let was_live = self.selected().is_some_and(|r| r.status.is_none());
        let mut changed = updates.history;
        let mut refresh = updates.history;
        if updates.history {
            self.records.clear();
        }
        for (id, item) in updates.jobs {
            if self.current.as_ref() == Some(&id)
                || self.page == Page::Compare && self.previous.as_ref() == Some(&id)
            {
                refresh = true;
            }
            if !updates.history {
                self.records.retain(|old| old.id != id);
            }
            if let Some(item) = item {
                self.records.push(item);
            }
            changed = true;
        }
        if changed {
            self.readings(cx);
            if self.selected().is_none() {
                // A removed report must never transfer a pending Cancel to
                // the job that took its place.
                self.current = self.records.first().filter(|_| first).map(|r| r.id.clone());
                self.log = None;
                self.previous = None;
                self.suites = false;
                self.read_details(false, cx);
            } else if was_live && self.selected().is_some_and(|r| r.status.is_some()) {
                self.reveal_selection(cx);
                self.read_details(true, cx);
            } else if refresh && self.page != Page::Output
                || self.page == Page::Compare && self.previous.is_none()
            {
                self.read_details(true, cx);
            }
        }
        if let Some((id, text)) = updates.log
            && self.current.as_ref() == Some(&id)
            && self.page == Page::Output
        {
            self.log = Some(text);
        }
    }

    fn select(&mut self, list: &str, index: usize, cx: &mut Cx<Message>) {
        let Some(item) = self.jobs(list).get(index) else {
            return;
        };
        if self.current.as_ref() == Some(&item.id) {
            return;
        }
        self.current = Some(item.id.clone());
        self.previous = None;
        self.suites = false;
        self.log = None;
        self.read_details(false, cx);
        cx.reveal(MAIN, table::DETAILS, 0);
    }

    fn switch(&mut self, page: Page, cx: &mut Cx<Message>) {
        if self.page == page {
            return;
        }
        self.page = page;
        self.log = None;
        self.read_details(false, cx);
        cx.reveal(MAIN, table::DETAILS, 0);
    }

    fn act(&mut self, action: Action, cx: &mut Cx<Message>) {
        let Some(reader) = &self.reader else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(match &action {
            Action::Connect(_, _) => "Connecting…",
            Action::Apply(_) | Action::Tools(_) => "Applying settings…",
            Action::Code => "Creating a code…",
            Action::Cancel(_) => "Cancelling the build…",
        });
        let state = if !matches!(action, Action::Cancel(_) | Action::Code)
            && self.preferences.write.is_some()
        {
            let Some(editor) = &self.preferences.editor else {
                self.busy = None;
                self.error = Some("Unable to follow the profile.".into());
                return;
            };
            editor.clone()
        } else {
            reader.state.clone()
        };
        let target = self.preferences.target.clone();
        let hands = self.hands;
        cx.work(move || {
            Message(News::Action(
                target,
                action.execute(&state, hands).map_err(|e| format!("{e:#}")),
            ))
        });
    }

    fn done(&mut self, done: Result<Done, String>, cx: &mut Cx<Message>) {
        self.busy = None;
        match done {
            Ok(Done::Tools(saved)) => {
                let saved = if self.preferences.write.is_some() {
                    self.options.tools.saved.clone()
                } else {
                    saved
                };
                self.options.tools_saved(saved, cx);
            }
            Ok(Done::Applied(runs, wait)) => {
                self.options.resources.saved(runs.limits);
                self.follows(runs, wait);
            }
            Ok(Done::Connected(server)) => {
                self.options.preferred_remote = Some(server.address);
                self.options.remote = Some(server);
                for host in [&mut self.options.host, &mut self.options.runs] {
                    host.mode = BuildMode::Remote;
                    host.enabled = true;
                    host.incoming = false;
                }
                self.options.invitation = None;
                self.options.warning = None;
                self.options.wizard = None;
            }
            Ok(Done::Code(code)) => {
                self.options.invitation = Some(code);
                self.options.version += 1;
                cx.after(
                    std::time::Duration::from_secs(600),
                    Message(News::Expire(self.options.version)),
                );
            }
            Ok(Done::Cancelled) => {}
            Err(error) => self.error = Some(error),
        }
    }

    fn follows(&mut self, runs: Host, wait: Option<Wait>) {
        if !runs.enabled || !runs.incoming {
            self.options.invitation = None;
        }
        if self.preferences.write.is_none() {
            self.options.host = runs.clone();
        }
        self.options.runs = runs;
        self.options.wait = wait;
    }

    /// Works during a change, too, because that can be what waits.
    fn stop_waiting(&mut self, cx: &mut Cx<Message>) {
        let edits = self.preferences.editor.as_ref();
        let Some(state) = edits.or(self.reader.as_ref().map(|reader| &reader.state)) else {
            return;
        };
        if std::mem::replace(&mut self.options.stopping, true) {
            return;
        }
        let (state, stop) = (state.clone(), self.hands.stop_waiting);
        cx.work(move || {
            let stopped = stop(&state).and_then(|()| Ok((state.settings_in_use()?, state.wait())));
            Message(News::Stopped(stopped.map_err(|e| format!("{e:#}"))))
        });
    }

    /// The reports are read only now, if Build server was open alone.
    fn show_monitor(&mut self, cx: &mut Cx<Message>) {
        if !std::mem::replace(&mut self.main, true) {
            self.ready = self.reader.is_none();
            self.read(cx);
        }
        cx.raise(MAIN);
    }

    fn show_settings(&mut self, cx: &mut Cx<Message>) {
        if self.settings {
            cx.raise(SETTINGS);
        } else {
            self.shows_settings(true);
            if let Some(reader) = &self.reader {
                reader.pending.catalog();
                self.read(cx);
            }
        }
    }

    fn settings_event(&mut self, event: Event, cx: &mut Cx<Message>) {
        let options = &mut self.options;
        match (event.id.as_str(), event.what) {
            ("builds.properties", What::Change(Value::Choice(page))) => options.page = page,
            (id, what) if id.starts_with("limits.") => self.resource_event(id, what, cx),
            (id, what) if id.starts_with("tools.") => self.tools_event(id, what, cx),
            ("builds.enable", What::Change(Value::Bool(on))) => {
                let mut host = options.host.clone();
                host.incoming = on;
                // Without other computers, nobody uses a server that ran only for them.
                host.enabled &= host.in_use();
                self.act(Action::Apply(host), cx);
            }
            ("builds.set-up", What::Activate) => self.set_up(),
            ("builds.off", What::Activate) if options.host.shared() => options.asks_off = true,
            ("builds.off", What::Activate) => self.turn_off(cx),
            ("builds.stop-wait", What::Activate) => self.stop_waiting(cx),
            ("builds.again", What::Activate) => {
                // A profile that has arrived says already what it wants.
                let host = match options.host.serving() {
                    true => options.host.clone(),
                    false => options.host.clone().local(),
                };
                self.act(Action::Apply(host), cx);
            }
            ("builds.invite", What::Activate) => self.act(Action::Code, cx),
            ("builds.monitor", What::Activate) => {
                options.invitation = None;
                self.show_monitor(cx);
                self.shows_settings(false);
            }
            ("builds.done", What::Activate) | ("", What::Close | What::Cancel)
                if self.busy.is_none() || options.waits().is_some() =>
            {
                options.invitation = None;
                self.shows_settings(false);
                if !self.main {
                    cx.quit();
                }
            }
            _ => {}
        }
    }

    fn monitor_event(&mut self, event: Event, cx: &mut Cx<Message>) {
        match (event.id.as_str(), event.what) {
            ("builds.exit", What::Activate) | ("", What::Close) => self.close_monitor(cx),
            ("builds.configure" | "builds.setup", What::Activate) => self.show_settings(cx),
            ("builds.refresh", What::Activate) => self.refresh(cx),
            ("builds.compare", What::Activate) => self.switch(Page::Compare, cx),
            ("builds.view-output", What::Activate) => self.switch(Page::Output, cx),
            ("builds.copy", What::Activate) => {
                if let Some(item) = self.selected() {
                    cx.copy(report::command(&item.args));
                }
            }
            ("builds.copy-row", What::Activate) => {
                if let Some(value) = self.grid.contents() {
                    cx.copy(value);
                }
            }
            ("builds.stop", What::Activate) => {
                if let Some(item) = self.selected().filter(|r| r.status.is_none()) {
                    self.act(Action::Cancel(item.id.clone()), cx);
                }
            }
            ("builds.split", What::Change(Value::Number(size))) => {
                self.split = Some(size as f32);
                self.layout_changed(cx);
            }
            (id @ (LIST | LIVE), What::Select(selection)) => {
                if let Some(n) = selection.lead {
                    self.select(id, n, cx);
                }
            }
            (id @ (LIST | LIVE), What::Open(index)) => {
                // The first click selected a job. If that row moved before
                // the second press, don't open the replacement's log.
                if self
                    .jobs(id)
                    .get(index)
                    .is_some_and(|r| Some(&r.id) == self.current.as_ref())
                {
                    self.switch(Page::Output, cx);
                }
            }
            (id @ (LIST | LIVE), What::Columns(columns)) => self.change_columns(id, columns, cx),
            ("builds.tabs", What::Change(Value::Choice(i))) => {
                if let Some(page) = Page::ALL.get(i) {
                    self.switch(*page, cx);
                }
            }
            ("builds.filter", What::Change(Value::Text(filter))) => {
                self.grid.search(filter);
                cx.reveal(MAIN, table::DETAILS, 0);
            }
            ("builds.suites", What::Change(Value::Bool(on))) => {
                self.suites = on;
                self.read_details(false, cx);
            }
            ("builds.wrap", What::Change(Value::Bool(on))) => {
                self.wrap = on;
                self.layout_changed(cx);
            }
            ("builds.other", What::Change(Value::Choice(at))) => {
                self.previous = self.others().get(at).map(|r| r.id.clone());
                self.read_details(false, cx);
            }
            (table::DETAILS, What::Select(selection)) => self.grid.select(selection.lead),
            (table::DETAILS, What::Columns(columns)) => self.grid.sort(columns),
            (table::DETAILS, What::Open(_)) if self.page == Page::Tests => {
                self.switch(Page::Output, cx)
            }
            (id, What::Activate) => {
                if let Some(page) = Page::ALL.into_iter().find(|page| page.id() == id) {
                    self.switch(page, cx);
                }
            }
            _ => {}
        }
    }
}

impl App for Monitor {
    type Msg = Message;
    fn windows(&self) -> Vec<WindowSpec> {
        let size = &Look::built_in().size.builds;
        let mut windows = Vec::new();
        let mut parent = "";
        if self.main {
            let [w, h] = size.window;
            windows.push(
                WindowSpec::new(MAIN, APP.name, w, h)
                    .min_size(size.least[0], size.least[1])
                    .icon(APP.id),
            );
            parent = MAIN;
        }
        if self.settings {
            let [w, h] = size.server;
            let mut spec = WindowSpec::dialog(SETTINGS, "Build server", parent, w).icon(APP.id);
            spec.size = Extent::Fixed(w, h);
            windows.push(spec);
            parent = SETTINGS;
        }
        if self.options.tools.picking() {
            windows.push(
                WindowSpec::dialog(
                    "tools.picker",
                    "Add dependency override",
                    parent,
                    size.connect,
                )
                .icon(APP.id),
            );
            parent = "tools.picker";
        }
        if self.options.wizard.is_some() {
            let [w, h] = Look::built_in().size.open.add_printer;
            let mut spec =
                WindowSpec::dialog(WIZARD, "Set Up Build Server", parent, w).icon(APP.id);
            spec.size = Extent::Fixed(w, h);
            windows.push(spec);
            parent = WIZARD;
        }
        if self.options.asks_off {
            windows.push(WindowSpec::alert(TURN_OFF, "Build server", parent));
            parent = TURN_OFF;
        }
        if self.error.is_some() {
            windows.push(WindowSpec::alert(PROBLEM, APP.name, parent));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            SETTINGS => settings::server(self, cx),
            "tools.picker" => self.options.picker(cx).disabled(self.busy.is_some()),
            WIZARD => settings::wizard_view(self, cx),
            TURN_OFF => settings::turn_off_view(),
            PROBLEM => alert(
                "builds.error",
                "error",
                "The operation could not be completed.",
                self.error.as_deref().unwrap_or_default(),
                [button("builds.ok", "OK").on_escape().on_return()],
            ),
            _ => view::main(self, cx),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Message>) {
        match event.window.as_str() {
            SETTINGS => self.settings_event(event, cx),
            "tools.picker" => self.tools_event(&event.id, event.what, cx),
            WIZARD => self.wizard_event(event, cx),
            TURN_OFF => match (event.id.as_str(), &event.what) {
                ("builds.turn-off.yes", What::Activate) => self.turn_off(cx),
                (_, What::Activate | What::Close | What::Cancel) => self.options.asks_off = false,
                _ => {}
            },
            PROBLEM => {
                if matches!(event.what, What::Close | What::Cancel | What::Activate) {
                    self.error = None;
                }
            }
            _ => self.monitor_event(event, cx),
        }
    }

    fn message(&mut self, msg: Message, cx: &mut Cx<Message>) {
        match msg.0 {
            News::Layout(target, settings) => self.restore_layout(target, *settings, cx),
            News::ProfileUnavailable(message) => {
                self.warning = Some(format!("Unable to follow the profile. {message}"));
            }
            News::SaveLayout => self.flush_layout(cx),
            News::LayoutSaved(target, result) => self.layout_saved(target, result, cx),
            News::Changed => self.read(cx),
            News::Part(updates) => self.apply(*updates, cx),
            News::Read(watch, read) => {
                if let Some(reader) = self.reader.as_mut() {
                    self.ready = !self.main || !reader.unread;
                    reader.reading = false;
                    match watch {
                        Some(Ok(w)) => {
                            reader.watching = Some(w);
                            self.warning = None;
                        }
                        Some(Err(e)) => self.warning = Some(format!("Refresh to see changes. {e}")),
                        None => {}
                    }
                }
                if let Err(e) = read {
                    self.error = Some(e);
                }
                self.read(cx);
            }
            News::Action(target, done) if target == self.preferences.target => self.done(done, cx),
            News::Action(_, _) => self.busy = None,
            News::Stopped(result) => {
                self.options.stopping = false;
                match result {
                    Ok((runs, wait)) => self.follows(runs, wait),
                    Err(error) => self.error = Some(error),
                }
            }
            News::Opened(result) => {
                if let Err(message) = result {
                    self.error = Some(message);
                }
            }
            News::Expire(version) if version == self.options.version => {
                self.options.invitation = None
            }
            News::Expire(_) => {}
            News::ReadingExpired(deadline) if self.expiry == Some(deadline) => {
                self.expiry = None;
                self.readings(cx);
            }
            News::ReadingExpired(_) => {}
        }
    }

    fn called(&mut self, args: Vec<String>, cx: &mut Cx<Message>) {
        if settings_requested(&args) {
            self.show_settings(cx);
        } else {
            self.show_monitor(cx);
            let options = &self.options;
            if options.wizard.is_none() && !options.asks_off && !options.tools.picking() {
                self.shows_settings(false);
            }
        }
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        if window == MAIN
            && self
                .current
                .as_deref()
                .is_some_and(|selected| id.strip_prefix("builds.job.") == Some(selected))
        {
            view::actions(self)
        } else {
            Vec::new()
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        self.jobs(list)
            .iter()
            .position(|r| r.project == name || r.id == name)
    }
}
