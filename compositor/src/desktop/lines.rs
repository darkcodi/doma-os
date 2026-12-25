//! `desktop.sock`: what Doma's own programs ask for, and what they hear. The lines are in [`doma_desktop`].
//!
//! Whoever connects through this socket is a program of Doma. A few lines only count if they come from the process that started
//! this one, which is the session manager. The kernel says whose they are, and never the program itself.
//!
//! **Two names for a window.** A program calls its windows by keys of its own, which it also sets as `xdg_toplevel_tag_v1`. The
//! Deskbar and Search use the numbers of [`crate::wm`]. The two are joined here, by process and key.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    os::fd::AsFd,
    path::PathBuf,
    time::{Duration, Instant},
};

use doma_desktop::{
    Commands, Done, ProgramId, Refusal, Server, ServerEvent, ToCompositor, ToProgram, Token, Topic,
    VERSION, WindowAction, code,
};
use doma_screens::protocol::{Rect, Window};
use serde::Serialize;
use smithay::{
    input::keyboard::Layout,
    reexports::{
        calloop::{Interest, Mode, PostAction, generic::Generic},
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
};

use crate::{
    options::{Keyboard, Listen},
    run::StartError,
    sockets::{Socket, SocketError},
    state::State,
    wm::{self, Info, WindowId},
};

/// Search that opens later than this after a tap on `Super` would only surprise.
const STILL_WANTED: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Lines {
    server: Option<Server>,
    pub path: Option<PathBuf>,
    /// The process that may do everything.
    session: u32,
    /// The name of this virtual screen, if it is one.
    screen: Option<String>,
    programs: BTreeMap<ProgramId, Program>,
    /// Questions of ours that nobody has answered.
    asked: HashMap<(ProgramId, u64), Asked>,
    /// When `Super` was tapped before anybody listened.
    tapped: Option<Instant>,
    frames: Vec<FrameWish>,
    /// Which window of a process opens next to which other one of it, by their keys.
    beside: HashMap<(u32, String), String>,
    /// What those who watch windows know.
    windows: BTreeMap<u64, Window>,
    /// The present workspace and their number, as far as those who watch know.
    workspaces: (u32, u32),
    /// Something may be different from that.
    news: bool,
}

struct Program {
    app: String,
    pid: u32,
    watches: BTreeSet<Topic>,
}

/// A question that was passed on to the program behind a window.
struct Asked {
    what: What,
    /// The key of the window.
    window: String,
    /// Other connections of the same process, in case this one knows nothing of windows.
    rest: Vec<ProgramId>,
}

#[derive(Clone)]
enum What {
    Commands { by: ProgramId, request: u64 },
    Run(String),
}

/// Windows that should have another frame, whether they are open yet or not.
struct FrameWish {
    by: ProgramId,
    pid: u32,
    /// `None`: all windows of the process.
    window: Option<String>,
    style: String,
    label: String,
}

impl FrameWish {
    fn is_for(&self, info: &Info) -> bool {
        info.pid == Some(self.pid)
            && (self.window.is_none() || self.window.as_deref() == info.key.as_deref())
    }
}

impl std::fmt::Debug for Lines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names = self.programs.values().map(|program| &program.app);
        f.debug_list().entries(names).finish()
    }
}

impl Lines {
    pub fn new() -> Lines {
        Lines {
            session: rustix::process::getppid().map_or(0, |pid| pid.as_raw_nonzero().get() as u32),
            screen: std::env::var("DOMA_SCREEN")
                .ok()
                .filter(|name| !name.is_empty()),
            ..Lines::default()
        }
    }

    pub fn set_session(&mut self, pid: u32) {
        self.session = pid;
    }

    pub fn server(&mut self) -> Option<&mut Server> {
        self.server.as_mut()
    }

    fn send(&mut self, to: ProgramId, line: &ToProgram) {
        if let Some(server) = &mut self.server {
            server.send(to, line);
        }
    }

    fn answer(&mut self, to: ProgramId, request: u64, answer: Result<impl Serialize, Refusal>) {
        if let Some(server) = &mut self.server {
            server.answer(to, request, answer);
        }
    }

    fn is_session(&self, id: ProgramId) -> bool {
        self.programs
            .get(&id)
            .is_some_and(|program| program.pid == self.session)
    }

    pub(super) fn is_watched(&self, topic: Topic) -> bool {
        self.programs
            .values()
            .any(|program| program.watches.contains(&topic))
    }

