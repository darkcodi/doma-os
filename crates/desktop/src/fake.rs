//! Stands in for the compositor's end of `desktop.sock`, for tests of programs that use [`Client`](crate::Client).
//!
//! It draws nothing. It has three windows of its own and four workspaces, does what it is told, answers those who watch, and
//! asks every program for its trees. A test sees what a program sent and asks it questions:
//!
//! ```no_run
//! use doma_desktop::{ToProgram, fake::Fake};
//!
//! # fn main() -> std::io::Result<()> {
//! let desktop = Fake::start(std::path::Path::new("/tmp/test-runtime-folder"))?;
//! // … start Explorer with this folder as XDG_RUNTIME_DIR, then:
//! let tree = desktop.wait_for("explorer", "the tree of Home", |files| files.trees.get("~").cloned());
//! let answer = desktop.ask("explorer", |request| ToProgram::Invoke {
//!     request,
//!     window: "~".into(),
//!     id: "explorer.back".into(),
//!     action: "click".into(),
//!     value: None,
//! });
//! assert_eq!(answer.unwrap_err().code, "disabled");
//! # Ok(())
//! # }
//! ```

use crate::{
    Command, Commands, LockState, Refusal, Screen, Server, ServerEvent, ToCompositor, ToProgram,
    Token, Topic, VERSION, WindowAction, code,
};
use crate::{Mode, ProgramId};
use doma_profile::Display;
use doma_screens::protocol::{Node, Rect, Window};
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a test waits for a program before it fails.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// What a program has said so far.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub app: String,
    pub build: String,
    pub pid: u32,
    /// It has disconnected.
    pub gone: bool,
    /// The newest tree of each window.
    pub trees: BTreeMap<String, Node>,
    /// Everything it sent, in order.
    pub lines: Vec<ToCompositor>,
}

/// A compositor for tests. It answers from a thread of its own until it is dropped.
pub struct Fake {
    path: PathBuf,
    inner: Arc<Inner>,
    stop: OwnedFd,
    thread: Option<JoinHandle<()>>,
}

struct Inner {
    state: Mutex<State>,
    changed: Condvar,
}

impl Inner {
    /// A test that failed while it held the lock must not hide its own message behind another one.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Fake {
    /// Listens on `doma/desktop.sock` in this folder, which stands for `XDG_RUNTIME_DIR`.
    pub fn start(runtime_folder: &Path) -> io::Result<Fake> {
        let folder = runtime_folder.join("doma");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)?;
        let path = folder.join("desktop.sock");
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;

