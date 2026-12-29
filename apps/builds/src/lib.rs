//! Build Monitor. The list follows one directory and reads one changed record at
//! a time. `outside` is the only part that talks to the computer. `view` and
//! `settings` make windows, `report` and `table` interpret measured work.

mod layout;
mod outside;
mod report;
mod resources;
mod settings;
mod table;
mod tools;
mod view;

use doma_build_server::{BuildMode, Record, Server, Settings as Host, State, ToolProject};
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
const SETTINGS: &str = "builds.settings";
const ADD: &str = "builds.add";
const PROBLEM: &str = "builds.problem";

pub struct Message(News);

enum News {
    Changed,
    Read(
        Option<Result<RecommendedWatcher, String>>,
        Box<Result<Updates, String>>,
    ),
    Action(Result<Done, String>),
    Expire(u64),
    Opened(Result<(), String>),
    Layout(doma_profile::BuildMonitorSettings),
    ProfileUnavailable(String),
    SaveLayout,
    LayoutSaved(Result<(), String>),
}

#[derive(Default)]
struct Settings {
    host: Host,
    page: usize,
    projects: Vec<ToolProject>,
    resources: resources::Resources,
    tools: tools::Tools,
    remote: Option<Server>,
    preferred_remote: Option<std::net::SocketAddr>,
    connect: bool,
    address: String,
    code: String,
    invitation: Option<String>,
    version: u64,
    warning: Option<String>,
}

