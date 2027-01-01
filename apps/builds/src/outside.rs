//! The monitor reads only local reports. Listening on the history directory
//! catches the atomic replacement of a report, including the last one on exit.
//! File notifications are coalesced while the worker is busy. There is no clock
//! running in the background, even with the Output page open.

use crate::{Hands, Message, News};
use anyhow::{Context, Result};
use doma_build_server::{
    Projects, Record, Server, Settings, StartCancelled, State, ToolSettings, Wait,
};
use doma_toolkit::{Cx, Sender, Words};
use notify::event::{AccessKind, AccessMode, EventKind};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeSet;
use std::os::unix::fs::DirBuilderExt;
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
pub(crate) struct Changes {
    pub all: bool,
    pub history: bool,
    pub settings: bool,
    pub wait: bool,
    pub catalog: bool,
    pub jobs: BTreeSet<String>,
    pub logs: BTreeSet<String>,
}

impl Changes {
    pub fn empty(&self) -> bool {
        !(self.all || self.history || self.settings || self.wait || self.catalog)
            && self.jobs.is_empty()
            && self.logs.is_empty()
    }
}

#[derive(Clone, Default)]
pub(crate) struct Pending(Arc<Mutex<Changes>>);

impl Pending {
    pub fn take(&self) -> Changes {
        std::mem::take(&mut *self.0.lock().unwrap())
    }

    pub fn refresh(&self) {
        self.0.lock().unwrap().all = true;
    }

    pub fn catalog(&self) {
        self.0.lock().unwrap().catalog = true;
    }

    pub fn log(&self, id: &str) {
        self.0.lock().unwrap().logs.insert(id.to_string());
    }

    fn watch(&self, state: &State, sender: Sender<Message>) -> Result<RecommendedWatcher> {
        let history = state.history_dir();
        let running = history.join("running");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&running)?;
        let directory = history.parent().context("No settings folder")?;
        let catalog = directory.join("tool-projects");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&catalog)?;
        let pending = self.clone();
        let projects = catalog.clone();
        let markers = running.clone();
        let handler = move |event: notify::Result<notify::Event>| {
            let mut changes = pending.0.lock().unwrap();
            let send = changes.empty();
            match event {
                Ok(event) if !event.need_rescan() => {
                    let closed = matches!(
                        event.kind,
                        EventKind::Access(AccessKind::Close(AccessMode::Write))
                    );
                    for file in event.paths {
                        // As long as somebody waits, the profile service holds this one. The kernel closes it even after a crash.
                        let held = file.file_name().is_some_and(|name| name == "wait.lock");
                        if event.kind.is_access()
                            && !(closed && (held || file.parent() == Some(&markers)))
                        {
                            continue;
                        }
                        if held || file.file_name().is_some_and(|name| name == "wait.json") {
                            changes.wait = true;
                            continue;
                        }
                        if file.parent() == Some(&projects)
                            || file.file_name().is_some_and(|name| name == "tools.json")
                        {
                            if file.extension().is_some_and(|ext| ext == "json") {
                                changes.catalog = true;
                            }
                            continue;
                        }
                        if matches!(
                            file.file_name().and_then(|n| n.to_str()),
                            Some("settings.json" | "remote.json" | "profile-address.json")
                        ) {
                            changes.settings = true;
                            continue;
                        }
                        let Some(name) = file.file_stem().and_then(|s| s.to_str()) else {
                            continue;
                        };
                        if name.len() != 32 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
                            continue;
                        }
                        match file.extension().and_then(|n| n.to_str()) {
                            // The marker closes even if the launcher was
                            // killed before writing a final report.
                            None if closed && file.parent() == Some(&markers) => {
                                changes.jobs.insert(name.to_owned());
                            }
                            Some("json") => {
                                changes.jobs.insert(name.to_string());
                            }
                            Some("log") => {
                                changes.logs.insert(name.to_string());
                            }
                            _ => {}
                        }
                    }
                }
                _ => changes.all = true,
            }
            if send && !changes.empty() {
                sender.send(Message(News::Changed));
            }
        };
        let config = notify::Config::default().with_follow_symlinks(false);
        let mut watcher = RecommendedWatcher::new(handler, config)?;
        watcher.watch(directory, RecursiveMode::NonRecursive)?;
        watcher.watch(&history, RecursiveMode::NonRecursive)?;
        watcher.watch(&running, RecursiveMode::NonRecursive)?;
        watcher.watch(&catalog, RecursiveMode::NonRecursive)?;
        Ok(watcher)
    }
}