        let state = State::new(Server::new()?);
        let readable = state.server.as_fd().try_clone_to_owned()?;
        let inner = Arc::new(Inner {
            state: Mutex::new(state),
            changed: Condvar::new(),
        });
        let stop = eventfd(0, EventfdFlags::CLOEXEC)?;
        let stopped = stop.try_clone()?;
        let thread = std::thread::Builder::new()
            .name("fake desktop".into())
            .spawn({
                let inner = inner.clone();
                move || serve(&inner, &listener, &readable, &stopped)
            })?;
        Ok(Fake {
            path,
            inner,
            stop,
            thread: Some(thread),
        })
    }

    /// The socket, for [`Client::connect_to`](crate::Client::connect_to).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Waits until a program is there and `look` finds something about it. If a program came back, the newest one counts.
    ///
    /// # Panics
    ///
    /// After [`PATIENCE`], with everything the program sent. `what` says what was expected.
    #[track_caller]
    pub fn wait_for<T>(
        &self,
        app: &str,
        what: &str,
        mut look: impl FnMut(&Program) -> Option<T>,
    ) -> T {
        let found = self.wait(|state| state.program(app).and_then(|(_, program)| look(program)));
        match found {
            Some(found) => found,
            None => {
                let state = self.inner.lock();
                let sent = match state.program(app) {
                    Some((_, program)) => format!("It sent: {:#?}", program.lines),
                    None => "It never connected.".into(),
                };
                drop(state);
                panic!("{app} didn't get to \"{what}\" within {PATIENCE:?}. {sent}");
            }
        }
    }

    /// Asks a program and waits for its answer. `timeout` and `unavailable` mean that none came.
    ///
    /// # Panics
    ///
    /// If the program doesn't connect within [`PATIENCE`].
    #[track_caller]
    pub fn ask(
        &self,
        app: &str,
        question: impl FnOnce(u64) -> ToProgram,
    ) -> Result<Value, Refusal> {
        self.wait_for(app, "hello", |_| Some(()));
        let (id, request) = {
            let mut state = self.inner.lock();
            let Some((id, _)) = state.program(app) else {
                return Err(gone(app));
            };
            (id, state.server.ask(id, question))
        };
        let answer = self.wait(|state| {
            let program = state.programs.get(&id)?;
            let done = program.lines.iter().find_map(|line| match line {
                ToCompositor::Done(done) if done.request == request => Some(done.clone()),
                _ => None,
            });
            match done {
                Some(done) => Some(done.into_result()),
                None => program.gone.then(|| Err(gone(app))),
            }
        });
        answer.unwrap_or_else(|| {
            let message = format!("{app} didn't answer within {PATIENCE:?}.");
            Err(Refusal::new(code::TIMEOUT, message))
        })
    }

    /// Sends a line to a program. Does nothing if it isn't there.
    pub fn send(&self, app: &str, line: &ToProgram) {
        let mut state = self.inner.lock();
        if let Some((id, _)) = state.program(app) {
            state.server.send(id, line);
        }
    }

    /// Taps `Super`.
    pub fn tap_super(&self) {
        self.inner.lock().tell(Topic::Super, &ToProgram::Super);
    }

    /// Presses a shortcut from the list that the session manager sent.
    pub fn press(&self, id: &str) {
        self.inner
            .lock()
            .tell(Topic::Shortcuts, &ToProgram::Shortcut { id: id.into() });
    }

    /// Shows something else, as if the lock screen had come, gone or crashed.
    pub fn set_lock(&self, state: LockState) {
        self.inner.lock().set_lock(state);
    }

    pub fn windows(&self) -> Vec<Window> {
        self.inner.lock().windows.clone()
    }

    /// Opens a window, or changes the one with the same `id`.
    pub fn set_window(&self, window: Window) {
        self.inner.lock().set_window(window);
    }

    pub fn close_window(&self, id: u64) {
        self.inner.lock().close_window(id);
    }

    /// The layout that shows, and the seconds if it is on trial.
    pub fn displays(&self) -> (Vec<Display>, Option<u32>) {
        let state = self.inner.lock();
        let seconds = state.trial.as_ref().map(|trial| trial.seconds);
        (state.displays.clone(), seconds)
    }

    /// The time of a trial is over, which never happens by itself here. Without a trial, nothing changes.
    pub fn end_trial(&self) {
        let _ = self.inner.lock().end_trial(false);
    }

    /// Ends the connection to a program, as if the compositor had died.
    pub fn hang_up(&self, app: &str) {
        let mut state = self.inner.lock();
        if let Some((id, _)) = state.program(app) {
            state.server.hang_up(id);
        }
    }

    fn wait<T>(&self, mut look: impl FnMut(&State) -> Option<T>) -> Option<T> {
        let end = Instant::now() + PATIENCE;
        let mut state = self.inner.lock();
        loop {
            if let Some(found) = look(&state) {
                return Some(found);
            }
            let left = end.checked_duration_since(Instant::now())?;
            (state, _) = self
                .inner
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn gone(app: &str) -> Refusal {
    Refusal::new(code::UNAVAILABLE, format!("{app} ended without an answer."))
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = rustix::io::write(&self.stop, &1u64.to_ne_bytes());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}

fn serve(inner: &Inner, listener: &UnixListener, readable: &OwnedFd, stop: &OwnedFd) {
    loop {
        let mut watched = [
            PollFd::new(stop, PollFlags::IN),
            PollFd::new(listener, PollFlags::IN),
            PollFd::new(readable, PollFlags::IN),
        ];
        match poll(&mut watched, None) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => panic!("The fake desktop can't watch its sockets: {error}"),
        }
        if !watched[0].revents().is_empty() {
            return;
        }
        let mut state = inner.lock();
        while let Ok((stream, _)) = listener.accept() {
            state
                .server
                .add(stream)
                .expect("the fake desktop can't take a connection");
        }
        for event in state.server.dispatch() {
            match event {
                ServerEvent::Line(id, line) => state.hear(id, line),
                ServerEvent::Gone(id) => {
                    if let Some(program) = state.programs.get_mut(&id) {
                        program.gone = true;
                    }
                    state.watchers.remove(&id);
                }
            }
        }
        drop(state);
        inner.changed.notify_all();
    }
}

/// A layout on trial.
struct Trial {
    before: Vec<Display>,
    seconds: u32,
}

struct State {
    server: Server,
    programs: BTreeMap<ProgramId, Program>,
    watchers: BTreeMap<ProgramId, BTreeSet<Topic>>,
    windows: Vec<Window>,
    workspace: u32,
    lock: LockState,
    displays: Vec<Display>,
    trial: Option<Trial>,
    tokens: u32,
}

const WORKSPACES: u32 = 4;

impl State {
    fn new(server: Server) -> State {
        let window = |id: u64, app: &str, title: &str, workspace: u32| -> Window {
            let (x, y) = (40.0 * id as f64, 60.0 * id as f64);
            // Read like a line from a compositor that knows no more than this, so that new fields don't matter here.
            let window = json!({
                "id": id, "app": app, "title": title, "workspace": workspace,
                "bounds": {"x": x, "y": y, "width": 640.0, "height": 420.0},
                "tab": {"x": x, "y": y - 24.0, "width": 120.0, "height": 24.0},
                "active": id == 1, "visible": workspace == 1, "has-tree": app == "explorer",
            });
            serde_json::from_value(window).expect("a window needs more than the fake knows")
        };
        State {
            server,
            programs: BTreeMap::new(),
            watchers: BTreeMap::new(),
            windows: vec![
                window(1, "explorer", "Home", 1),
                window(2, "org.mozilla.firefox", "Doma", 1),
                window(3, "org.blender.Blender", "Untitled", 2),
            ],
            workspace: 1,
            lock: LockState::Open,
            displays: vec![Display {
                name: "FAKE-1".into(),
                on: true,
                x: 0,
                y: 0,
                width: 1440,
                height: 900,
                refresh: 60_000,
                scale: 1.0,
                rotation: 0,
            }],
            trial: None,
            tokens: 0,
        }
    }

    /// The newest program with this name.
    fn program(&self, app: &str) -> Option<(ProgramId, &Program)> {
        self.programs
            .iter()
            .rev()
            .find(|(_, program)| program.app == app)
            .map(|(id, program)| (*id, program))
    }

    fn hear(&mut self, id: ProgramId, line: ToCompositor) {
        if let ToCompositor::Hello { app, build, .. } = &line {
            let program = Program {
                app: app.clone(),
                build: build.clone(),
                pid: self.server.pid(id).unwrap_or_default(),
                ..Program::default()
            };
            self.programs.insert(id, program);
            let welcome = ToProgram::Welcome {
                version: VERSION,
                build: "fake".into(),
                screen: Some("fake".into()),
            };
            self.server.send(id, &welcome);
            self.server.send(id, &ToProgram::Describe { on: true });
        }
        let Some(program) = self.programs.get_mut(&id) else {
            // Whoever doesn't say hello first is talking to the wrong socket.
            return self.server.hang_up(id);
        };
        let from_session = program.app == "session";
        program.lines.push(line.clone());
        if line.is_for_session() && !from_session {
            if let Some(request) = line.request() {
                let refusal = Refusal::new(code::DENIED, "Only the session manager may do that.");
                self.server.answer(id, request, Err::<(), _>(refusal));
            }
            return;
        }
        match line {
            ToCompositor::Tree { window, root } => {
                program.trees.insert(window, root);
            }
            ToCompositor::Watch { what } => self.watch(id, what),
            ToCompositor::Window { id, action } => self.act(id, action),
            // Its three windows belong to nobody who could send this.
            ToCompositor::OwnWindow { .. } => {}
            ToCompositor::ShowWorkspace { workspace } => self.show_workspace(workspace),
            ToCompositor::Commands {
                request,
                id: window,
            } => {
                let list = self.commands(window);
                self.server.answer(id, request, Ok(Commands { list }));
            }
            ToCompositor::TryDisplays {
                request,
                displays,
                seconds,
            } => {
                let old = std::mem::replace(&mut self.displays, displays);
                // A second trial goes back to where the first one began.
                let before = self.trial.take().map_or(old, |trial| trial.before);
                self.trial = Some(Trial { before, seconds });
                self.tell_displays();
                self.server.answer(id, request, Ok(()));
            }
            ToCompositor::KeepDisplays { request } => {
                let answer = self.end_trial(true);
                self.server.answer(id, request, answer);
            }
            ToCompositor::DropDisplays { request } => {
                let answer = self.end_trial(false);
                self.server.answer(id, request, answer);
            }
            ToCompositor::SetDisplays { request, displays } => {
                self.trial = None;
                self.displays = displays;
                self.tell_displays();
                self.server.answer(id, request, Ok(()));
            }
            ToCompositor::Token { request, .. } => {
                self.tokens += 1;
                let token = Token {
                    token: format!("fake-{}", self.tokens),
                };
                self.server.answer(id, request, Ok(token));
            }
            ToCompositor::Lock { .. } => {
                if self.lock == LockState::Open {
                    self.set_lock(LockState::Covered);
                }
                // The answer is a line of its own, also for those who don't watch and if nothing changed.
                self.server.send(id, &ToProgram::Lock { state: self.lock });
            }
            // Written down, and there is nothing to see here.
            ToCompositor::Hello { .. }
            | ToCompositor::Done(_)
            | ToCompositor::SetLayout { .. }
            | ToCompositor::RunCommand { .. }
            | ToCompositor::Frame { .. }
            | ToCompositor::OpenBeside { .. }
            | ToCompositor::SetShortcuts { .. }
            | ToCompositor::LockScreen { .. }
            | ToCompositor::NightLight { .. }
            | ToCompositor::SetKeyboard { .. }
            | ToCompositor::Unknown => {}
        }
    }

    /// Only its own Explorer has a menu, and only this line in it.
    fn commands(&self, window: u64) -> Vec<Command> {
        let is_files = self
            .windows
            .iter()
            .any(|it| it.id == window && it.app == "explorer");
        let new_folder = Command {
            id: "explorer.new-folder".into(),
            name: "New folder".into(),
            menu: "File".into(),
            keys: Some("Alt+N".into()),
        };
        is_files.then_some(new_folder).into_iter().collect()
    }

    fn watch(&mut self, id: ProgramId, what: Vec<Topic>) {
        for topic in &what {
            let line = match topic {
                Topic::Windows => ToProgram::Windows {
                    list: self.windows.clone(),
                },
                Topic::Workspaces => self.workspaces(),
                Topic::Lock => ToProgram::Lock { state: self.lock },
                Topic::Displays => self.described(),
                Topic::Super | Topic::Shortcuts | Topic::Unknown => continue,
            };
            self.server.send(id, &line);
        }
        self.watchers.entry(id).or_default().extend(what);
    }

    /// Sends a line to everybody who watches this.
    fn tell(&mut self, topic: Topic, line: &ToProgram) {
        for (id, topics) in &self.watchers {
            if topics.contains(&topic) {
                self.server.send(*id, line);
            }
        }
    }

    fn workspaces(&self) -> ToProgram {
        ToProgram::Workspaces {
            current: self.workspace,
            count: WORKSPACES,
        }
    }

    fn described(&self) -> ToProgram {
        let screens = self.displays.iter().map(|display| Screen {
            name: display.name.clone(),
            title: "Fake display".into(),
            modes: vec![
                Mode {
                    width: 1440,
                    height: 900,
                    refresh: 60_000,
                },
                Mode {
                    width: 1280,
                    height: 800,
                    refresh: 60_000,
                },
            ],
        });
        ToProgram::Displays {
            list: self.displays.clone(),
            unconfirmed: self.trial.is_some(),
            seconds: self.trial.as_ref().map(|trial| trial.seconds),
            screens: screens.collect(),
        }
    }

    fn tell_displays(&mut self) {
        let line = self.described();
        self.tell(Topic::Displays, &line);
    }

    fn end_trial(&mut self, keep: bool) -> Result<(), Refusal> {
        let Some(trial) = self.trial.take() else {
            return Err(Refusal::new(
                code::REFUSED,
                "The time was up, so the previous layout is back.",
            ));
        };
        if !keep {
            self.displays = trial.before;
        }
        self.tell_displays();
        Ok(())
    }

    fn set_lock(&mut self, state: LockState) {
        if self.lock != state {
            self.lock = state;
            self.tell(Topic::Lock, &ToProgram::Lock { state });
        }
    }

    fn set_window(&mut self, window: Window) {
        match self.windows.iter_mut().find(|old| old.id == window.id) {
            Some(old) if *old == window => return,
            Some(old) => *old = window.clone(),
            None => self.windows.push(window.clone()),
        }
        self.tell(Topic::Windows, &ToProgram::WindowChanged { window });
    }

    fn close_window(&mut self, id: u64) {
        let before = self.windows.len();
        self.windows.retain(|window| window.id != id);
        if self.windows.len() < before {
            self.tell(Topic::Windows, &ToProgram::WindowClosed { id });
        }
    }

    fn act(&mut self, id: u64, action: WindowAction) {
        let Some(mut window) = self.windows.iter().find(|window| window.id == id).cloned() else {
            return;
        };
        match action {
            WindowAction::Activate => {
                self.show_workspace(window.workspace);
                for mut other in self.windows.clone() {
                    if other.id != id && other.active {
                        other.active = false;
                        self.set_window(other);
                    }
                }
                (window.active, window.visible) = (true, true);
            }
            WindowAction::Close => return self.close_window(id),
            WindowAction::Hide => (window.active, window.visible) = (false, false),
            WindowAction::Zoom => {
                if let Some(display) = self.displays.first() {
                    window.bounds = Rect {
                        x: 0.0,
                        y: 24.0,
                        width: f64::from(display.width) / display.scale,
                        height: f64::from(display.height) / display.scale - 24.0,
                    };
                }
            }
            WindowAction::ToWorkspace { workspace } => {
                if !(1..=WORKSPACES).contains(&workspace) {
                    return;
                }
                window.workspace = workspace;
                window.visible = workspace == self.workspace;
                window.active &= window.visible;
            }
            WindowAction::StackOnto { onto } => {
                let Some(mut other) = self
                    .windows
                    .iter()
                    .find(|it| it.id == onto && onto != id)
                    .cloned()
                else {
                    return;
                };
                other.stack = other.stack.or(Some(onto));
                window.stack = other.stack;
                window.workspace = other.workspace;
                window.bounds = other.bounds;
                self.set_window(other);
            }
            WindowAction::Unstack => window.stack = None,
            WindowAction::Unknown => return,
        }
        self.set_window(window);
    }

    fn show_workspace(&mut self, workspace: u32) {
        if workspace == self.workspace || !(1..=WORKSPACES).contains(&workspace) {
            return;
        }
        self.workspace = workspace;
        let line = self.workspaces();
        self.tell(Topic::Workspaces, &line);
        for mut window in self.windows.clone() {
            window.visible = window.workspace == workspace;
            window.active &= window.visible;
            self.set_window(window);
        }
    }
}