pub struct Monitor {
    preferences: layout::Preferences,
    reader: Option<Reader>,
    set_settings: fn(&State, &Host) -> anyhow::Result<()>,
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
    split: f32,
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
        let mut app = Self::with(start, cx, State::discover(), State::set_settings);
        app.follow_profile(cx);
        app
    }

    /// Supply independent state and an isolated service manager in a harness.
    pub fn with(
        start: Start,
        cx: &mut Cx<Message>,
        state: anyhow::Result<State>,
        set_settings: fn(&State, &Host) -> anyhow::Result<()>,
    ) -> Self {
        let settings = settings_requested(&start.args);
        let saved = start.saved.unwrap_or_default();
        let sizes = &Look::built_in().size.builds;
        let split = saved["split"]
            .as_f64()
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && *v >= sizes.history[1])
            .unwrap_or(sizes.history[0]);
        let mut app = Self {
            preferences: layout::Preferences::default(),
            ready: false,
            main: !settings,
            settings,
            warning: None,
            reader: None,
            set_settings,
            options: Settings::default(),
            busy: None,
            error: None,
            records: vec![],
            current: None,
            previous: None,
            columns: view::columns().restored(&saved["columns"]),
            split,
            page: Page::Overview,
            grid: Grid::default(),
            suites: false,
            log: None,
            wrap: saved["wrap"].as_bool().unwrap_or(false),
        };
        match state {
            Ok(state) => app.reader = Some(Reader::new(state)),
            Err(e) => {
                app.ready = true;
                app.error = Some(e.to_string());
            }
        }
        app.read(cx);
        app
    }

    fn read(&mut self, cx: &mut Cx<Message>) {
        if let Some(reader) = &mut self.reader {
            let output = if self.page == Page::Output {
                self.current.as_deref()
            } else {
                None
            };
            reader.read(output, self.settings, cx);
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

    fn sort(&mut self) {
        let (by, reverse) = self.columns.sort().unwrap_or(("started", true));
        self.records.sort_by(|a, b| {
            let order = match by {
                "project" => a.project.cmp(&b.project),
                "args" => a.args.cmp(&b.args),
                "branch" => a.branch.cmp(&b.branch),
                "server" => a.server.cmp(&b.server),
                "client" => a.client.cmp(&b.client),
                "status" => report::status(a).cmp(report::status(b)),
                "time" => a.elapsed_ms.cmp(&b.elapsed_ms),
                _ => a.started_ms.cmp(&b.started_ms),
            };
            if reverse { order.reverse() } else { order }
        });
    }

    fn apply(&mut self, updates: Updates, cx: &mut Cx<Message>) {
        if let Some((projects, saved)) = updates.catalog {
            self.options.update_catalog(projects, saved);
        }
        if let Some((host, remote)) = updates.settings {
            self.options.preferred_remote = updates.preferred_remote;
            self.options.host = host;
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
        let mut changed = updates.all;
        let mut refresh = updates.all;
        if updates.all {
            self.records.clear();
        }
        for (id, item) in updates.jobs {
            if self.current.as_ref() == Some(&id)
                || self.page == Page::Compare && self.previous.as_ref() == Some(&id)
            {
                refresh = true;
            }
            if !updates.all {
                self.records.retain(|old| old.id != id);
            }
            if let Some(item) = item {
                self.records.push(item);
            }
            changed = true;
        }
        if changed {
            self.sort();
            if self.selected().is_none() {
                self.current = self.records.first().map(|r| r.id.clone());
                self.log = None;
                self.previous = None;
                self.suites = false;
                self.read_details(false, cx);
            } else if refresh || self.page == Page::Compare && self.previous.is_none() {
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

    fn select(&mut self, index: usize, cx: &mut Cx<Message>) {
        let Some(item) = self.records.get(index) else {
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
            Action::Disconnect => "Removing the remote build server…",
            Action::Code => "Creating a code…",
            Action::Cancel(_) => "Cancelling the build…",
        });
        let state = reader.state.clone();
        let set = self.set_settings;
        cx.work(move || {
            Message(News::Action(
                action.execute(&state, set).map_err(|e| format!("{e:#}")),
            ))
        });
    }

    fn done(&mut self, done: Result<Done, String>, cx: &mut Cx<Message>) {
        self.busy = None;
        match done {
            Ok(Done::Tools(saved)) => self.options.tools_saved(saved, cx),
            Ok(Done::Applied(host)) => {
                self.options.resources.saved(host.limits);
                if !host.enabled || !host.incoming {
                    self.options.invitation = None;
                }
                self.options.host = host;
            }
            Ok(Done::Connected(server)) => {
                self.options.preferred_remote = Some(server.address);
                self.options.remote = Some(server);
                self.options.host.mode = BuildMode::Remote;
                self.options.host.enabled = true;
                self.options.warning = None;
                self.close_add();
            }
            Ok(Done::Disconnected) => {
                self.options.preferred_remote = None;
                self.options.remote = None;
                if self.options.host.mode == BuildMode::Remote {
                    self.options.host.mode = BuildMode::Normal;
                }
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

    fn close_add(&mut self) {
        self.options.connect = false;
        self.options.address.clear();
        self.options.code.clear();
    }

    fn show_settings(&mut self, cx: &mut Cx<Message>) {
        if self.settings {
            cx.raise(SETTINGS);
        } else {
            self.settings = true;
            if let Some(reader) = &self.reader {
                reader.pending.catalog();
                self.read(cx);
            }
        }
    }

    fn address_event(&mut self, event: Event, cx: &mut Cx<Message>) {
        if self.busy.is_some() {
            return;
        }
        match (event.id.as_str(), event.what) {
            ("builds.ip", What::Change(Value::Text(text))) => self.options.address = text,
            ("builds.code", What::Change(Value::Text(text))) => self.options.code = text,
            ("builds.connect", What::Activate) | ("builds.ip" | "builds.code", What::Submit) => {
                if self.options.can_connect() {
                    self.act(
                        Action::Connect(self.options.address.clone(), self.options.code.clone()),
                        cx,
                    );
                }
            }
            ("builds.back", What::Activate) | ("", What::Close | What::Cancel) => self.close_add(),
            _ => {}
        }
    }

    fn settings_event(&mut self, event: Event, cx: &mut Cx<Message>) {
        let options = &mut self.options;
        match (event.id.as_str(), event.what) {
            ("builds.properties", What::Change(Value::Choice(page))) => options.page = page,
            (id, what) if id.starts_with("limits.") => self.resource_event(id, what, cx),
            (id, what) if id.starts_with("tools.") => self.tools_event(id, what, cx),
            ("builds.master", What::Change(Value::Bool(on))) => {
                let mut host = options.host.clone();
                host.enabled = on;
                self.act(Action::Apply(host), cx);
            }
            ("builds.enable", What::Change(Value::Bool(on))) => {
                let mut host = options.host.clone();
                host.incoming = on;
                self.act(Action::Apply(host), cx);
            }
            (
                id @ ("builds.direct" | "builds.local" | "builds.remote"),
                What::Change(Value::Bool(true)),
            ) => {
                let mut host = options.host.clone();
                host.mode = match id {
                    "builds.local" => BuildMode::Local,
                    "builds.remote" => BuildMode::Remote,
                    _ => BuildMode::Normal,
                };
                self.act(Action::Apply(host), cx);
            }
            ("builds.invite", What::Activate) => self.act(Action::Code, cx),
            ("builds.remove", What::Activate) => self.act(Action::Disconnect, cx),
            ("builds.add-server", What::Activate) => {
                if options.remote.is_none()
                    && let Some(address) = options.preferred_remote
                {
                    options.address = settings::address_text(address);
                }
                options.connect = true;
            }
            ("builds.monitor", What::Activate) => {
                self.main = true;
                self.settings = false;
                options.invitation = None;
                cx.raise(MAIN);
            }
            ("builds.done", What::Activate) | ("", What::Close | What::Cancel)
                if self.busy.is_none() =>
            {
                self.settings = false;
                options.invitation = None;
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
                self.split = size as f32;
                self.layout_changed(cx);
            }
            (LIST, What::Select(selection)) => {
                if let Some(n) = selection.lead {
                    self.select(n, cx);
                }
            }
            (LIST, What::Open(index)) => {
                self.select(index, cx);
                self.switch(Page::Output, cx);
            }
            (LIST, What::Columns(columns)) => {
                // Sorting returns the widths fitted to the current window.
                // Keep the owner's chosen widths when only the order changes.
                if self.columns.sort() != columns.sort() {
                    let mut choices = columns.saved();
                    choices["widths"] = self.columns.saved()["widths"].take();
                    self.columns = view::columns().restored(&choices);
                } else {
                    self.columns = columns;
                }
                self.sort();
                self.layout_changed(cx);
                if let Some(n) = self
                    .records
                    .iter()
                    .position(|r| Some(&r.id) == self.current.as_ref())
                {
                    cx.reveal(MAIN, LIST, n);
                }
            }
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
        if self.options.connect {
            windows.push(
                WindowSpec::dialog(ADD, "Add remote build server", parent, size.connect)
                    .icon(APP.id),
            );
            parent = ADD;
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
            ADD => settings::add(self),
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
            ADD => self.address_event(event, cx),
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
            News::Layout(layout) => self.restore_layout(layout, cx),
            News::ProfileUnavailable(message) => {
                self.warning = Some(format!("Unable to follow the profile. {message}"));
            }
            News::SaveLayout => self.flush_layout(cx),
            News::LayoutSaved(result) => self.layout_saved(result, cx),
            News::Changed => self.read(cx),
            News::Read(watch, update) => {
                self.ready = true;
                if let Some(reader) = self.reader.as_mut() {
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
                match *update {
                    Ok(updates) => self.apply(updates, cx),
                    Err(e) => self.error = Some(e),
                }
                self.read(cx);
            }
            News::Action(done) => self.done(done, cx),
            News::Opened(result) => {
                if let Err(message) = result {
                    self.error = Some(message);
                }
            }
            News::Expire(version) if version == self.options.version => {
                self.options.invitation = None
            }
            News::Expire(_) => {}
        }
    }

    fn called(&mut self, args: Vec<String>, cx: &mut Cx<Message>) {
        if settings_requested(&args) {
            self.show_settings(cx);
        } else {
            self.main = true;
            if !self.options.connect && !self.options.tools.picking() {
                self.settings = false;
            }
            cx.raise(MAIN);
        }
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        if window == MAIN && id.starts_with("builds.job.") {
            view::actions(self)
        } else {
            Vec::new()
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        (list == LIST)
            .then(|| {
                self.records
                    .iter()
                    .position(|r| r.project == name || r.id == name)
            })
            .flatten()
    }

    fn save(&self) -> serde_json::Value {
        if self.uses_profile() {
            return serde_json::Value::Null;
        }
        serde_json::json!({"columns":self.columns.saved(),"split":self.split,"wrap":self.wrap})
    }
}