    /// Sends a line to everybody who watches this.
    fn tell(&mut self, topic: Topic, line: &ToProgram) {
        let Some(server) = &mut self.server else {
            return;
        };
        for (id, program) in &self.programs {
            if program.watches.contains(&topic) {
                server.send(*id, line);
            }
        }
    }

    /// The connections of the process a window belongs to, the most likely one first, and what they call the window.
    fn behind(&self, info: &Info) -> (Vec<ProgramId>, String) {
        let Some(key) = &info.key else {
            return (Vec::new(), String::new());
        };
        let mut found: Vec<_> = self
            .programs
            .iter()
            .filter(|(_, program)| info.pid == Some(program.pid))
            .collect();
        found.sort_by_key(|(_, program)| *program.app != *info.app);
        (
            found.into_iter().map(|(id, _)| *id).collect(),
            key.to_string(),
        )
    }

    /// Passes a question on to the first of these. Returns whether there was one.
    fn ask(&mut self, mut whom: Vec<ProgramId>, window: String, what: What) -> bool {
        if whom.is_empty() {
            return false;
        }
        let first = whom.remove(0);
        let Some(server) = &mut self.server else {
            return false;
        };
        let request = server.ask(first, |request| match &what {
            What::Commands { .. } => ToProgram::Commands {
                request,
                window: window.clone(),
            },
            What::Run(command) => ToProgram::Invoke {
                request,
                window: window.clone(),
                id: command.clone(),
                action: "click".into(),
                value: None,
            },
        });
        self.asked.insert(
            (first, request),
            Asked {
                what,
                window,
                rest: whom,
            },
        );
        true
    }

    /// Nobody could answer.
    fn give_up(&mut self, what: What) {
        match what {
            // An app that describes nothing has no commands, and that is an answer.
            What::Commands { by, request } => self.answer(by, request, Ok(Commands::default())),
            What::Run(command) => tracing::warn!("Nobody knows the command \"{command}\"."),
        }
    }

    /// The answer to one of our questions. Gives it back if it was none.
    fn answered(&mut self, by: ProgramId, done: Done) -> Option<Done> {
        let Some(Asked { what, window, rest }) = self.asked.remove(&(by, done.request)) else {
            return Some(done);
        };
        match (done.into_result(), what) {
            (Ok(list), What::Commands { by, request }) => self.answer(by, request, Ok(list)),
            (Ok(_), What::Run(_)) => {}
            (Err(refusal), what)
                if [code::UNSUPPORTED, code::NOT_FOUND].contains(&&*refusal.code) =>
            {
                if !self.ask(rest, window, what.clone()) {
                    self.give_up(what);
                }
            }
            (Err(refusal), What::Commands { by, request }) => {
                self.answer(by, request, Err::<(), _>(refusal));
            }
            (Err(refusal), What::Run(command)) => {
                tracing::warn!("The command \"{command}\" wasn't run: {refusal}");
            }
        }
        None
    }

    fn forget(&mut self, id: ProgramId) {
        if let Some(program) = self.programs.remove(&id) {
            self.beside.retain(|(pid, _), _| *pid != program.pid);
        }
        self.frames.retain(|wish| wish.by != id);
        let lost: Vec<_> = self
            .asked
            .extract_if(|(asked, _), _| *asked == id)
            .collect();
        for (_, Asked { what, window, rest }) in lost {
            if !self.ask(rest, window, what.clone()) {
                self.give_up(what);
            }
        }
    }
}

pub(super) fn listen(state: &mut State, listen: Listen) -> Result<(), StartError> {
    let Some(socket) = Socket::open(listen, Some("doma/desktop.sock".as_ref()))? else {
        return Ok(());
    };
    let watch = |error: String| StartError::Socket(SocketError::Watch(error));
    let server = Server::new().map_err(|error| watch(error.to_string()))?;
    let ready = server
        .as_fd()
        .try_clone_to_owned()
        .map_err(|error| watch(error.to_string()))?;
    let source = Generic::new(ready, Interest::READ, Mode::Level);
    state
        .loop_handle
        .insert_source(source, |_, _, state| {
            state.read_lines();
            Ok(PostAction::Continue)
        })
        .map_err(|error| watch(error.to_string()))?;
    state.desktop.lines.server = Some(server);
    state.desktop.lines.path = socket.path().map(Into::into);
    socket.watch(state, |state, stream| {
        if let Some(server) = state.desktop.lines.server()
            && let Err(error) = server.add(stream)
        {
            tracing::warn!("A program can't talk to the desktop: {error}");
        }
    })?;
    Ok(())
}