#[derive(Default)]
pub(crate) struct Updates {
    /// `jobs` are all that there are.
    pub history: bool,
    pub settings: Option<(Settings, Result<Option<Server>, String>)>,
    pub preferred_remote: Option<std::net::SocketAddr>,
    pub wait: Option<Option<Wait>>,
    pub tools: Option<ToolSettings>,
    pub catalog: Option<Projects>,
    pub jobs: Vec<(String, Option<Record>)>,
    pub log: Option<(String, Words)>,
}

impl Updates {
    /// Tells each thing as soon as it is known, and first what the window can't do without.
    fn read(
        state: &State,
        changes: Changes,
        output: Option<&str>,
        mut tell: impl FnMut(Self),
    ) -> Result<()> {
        if changes.wait || changes.settings {
            let mut first = Self {
                wait: Some(state.wait()),
                ..Self::default()
            };
            if changes.settings {
                let remote = state.remote().map_err(|e| e.to_string());
                first.settings = Some((state.settings()?, remote));
                first.preferred_remote = state.preferred_remote().ok().flatten();
            }
            tell(first);
        }
        if changes.catalog {
            tell(Self {
                tools: Some(state.tool_settings()?),
                ..Self::default()
            });
            tell(Self {
                catalog: Some(state.projects()?),
                ..Self::default()
            });
        }
        let mut last = Self {
            history: changes.history,
            ..Self::default()
        };
        if changes.history {
            let all = state.history()?.into_iter();
            last.jobs = all.map(|r| (r.id.clone(), Some(r))).collect();
        } else {
            for id in changes.jobs {
                last.jobs.push((id.clone(), state.record(&id)?));
            }
        }
        if let Some(id) = output.filter(|id| changes.history || changes.logs.contains(*id)) {
            let text = state
                .log(id)
                .map(|words| plain_output(&words))
                .unwrap_or_else(|_| "The output file is no longer available.".to_string());
            last.log = Some((id.to_string(), text.into()));
        }
        tell(last);
        Ok(())
    }
}

