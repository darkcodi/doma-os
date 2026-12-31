//! Stands in for the compositor's end of `desktop.sock`, for tests of programs that use [`Client`](crate::Client).
//!
//! It draws nothing. It has three windows of its own, does what it is told, answers those who watch, and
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
    Clicks, Command, Commands, Front, LockState, Refusal, Screen, Seen, Server, ServerEvent,
    ToCompositor, ToProgram, Token, Topic, VERSION, WindowAction, code,
};
use crate::{Mode, ProgramId};
use doma_profile::{Display, Projection};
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

    /// Whether a program has sent such a line. Doesn't wait.
    pub fn has_heard(&self, app: &str, line: impl Fn(&ToCompositor) -> bool) -> bool {
        let state = self.inner.lock();
        let mut programs = state.programs.values().filter(|program| program.app == app);
        programs.any(|program| program.lines.iter().any(&line))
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

    /// Other keyboard layouts, by name, and the one in use.
    pub fn set_layouts(&self, names: &[&str], current: u32) {
        let mut state = self.inner.lock();
        state.layouts = (
            names.iter().map(|name| (*name).to_owned()).collect(),
            current,
        );
        let line = state.described_layouts();
        state.tell(Topic::Keyboard, &line);
    }

    pub fn windows(&self) -> Vec<Window> {
        self.inner.lock().windows.clone()
    }

    /// Opens a window, or changes the one with the same `id`.
    pub fn set_window(&self, window: Window) {
        self.inner.lock().set_window(window);
    }

    /// Says how much somebody sees of each window. It has nothing to do with [`Fake::windows`], and nobody sees any at first.
    pub fn set_seen(&self, seen: Vec<Seen>) {
        let mut state = self.inner.lock();
        state.seen = seen.clone();
        state.tell(Topic::Seen, &ToProgram::Seen { list: seen });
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
    /// What showed on them, if that is what changed.
    was: Option<Projection>,
    seconds: u32,
}

struct State {
    server: Server,
    programs: BTreeMap<ProgramId, Program>,
    watchers: BTreeMap<ProgramId, BTreeSet<Topic>>,
    windows: Vec<Window>,
    seen: Vec<Seen>,
    lock: LockState,
    /// The keyboard layouts, and the one in use.
    layouts: (Vec<String>, u32),
    displays: Vec<Display>,
    projection: Option<Projection>,
    trial: Option<Trial>,
    tokens: u32,
}

impl State {
    fn new(server: Server) -> State {
        let window = |id: u64, app: &str, title: &str, minimized: bool| -> Window {
            let (x, y) = (40.0 * id as f64, 60.0 * id as f64);
            // Read like a line from a compositor that knows no more than this, so that new fields don't matter here.
            let window = json!({
                "id": id, "app": app, "title": title, "minimized": minimized,
                "bounds": {"x": x, "y": y, "width": 640.0, "height": 420.0},
                "title-bar": {"x": x, "y": y - 19.0, "width": 640.0, "height": 19.0},
                "active": id == 1, "visible": !minimized, "has-tree": app == "explorer",
            });
            serde_json::from_value(window).expect("a window needs more than the fake knows")
        };
        State {
            server,
            seen: Vec::new(),
            programs: BTreeMap::new(),
            watchers: BTreeMap::new(),
            windows: vec![
                window(1, "explorer", "Home", false),
                window(2, "org.mozilla.firefox", "Doma", false),
                window(3, "org.blender.Blender", "Untitled", true),
            ],
            lock: LockState::Open,
            layouts: (vec!["English (US)".into()], 0),
            displays: vec![Display {
                main: false,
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
            projection: None,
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
            ToCompositor::OwnWindow { .. } | ToCompositor::Runs { .. } => {}
            ToCompositor::ToggleDesktop => self.toggle_desktop(),
            ToCompositor::Commands {
                request,
                id: window,
            } => {
                let list = self.commands(window);
                self.server.answer(id, request, Ok(Commands { list }));
            }
            ToCompositor::Front { request } => {
                let front = Front {
                    window: self.windows.iter().find(|window| window.active).cloned(),
                    pointer: (400.0, 300.0),
                    display: Rect {
                        width: 1280.0,
                        height: 800.0,
                        ..Rect::default()
                    },
                    scale: 1.0,
                };
                self.server.answer(id, request, Ok(front));
            }
            ToCompositor::TryDisplays {
                request,
                displays,
                seconds,
            } => {
                let old = std::mem::replace(&mut self.displays, displays);
                // A second trial goes back to where the first one began.
                let before = self.trial.take().map_or(old, |trial| trial.before);
                self.trial = Some(Trial {
                    before,
                    was: None,
                    seconds,
                });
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
            ToCompositor::Project { show, seconds } => {
                let was = self.projection.replace(show);
                self.trial = seconds.map(|seconds| Trial {
                    before: self.displays.clone(),
                    was,
                    seconds,
                });
                self.tell_displays();
            }
            ToCompositor::SetDisplays {
                request, displays, ..
            } => {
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
            ToCompositor::Preview { request } => {
                if self.lock == LockState::Open {
                    self.set_lock(LockState::Picture);
                }
                self.server.answer(id, request, Ok(()));
            }
            ToCompositor::SetLayout { layout } => {
                if (layout as usize) < self.layouts.0.len() {
                    self.layouts.1 = layout;
                    self.tell(Topic::Keyboard, &self.described_layouts());
                }
            }
            // Written down, and there is nothing to see here.
            ToCompositor::Hello { .. }
            | ToCompositor::Done(_)
            | ToCompositor::AskForAnswer { .. }
            | ToCompositor::WindowMenu { .. }
            | ToCompositor::RunCommand { .. }
            | ToCompositor::Frame { .. }
            | ToCompositor::SetShortcuts { .. }
            | ToCompositor::LockScreen { .. }
            | ToCompositor::NightLight { .. }
            | ToCompositor::SetKeyboard { .. }
            | ToCompositor::Touchpad { .. }
            | ToCompositor::SetPointing(_)
            | ToCompositor::Away { .. }
            | ToCompositor::KeepAwake { .. }
            | ToCompositor::LockPicture { .. }
            | ToCompositor::Stay
            | ToCompositor::Sharing { .. }
            | ToCompositor::GuardClipboard { .. }
            | ToCompositor::Unknown => {}
            // Like a compositor from before there was a proof. It has no door for the parts anyway.
            ToCompositor::Look { request } | ToCompositor::Proven { request, .. } => {
                let refusal = Refusal::new(code::UNSUPPORTED, "The stand-in shows no screen.");
                self.server.answer(id, request, Err::<(), _>(refusal));
            }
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
                Topic::Lock => ToProgram::Lock { state: self.lock },
                Topic::Away => ToProgram::Away {
                    picture: false,
                    displays_off: false,
                    unused: false,
                },
                Topic::Displays => self.described(),
                Topic::Keyboard => self.described_layouts(),
                Topic::Lid => ToProgram::Lid {
                    closed: false,
                    alone: false,
                },
                Topic::Clicks => ToProgram::Clicks(Clicks::default()),
                Topic::FullScreen => ToProgram::FullScreen { on: false },
                Topic::Seen => ToProgram::Seen {
                    list: self.seen.clone(),
                },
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

    fn described_layouts(&self) -> ToProgram {
        ToProgram::Keyboard {
            layouts: self.layouts.0.clone(),
            current: self.layouts.1,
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
            ..Screen::default()
        });
        ToProgram::Displays {
            list: self.displays.clone(),
            unconfirmed: self.trial.is_some(),
            seconds: self.trial.as_ref().map(|trial| trial.seconds),
            screens: screens.collect(),
            projection: self.projection,
            copies: Vec::new(),
            was: self.trial.as_ref().and_then(|trial| trial.was),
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
            self.projection = trial.was.or(self.projection);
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
                for mut other in self.windows.clone() {
                    if other.id != id && other.active {
                        other.active = false;
                        self.set_window(other);
                    }
                }
                (window.active, window.visible, window.minimized) = (true, true, false);
            }
            WindowAction::Close => return self.close_window(id),
            WindowAction::Minimize => {
                (window.active, window.visible, window.minimized) = (false, false, true);
            }
            WindowAction::Maximize => window.maximized = true,
            WindowAction::Restore if window.minimized => {
                return self.act(id, WindowAction::Activate);
            }
            WindowAction::Restore => window.maximized = false,
            // It has one display.
            WindowAction::OtherDisplay | WindowAction::Unknown => return,
        }
        self.set_window(window);
    }

    /// Minimizes all, or brings all back if none is left to see.
    fn toggle_desktop(&mut self) {
        let minimize = self.windows.iter().any(|window| window.visible);
        for mut window in self.windows.clone() {
            (window.minimized, window.visible) = (minimize, !minimize);
            window.active &= !minimize;
            self.set_window(window);
        }
    }
}