/// Reading and sending.
impl State {
    /// Everything that has arrived.
    pub(super) fn read_lines(&mut self) {
        let Some(server) = self.desktop.lines.server() else {
            return;
        };
        for event in server.dispatch() {
            match event {
                ServerEvent::Line(id, line) => self.hear(id, line),
                ServerEvent::Gone(id) => {
                    if self.desktop.lines.programs.contains_key(&id) {
                        crate::screen::program_went(self, id);
                        self.desktop.lines.forget(id);
                        self.desktop.lines.news = true;
                    }
                }
            }
        }
    }

    fn hear(&mut self, id: ProgramId, line: ToCompositor) {
        let lines = &mut self.desktop.lines;
        if !lines.programs.contains_key(&id) {
            let ToCompositor::Hello { app, build, .. } = line else {
                tracing::warn!("A program didn't say hello on desktop.sock and is cut off.");
                if let Some(server) = lines.server() {
                    server.hang_up(id);
                }
                return;
            };
            return self.welcome(id, app, &build);
        }
        if line.is_for_session() && !lines.is_session(id) {
            let app = &lines.programs[&id].app;
            tracing::warn!("\"{app}\" asked for something that only the session manager may do.");
            if let Some(request) = line.request() {
                let refusal = Refusal::new(code::DENIED, "Only the session manager may do that.");
                lines.answer(id, request, Err::<(), _>(refusal));
            }
            return;
        }
        match line {
            ToCompositor::Hello { .. } | ToCompositor::Unknown => {}
            ToCompositor::Tree { window, root } => crate::screen::tree(self, id, window, root),
            ToCompositor::Done(done) => {
                if let Some(done) = lines.answered(id, done) {
                    crate::screen::done(self, id, done);
                }
            }
            ToCompositor::Watch { what } => self.watch(id, what),
            ToCompositor::Window { id, action } => self.act_on(WindowId(id), action),
            ToCompositor::OwnWindow { window, action } => {
                let pid = lines.programs[&id].pid;
                let own =
                    self.windows.wm.windows().find(|info| {
                        info.pid == Some(pid) && info.key.as_deref() == Some(&*window)
                    });
                if let Some(own) = own {
                    self.act_on(own.id, action);
                }
            }
            ToCompositor::ShowWorkspace { workspace } => {
                let there = workspace.checked_sub(1).ok_or(wm::Refusal::NoWorkspace);
                match there.and_then(|workspace| self.go_to_workspace(workspace)) {
                    Ok(()) => {
                        // The Deskbar has the keyboard after a click on its workspaces. The next key is for the window there.
                        self.focused_layer = None;
                        self.layout_changed();
                    }
                    Err(refusal) => tracing::debug!("{refusal}"),
                }
            }
            ToCompositor::SetLayout { layout } => self.set_layout(layout),
            ToCompositor::Commands {
                request,
                id: window,
            } => {
                let what = What::Commands { by: id, request };
                match self.windows.wm.info(WindowId(window)) {
                    Some(info) => self.pass_on(&info, what),
                    None => {
                        let refusal =
                            Refusal::new(code::NOT_FOUND, "This window is closed already.");
                        self.desktop
                            .lines
                            .answer(id, request, Err::<(), _>(refusal));
                    }
                }
            }
            ToCompositor::RunCommand {
                id: window,
                command,
            } => {
                if let Some(info) = self.windows.wm.info(WindowId(window)) {
                    self.pass_on(&info, What::Run(command));
                }
            }
            ToCompositor::TryDisplays {
                request,
                displays,
                seconds,
            } => {
                let (on, _) = super::displays::split(displays);
                let done = self.try_displays(on, Duration::from_secs(seconds.into()));
                self.answer_displays(id, request, done);
            }
            ToCompositor::KeepDisplays { request } => {
                let done = self.keep_displays();
                self.answer_displays(id, request, done);
            }
            ToCompositor::DropDisplays { request } => {
                let done = self.drop_displays();
                self.answer_displays(id, request, done);
            }
            ToCompositor::SetDisplays { request, displays } => {
                let (on, off) = super::displays::split(displays);
                let done = self.prefer_displays(on, off);
                self.answer_displays(id, request, done);
            }
            ToCompositor::NightLight { warmth } => {
                if !self.set_warmth(warmth) {
                    tracing::debug!("Not every display can show the night light.");
                }
            }
            ToCompositor::SetKeyboard { layouts, variants } => {
                // The rest as at the start, where the session manager also says no more than these two.
                let keyboard = Keyboard {
                    layout: layouts,
                    variant: variants,
                    ..Keyboard::default()
                };
                if let Err(error) = self.set_keyboard(&keyboard) {
                    tracing::warn!("{error}");
                }
            }
            ToCompositor::Frame {
                window,
                pid,
                style,
                label,
            } => {
                self.dress_windows(id, window, pid, style, label);
            }
            ToCompositor::OpenBeside { window, other } => {
                let lines = &mut self.desktop.lines;
                let pid = lines.programs[&id].pid;
                lines.beside.insert((pid, window), other);
            }
            ToCompositor::SetShortcuts { list } => {
                let list = list
                    .into_iter()
                    .map(|shortcut| (shortcut.id, shortcut.keys));
                for problem in self.seat.shortcuts.set(list) {
                    tracing::warn!("{problem}");
                }
            }
            ToCompositor::Token { request, app } => {
                let token = crate::thirdparty::token_for(self, &app)
                    .map(|token| Token { token })
                    .ok_or_else(|| {
                        Refusal::new(code::UNSUPPORTED, "This desktop has no tokens for apps.")
                    });
                self.desktop.lines.answer(id, request, token);
            }
            ToCompositor::Lock { request } => {
                self.lock_session();
                let state = self.desktop.lock.state;
                // Also if nothing has changed, and if the asker doesn't watch.
                self.desktop.lines.send(id, &ToProgram::Lock { state });
                self.desktop.lines.answer(id, request, Ok(()));
            }
            ToCompositor::LockScreen { pid } => self.name_lock_screen(pid),
        }
    }