/// A terminal can change colors, the document in Build Monitor cannot. Keep the
/// words while ignoring escape sequences and terminal-only control characters.
fn plain_output(text: &str) -> String {
    let mut input = text.chars().peekable();
    let mut out = String::with_capacity(text.len());
    while let Some(ch) = input.next() {
        match ch {
            '\u{1b}' if input.peek() == Some(&'[') => {
                input.next();
                for c in input.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            '\r' if input.peek() != Some(&'\n') => out.push('\n'),
            '\n' | '\t' => out.push(ch),
            ch if !ch.is_control() => out.push(ch),
            _ => {}
        }
    }
    out
}

pub(crate) struct Reader {
    pub state: State,
    pub pending: Pending,
    pub watching: Option<RecommendedWatcher>,
    pub reading: bool,
    /// Build Monitor hasn’t needed the reports yet, or wants all of them again.
    pub unread: bool,
}

impl Reader {
    pub fn new(state: State) -> Self {
        let pending = Pending::default();
        pending.refresh();
        Self {
            state,
            pending,
            watching: None,
            reading: false,
            unread: false,
        }
    }

    /// `settings` and `monitor` say which of the two windows is open. Nothing is read for the other one.
    pub fn read(
        &mut self,
        output: Option<&str>,
        settings: bool,
        monitor: bool,
        cx: &mut Cx<Message>,
    ) {
        if self.reading {
            return;
        }
        let mut changes = self.pending.take();
        self.unread |= changes.all;
        changes.settings |= changes.all;
        changes.catalog = settings && (changes.catalog || changes.all);
        changes.history = monitor && std::mem::take(&mut self.unread);
        if !monitor {
            self.unread = true;
            changes.jobs.clear();
        }
        changes.all = false;
        changes.logs.retain(|id| output == Some(id.as_str()));
        if changes.empty() {
            return;
        }
        let state = self.state.clone();
        let start = self.watching.is_none().then(|| self.pending.clone());
        self.reading = true;
        let output = output.map(str::to_owned);
        cx.work_with(move |sender| {
            let watch = start.map(|p| p.watch(&state, sender.clone()).map_err(|e| e.to_string()));
            let tell = |update| sender.send(Message(News::Part(Box::new(update))));
            let read = Updates::read(&state, changes, output.as_deref(), tell);
            sender.send(Message(News::Read(watch, read.map_err(|e| e.to_string()))));
        });
    }
}

pub(crate) enum Action {
    Apply(Settings),
    Tools(ToolSettings),
    Connect(String, String),
    Code,
    Cancel(String),
}

pub(crate) enum Done {
    /// What Cargo goes by now, and what is still on its way.
    Applied(Settings, Option<Wait>),
    Tools(ToolSettings),
    Connected(Server),
    Code(String),
    Cancelled,
}

impl Action {
    pub fn execute(self, state: &State, hands: Hands) -> Result<Done> {
        match self {
            Self::Tools(tools) => {
                state.save_tool_settings(&tools)?;
                Ok(Done::Tools(tools))
            }
            Self::Apply(settings) => {
                let result = (hands.set)(state, &settings);
                let wait = state.wait();
                match result {
                    // General says why the server didn't start, and somebody who stopped it knows that.
                    Err(_) if settings.serving() && matches!(wait, Some(Wait::Failed(_))) => {}
                    Err(error) if error.is::<StartCancelled>() => {}
                    result => result?,
                }
                Ok(Done::Applied(state.settings_in_use()?, wait))
            }
            Self::Connect(ip, code) => state.connect_alone(&ip, Some(&code)).map(Done::Connected),
            Self::Code => state.pairing_code().map(Done::Code),
            Self::Cancel(id) => {
                state.cancel(&id)?;
                Ok(Done::Cancelled)
            }
        }
    }
}

pub(super) async fn open_document(path: std::path::PathBuf) -> Result<()> {
    let file = path
        .to_str()
        .context("The file name cannot be opened in Notepad.")?;
    let bus = zbus::Connection::session().await?;
    doma_bus::SessionProxy::new(&bus)
        .await?
        .open("notepad", &[file], "")
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_first_and_reports_only_for_build_monitor() {
        let dir = tempfile::tempdir().unwrap();
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        state.history().unwrap();
        let id = "a".repeat(32);
        let report = state.history_dir().join(format!("{id}.json"));
        std::fs::write(report, format!(r#"{{"id":"{id}","status":0}}"#)).unwrap();
        let told = |history| {
            let changes = Changes {
                settings: true,
                catalog: true,
                history,
                ..Changes::default()
            };
            let mut told = vec![];
            Updates::read(&state, changes, None, |part| told.push(part)).unwrap();
            told
        };
        let parts = told(false);
        assert!(parts[0].settings.is_some() && parts[0].catalog.is_none());
        assert!(parts[1].tools.is_some() && parts[2].catalog.is_some());
        assert!(
            parts
                .iter()
                .all(|part| !part.history && part.jobs.is_empty())
        );
        assert_eq!(told(true).last().unwrap().jobs.len(), 1);
    }

    #[test]
    fn output_has_text_in_place_of_terminal_commands() {
        assert_eq!(
            plain_output("\u{1b}[31merror\u{1b}[0m\r\n  here\rnew"),
            "error\n  here\nnew"
        );
    }
}