    fn welcome(&mut self, id: ProgramId, app: String, build: &str) {
        let lines = &mut self.desktop.lines;
        let Some(pid) = lines.server.as_ref().and_then(|server| server.pid(id)) else {
            return;
        };
        tracing::debug!("\"{app}\" of the build {build} is process {pid}");
        let screen = lines.screen.clone();
        let program = Program {
            app: app.clone(),
            pid,
            watches: BTreeSet::new(),
        };
        lines.programs.insert(id, program);
        lines.send(
            id,
            &ToProgram::Welcome {
                version: VERSION,
                build: env!("CARGO_PKG_VERSION").into(),
                screen,
            },
        );
        // Windows that were open before can answer now.
        lines.news = true;
        crate::screen::program_came(self, id, pid, &app);
    }

    /// Sends the present state of these, and every change from now on.
    fn watch(&mut self, id: ProgramId, what: Vec<Topic>) {
        // The others first, also during a drag. What is sent below counts as known to everybody, so they would never hear of a
        // difference that they haven't been told by then.
        self.tell_differences();
        for topic in what {
            let line = match topic {
                Topic::Windows => {
                    let list: Vec<Window> = self.describe_windows();
                    self.desktop.lines.windows =
                        list.iter().map(|it| (it.id, it.clone())).collect();
                    Some(ToProgram::Windows { list })
                }
                Topic::Workspaces => {
                    self.desktop.lines.workspaces = self.count_workspaces();
                    let (current, count) = self.desktop.lines.workspaces;
                    Some(ToProgram::Workspaces { current, count })
                }
                Topic::Lock => Some(ToProgram::Lock {
                    state: self.desktop.lock.state,
                }),
                Topic::Displays => Some(self.describe_displays()),
                Topic::Shortcuts if !self.desktop.lines.is_session(id) => continue,
                Topic::Super => {
                    // Right after sign-in, a tap is quicker than Search.
                    let tapped = self.desktop.lines.tapped.take();
                    tapped
                        .filter(|at| at.elapsed() < STILL_WANTED && !self.is_covered())
                        .map(|_| ToProgram::Super)
                }
                Topic::Shortcuts => None,
                Topic::Unknown => continue,
            };
            let lines = &mut self.desktop.lines;
            if let Some(line) = line {
                lines.send(id, &line);
            }
            if let Some(program) = lines.programs.get_mut(&id) {
                program.watches.insert(topic);
            }
        }
    }

    /// Tells those who watch windows and workspaces what is different. Part of the end of every turn.
    pub(super) fn tell_news(&mut self) {
        // Where a window is matters once it is let go. Until then, every step of it would wake up the Deskbar and Search.
        if self.windows.wm.dragging().is_none() {
            self.tell_differences();
        }
    }

    fn tell_differences(&mut self) {
        if !std::mem::take(&mut self.desktop.lines.news) {
            return;
        }
        if self.desktop.lines.is_watched(Topic::Windows) {
            let now = self.describe_windows();
            let lines = &mut self.desktop.lines;
            let mut before = std::mem::take(&mut lines.windows);
            for window in &now {
                if before.remove(&window.id).as_ref() != Some(window) {
                    let window = window.clone();
                    lines.tell(Topic::Windows, &ToProgram::WindowChanged { window });
                }
            }
            for id in before.into_keys() {
                lines.tell(Topic::Windows, &ToProgram::WindowClosed { id });
            }
            lines.windows = now.into_iter().map(|window| (window.id, window)).collect();
        }
        let now = self.count_workspaces();
        let lines = &mut self.desktop.lines;
        if std::mem::replace(&mut lines.workspaces, now) != now {
            let (current, count) = now;
            lines.tell(Topic::Workspaces, &ToProgram::Workspaces { current, count });
        }
    }

    pub(super) fn news(&mut self) {
        self.desktop.lines.news = true;
    }

    pub(super) fn tell_lock_state(&mut self) {
        let state = self.desktop.lock.state;
        self.desktop
            .lines
            .tell(Topic::Lock, &ToProgram::Lock { state });
    }

    pub(super) fn tell_displays(&mut self) {
        if self.desktop.lines.is_watched(Topic::Displays) {
            let line = self.describe_displays();
            self.desktop.lines.tell(Topic::Displays, &line);
        }
    }

    /// `Super` was tapped. Whoever listens usually opens something, and an open menu would keep the keyboard from it.
    pub(super) fn super_tapped(&mut self) {
        if self.desktop.lines.is_watched(Topic::Super) {
            self.dismiss_popups();
            self.desktop.lines.tell(Topic::Super, &ToProgram::Super);
        } else {
            // The next tap would close Search again.
            let tapped = &mut self.desktop.lines.tapped;
            *tapped = tapped.is_none().then(Instant::now);
        }
    }

    /// Only the session manager can watch these.
    pub(super) fn shortcut_pressed(&mut self, id: &str) {
        let line = ToProgram::Shortcut { id: id.into() };
        self.desktop.lines.tell(Topic::Shortcuts, &line);
    }

    /// The session should end, for example because the window around it was closed: `sign-out`, `restart`, `shut-down` or
    /// `sleep`, as in `Leave` on the bus. The session manager decides. Without one, only this compositor stops.
    pub fn leave(&mut self, how: &str) {
        let lines = &mut self.desktop.lines;
        let session = lines
            .programs
            .keys()
            .copied()
            .find(|id| lines.is_session(*id));
        match session {
            Some(id) => lines.send(id, &ToProgram::Leave { how: how.into() }),
            None => self.stop(),
        }
    }
}

/// Windows, for the Deskbar and Search.
impl State {
    fn describe_windows(&self) -> Vec<Window> {
        self.windows
            .wm
            .windows()
            .map(|info| self.describe_window(&info))
            .collect()
    }

    /// A window in the words of the two sockets.
    pub fn describe_window(&self, info: &Info) -> Window {
        let rect = |rect: wm::Rect| Rect {
            x: rect.x.into(),
            y: rect.y.into(),
            width: rect.width.into(),
            height: rect.height.into(),
        };
        let programs = &self.desktop.lines.programs;
        Window {
            id: info.id.0,
            app: info.app.to_string(),
            title: info.title.to_string(),
            bounds: rect(info.content),
            tab: rect(info.tab),
            active: info.active,
            visible: info.visible,
            workspace: info.workspace + 1,
            stack: info.stacked.then_some(info.stack.0),
            pid: info.pid,
            has_tree: info.key.is_some()
                && programs
                    .values()
                    .any(|program| info.pid == Some(program.pid)),
            parent: info.parent.map(|parent| parent.0),
            minimized: info.minimized,
            attention: info.attention,
        }
    }

    /// The present one, counted from 1, and how many there are.
    fn count_workspaces(&self) -> (u32, u32) {
        (
            self.windows.wm.workspace() + 1,
            self.windows.wm.workspaces(),
        )
    }

    fn act_on(&mut self, id: WindowId, action: WindowAction) {
        match action {
            WindowAction::Activate => {
                // Usually the Deskbar or Search has the keyboard right now, because it was clicked.
                self.focused_layer = None;
                self.activate_window(id);
                self.layout_changed();
            }
            WindowAction::Close => self.close_window(id),
            WindowAction::Hide => self.minimize_window(id),
            WindowAction::Zoom => self.zoom_window(id),
            WindowAction::ToWorkspace { workspace } => {
                let there = workspace.checked_sub(1).ok_or(wm::Refusal::NoWorkspace);
                self.try_on_windows(|wm| wm.send_to_workspace(id, there?));
            }
            WindowAction::StackOnto { onto } => {
                self.try_on_windows(|wm| wm.stack(id, WindowId(onto), None));
            }
            WindowAction::Unstack => {
                self.windows.wm.unstack(id);
                self.windows_changed();
            }
            WindowAction::Unknown => {}
        }
    }

    fn try_on_windows(&mut self, change: impl FnOnce(&mut wm::Wm) -> Result<(), wm::Refusal>) {
        match change(&mut self.windows.wm) {
            Ok(()) => self.windows_changed(),
            // Usually the window has been closed meanwhile.
            Err(refusal) => tracing::debug!("{refusal}"),
        }
    }

    fn pass_on(&mut self, window: &Info, what: What) {
        let (mut whom, key) = self.desktop.lines.behind(window);
        if let What::Commands { by, .. } = &what {
            // It wouldn't ask if it knew.
            whom.retain(|id| id != by);
        }
        if !self.desktop.lines.ask(whom, key, what.clone()) {
            self.desktop.lines.give_up(what);
        }
    }

    fn dress_windows(
        &mut self,
        by: ProgramId,
        window: Option<String>,
        pid: Option<u32>,
        style: String,
        label: Option<String>,
    ) {
        let lines = &mut self.desktop.lines;
        let (pid, window) = match (window, pid) {
            (Some(window), _) => (lines.programs[&by].pid, Some(window)),
            (None, Some(pid)) => (pid, None),
            (None, None) => return,
        };
        // The usual frame has no name in there.
        let style = if style == "window" {
            String::new()
        } else {
            style
        };
        let label = label.unwrap_or_default();
        lines
            .frames
            .retain(|wish| (wish.pid, &wish.window) != (pid, &window));
        let wish = FrameWish {
            by,
            pid,
            window,
            style,
            label,
        };
        let meant: Vec<WindowId> = self
            .windows
            .wm
            .windows()
            .filter(|info| wish.is_for(info))
            .map(|info| info.id)
            .collect();
        for id in meant {
            self.set_window_style(id, &wish.style);
            self.set_window_label(id, &wish.label);
        }
        if !(wish.style.is_empty() && wish.label.is_empty()) {
            self.desktop.lines.frames.push(wish);
        }
    }

    /// The window that a new one of the same process should open next to.
    pub(crate) fn window_beside(&self, new: &WlSurface, key: Option<&str>) -> Option<WindowId> {
        let pid = new
            .client()
            .and_then(|client| crate::clients::pid(&client))?;
        let pid = u32::try_from(pid).ok()?;
        let other = self.desktop.lines.beside.get(&(pid, key?.to_string()))?;
        let mut windows = self.windows.wm.windows();
        windows
            .find(|info| info.pid == Some(pid) && info.key.as_deref() == Some(other))
            .map(|info| info.id)
    }

    /// A window that somebody has wished another frame for before it opened.
    pub(super) fn dress_new_window(&mut self, id: WindowId) {
        let Some(info) = self.windows.wm.info(id) else {
            return;
        };
        let wish = self
            .desktop
            .lines
            .frames
            .iter()
            .find(|wish| wish.is_for(&info));
        if let Some((style, label)) = wish.map(|wish| (wish.style.clone(), wish.label.clone())) {
            self.set_window_style(id, &style);
            self.set_window_label(id, &label);
        }
    }
}

/// Keyboard and displays.
impl State {
    /// The one with this number among the layouts that are set. Also for the lock screen, so it works while covered.
    fn set_layout(&mut self, layout: u32) {
        let keyboard = self.seat.keyboard().clone();
        keyboard.with_xkb_state(self, |mut context| {
            let known = context
                .xkb()
                .lock()
                .is_ok_and(|xkb| xkb.layouts().any(|known| known == Layout(layout)));
            if known {
                context.set_layout(Layout(layout));
            }
        });
    }

    fn answer_displays(
        &mut self,
        to: ProgramId,
        request: u64,
        done: Result<(), impl std::fmt::Display>,
    ) {
        let done = done.map_err(|error| Refusal::new(code::REFUSED, error.to_string()));
        self.desktop.lines.answer(to, request, done);
    }
}
