//! `desktop.sock`: what Doma's own programs ask for, and what they hear. The lines are in [`doma_desktop`].
//!
//! Whoever connects through this socket is a program of Doma. A few lines only count if they come from the process that started
//! this one, which is the session manager. The kernel says whose they are, and never the program itself.
//!
//! **Two names for a window.** A program calls its windows by keys of its own, which it also sets as `xdg_toplevel_tag_v1`. The
//! taskbar and Search use the numbers of [`crate::wm`]. The two are joined here, by process and key.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    os::fd::AsFd,
    path::PathBuf,
    time::{Duration, Instant},
};

use doma_desktop::{
    Commands, Done, ProgramId, Proof, Refusal, Server, ServerEvent, ToCompositor, ToProgram, Token,
    Topic, VERSION, WindowAction, code,
};
use doma_screens::protocol::{Rect, Window};
use doma_who::Sight;
use serde::Serialize;
use smithay::{
    input::keyboard::Layout,
    reexports::{
        calloop::{Interest, Mode, PostAction, generic::Generic},
        wayland_server::Resource,
    },
    utils::SERIAL_COUNTER,
};

use crate::{
    away::{Held, Times},
    clients,
    frame::menu::Offers,
    options::{Keyboard, Listen},
    run::StartError,
    sockets::{Socket, SocketError},
    state::State,
    wm::{self, Info, WindowId},
};

/// A main menu that opens later than this after a tap on `Super` would only surprise.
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
    /// Only a launcher that connected as root can guard a managed group.
    launchers: BTreeSet<ProgramId>,
    /// Questions of ours that nobody has answered.
    asked: HashMap<(ProgramId, u64), Asked>,
    /// When `Super` was tapped before anybody listened.
    tapped: Option<Instant>,
    frames: Vec<FrameWish>,
    /// The lock screen has just answered, see `alive.rs`.
    lock_screen_lives: bool,
    /// Rooms have decided about the clipboard.
    clipboard: Vec<(String, bool)>,
    /// The shortcuts that lock the session, by their ID.
    locks: BTreeSet<String>,
    /// Those that also count behind the lock screen, by their keys.
    always: BTreeSet<String>,
    /// What those who watch windows know.
    windows: BTreeMap<u64, Window>,
    /// Something may be different from that.
    news: bool,
    /// What a click does, as the session manager says it.
    clicks: doma_desktop::Clicks,
    /// What the session manager knows.
    full_screen: bool,
}

struct Program {
    app: String,
    pid: u32,
    watches: BTreeSet<Topic>,
    /// The app in a room for which it answers.
    guards: Option<String>,
    /// When this process was started, if it was the real portal when it asked for a connection that sees the screen.
    looks: Option<u64>,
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
    Commands {
        by: ProgramId,
        request: u64,
    },
    Run(String),
    /// Whether the app of this room may read what others have copied. The answer goes to the clipboard.
    Clipboard {
        app: String,
        by_hand: bool,
    },
    /// Whether the lock screen still answers. What it says doesn't matter.
    LockScreen,
}

/// Windows that should have another frame, whether they are open yet or not.
struct FrameWish {
    by: ProgramId,
    pid: u32,
    /// `None`: all windows of the process.
    window: Option<String>,
    preview: bool,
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

    /// How many milliseconds may lie between the two clicks of a double-click.
    pub fn double_click(&self) -> u32 {
        self.clicks.double_click.clamp(100, 2000)
    }

    /// Whether this shortcut locks the session.
    pub fn locks(&self, shortcut: &str) -> bool {
        self.locks.contains(shortcut)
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

    /// To every connection of this process.
    pub(super) fn send_to(&mut self, pid: u32, line: &ToProgram) {
        let Some(server) = &mut self.server else {
            return;
        };
        for (id, program) in &self.programs {
            if program.pid == pid {
                server.send(*id, line);
            }
        }
    }

    fn is_session(&self, id: ProgramId) -> bool {
        self.programs
            .get(&id)
            .is_some_and(|program| program.pid == self.session)
    }

    /// Never use the name in Hello as proof. The peer credentials came from the
    /// socket. Compare the running file itself, including through the build's links.
    fn is_portal(&self, id: ProgramId) -> bool {
        use std::os::unix::fs::MetadataExt;
        let program = &self.programs[&id];
        if program.app != "portal" {
            return false;
        }
        // In a headless test the compositor and portal share one process. Only
        // the embedding test harness can designate itself as the session.
        if program.pid == std::process::id() && self.is_session(id) {
            return true;
        }
        let Ok(peer) = std::fs::metadata(format!("/proc/{}/exe", program.pid)) else {
            return false;
        };
        let installed = PathBuf::from("/run/current-system/sw/bin/doma-portal");
        let beside = doma_beside::program()
            .ok()
            .map(|own| own.with_file_name("doma-portal"));
        beside.into_iter().chain([installed]).any(|path| {
            std::fs::metadata(path)
                .is_ok_and(|file| (file.dev(), file.ino()) == (peer.dev(), peer.ino()))
        })
    }

    pub(super) fn is_watched(&self, topic: Topic) -> bool {
        self.programs
            .values()
            .any(|program| program.watches.contains(&topic))
    }

    fn has_taskbar(&self) -> bool {
        let mut programs = self.programs.values();
        programs
            .any(|program| program.app == "taskbar" && program.watches.contains(&Topic::Windows))
    }

    /// Sends a line to everybody who watches this.
    pub(super) fn tell(&mut self, topic: Topic, line: &ToProgram) {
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
            What::LockScreen => ToProgram::Counts { request },
            What::Clipboard { by_hand, .. } => ToProgram::WantsClipboard {
                request,
                by_hand: *by_hand,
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

    /// Asks the lock screen, which is this process, for a sign of life. Returns whether it can answer at all.
    pub fn ask_lock_screen(&mut self, pid: u32) -> bool {
        let is_it = |program: &Program| program.pid == pid && program.app == "lock";
        let found = self.programs.iter().find(|(_, program)| is_it(program));
        let found = found.map(|(id, _)| *id);
        self.ask(Vec::from_iter(found), String::new(), What::LockScreen)
    }

    /// Asks the room of an app whether it may read what others have copied. Returns whether there is one.
    pub fn ask_for_clipboard(&mut self, app: &str, by_hand: bool) -> bool {
        let guards = |program: &Program| program.guards.as_deref() == Some(app);
        // Several, if the app runs more than once. Any of them knows.
        let found = self.programs.iter().filter(|(_, program)| guards(program));
        let found: Vec<_> = found.map(|(id, _)| *id).collect();
        let app = app.to_owned();
        self.ask(found, String::new(), What::Clipboard { app, by_hand })
    }

    /// Nobody could answer.
    fn give_up(&mut self, what: What) {
        match what {
            // An app that describes nothing has no commands, and that is an answer.
            What::Commands { by, request } => self.answer(by, request, Ok(Commands::default())),
            What::Run(command) => tracing::warn!("Nobody knows the command \"{command}\"."),
            What::Clipboard { app, .. } => self.clipboard.push((app, false)),
            // It is gone, and that is noticed elsewhere.
            What::LockScreen => {}
        }
    }

    /// The answer to one of our questions. Gives it back if it was none.
    fn answered(&mut self, by: ProgramId, done: Done) -> Option<Done> {
        let Some(Asked { what, window, rest }) = self.asked.remove(&(by, done.request)) else {
            return Some(done);
        };
        if matches!(what, What::LockScreen) {
            self.lock_screen_lives = true;
            return None;
        }
        match (done.into_result(), what) {
            (result, What::Clipboard { app, .. }) => self.clipboard.push((app, result.is_ok())),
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
            (_, What::LockScreen) => {}
        }
        None
    }

    fn forget(&mut self, id: ProgramId) {
        self.programs.remove(&id);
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
        if !matches!(doma_launch_proof::peer(stream.as_fd()), Ok(None)) {
            return;
        }
        let root =
            rustix::net::sockopt::socket_peercred(&stream).is_ok_and(|peer| peer.uid.is_root());
        let lines = &mut state.desktop.lines;
        if let Some(server) = lines.server() {
            match server.add(stream) {
                Ok(id) if root => {
                    lines.launchers.insert(id);
                }
                Ok(_) => {}
                Err(error) => tracing::warn!("A program can't talk to the desktop: {error}"),
            }
        }
    })?;
    Ok(())
}

/// Reading and sending.
impl State {
    /// Whether the taskbar is there, which knows the apps.
    pub(crate) fn has_taskbar(&self) -> bool {
        self.desktop.lines.has_taskbar()
    }

    pub(crate) fn tell_pin_app(&mut self, window: WindowId, pinned: bool) {
        self.desktop.lines.tell(
            Topic::Windows,
            &ToProgram::PinApp {
                id: window.0,
                pinned,
            },
        );
    }

    pub(crate) fn tell_app_properties(&mut self, window: WindowId, explorer: bool) {
        let line = ToProgram::AppProperties {
            id: window.0,
            process: self.process_of(window),
            explorer,
        };
        self.desktop.lines.tell(Topic::Windows, &line);
    }

    /// Which process a window comes from, for whoever wants to know its program. An app in a room has none: its ID is certain, and what
    /// its process runs has a path that only the room knows.
    fn process_of(&self, window: WindowId) -> Option<u32> {
        let client = self.windows.toplevel(window)?.wl_surface().client()?;
        if clients::room(&client).is_some() {
            return None;
        }
        clients::living(&client)?.try_into().ok()
    }

    pub(crate) fn stop_sharing(&mut self, id: ProgramId) {
        self.desktop.lines.send(id, &ToProgram::StopSharing);
    }

    /// Everything that has arrived.
    pub(super) fn read_lines(&mut self) {
        let Some(server) = self.desktop.lines.server() else {
            return;
        };
        for event in server.dispatch() {
            match event {
                ServerEvent::Line(id, line) => self.hear(id, line),
                ServerEvent::Gone(id) => {
                    self.desktop.lines.launchers.remove(&id);
                    if self.desktop.sharing.remove(&id).is_some() {
                        self.redraw_all();
                    }
                    if self.desktop.lines.programs.contains_key(&id) {
                        crate::screen::program_went(self, id);
                        self.desktop.lines.forget(id);
                        self.tell_clipboard();
                        self.desktop.lines.news = true;
                    }
                }
            }
        }
    }

    /// Passes on what rooms have decided.
    fn tell_clipboard(&mut self) {
        for (app, yes) in std::mem::take(&mut self.desktop.lines.clipboard) {
            self.clipboard_answered(&app, yes);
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
            ToCompositor::Sharing { app, sources } => {
                if lines.is_portal(id) {
                    self.desktop
                        .sharing
                        .insert(id, crate::sharing::Session { app, sources });
                    self.redraw_all();
                }
            }
            ToCompositor::Look { request } => {
                let done = self.expect_proof(id);
                self.desktop.lines.answer(id, request, done);
            }
            ToCompositor::Proven { request, .. } => {
                let done = self.has_proven(id);
                self.desktop.lines.answer(id, request, done);
            }
            ToCompositor::GuardClipboard { app } => {
                if (!app.contains('/') || lines.launchers.contains(&id))
                    && let Some(program) = lines.programs.get_mut(&id)
                {
                    program.guards = Some(app);
                }
            }
            ToCompositor::Front { request } => {
                let front = self.front();
                self.desktop.lines.answer(id, request, Ok(front));
            }
            ToCompositor::Tree { window, root } => crate::screen::tree(self, id, window, root),
            ToCompositor::Done(done) => {
                if let Some(done) = lines.answered(id, done) {
                    crate::screen::done(self, id, done);
                }
                self.tell_clipboard();
                if std::mem::take(&mut self.desktop.lines.lock_screen_lives) {
                    self.lock_screen_lives();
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
            ToCompositor::Runs { window, pid } => {
                let own = lines.programs[&id].pid;
                self.runs(own, window, pid);
            }
            ToCompositor::AskForAnswer { id } => self.ask_for_answer(WindowId(id)),
            ToCompositor::WindowMenu {
                id,
                pinned,
                properties,
                explorer,
            } => {
                let offers = Offers {
                    pinned,
                    explorer,
                    properties,
                };
                self.leave_taskbar();
                let at = self.seat.pointer_location();
                self.window_menu_at(WindowId(id), at, offers);
            }
            ToCompositor::ToggleDesktop => {
                self.focused_layer = None;
                self.toggle_desktop();
                self.layout_changed();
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
                // It clicks on anything in any window, such as **Activate**. So it has to come from Search, where somebody has chosen it.
                let pid = i32::try_from(lines.programs[&id].pid).unwrap_or_default();
                if !doma_who::is_fellow_part(pid, Some("doma-search")) {
                    tracing::warn!(
                        "Another program than Search wanted to choose \"{command}\" in a window."
                    );
                    return;
                }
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
            ToCompositor::Project { show, seconds } => {
                let done = match seconds {
                    Some(seconds) => self.try_projection(show, Duration::from_secs(seconds.into())),
                    None => self.project(show),
                };
                if let Err(error) = done {
                    tracing::warn!("The displays stay as they are: {error}");
                }
            }
            ToCompositor::SetDisplays {
                request,
                displays,
                projection,
            } => {
                let main = displays.iter().find(|d| d.main).map(|d| d.name.clone());
                let before = std::mem::replace(&mut self.displays.main, main);
                let (on, off) = super::displays::split(displays);
                let done = self.prefer_displays(on, off, projection);
                if done.is_err() {
                    self.displays.main = before;
                } else if before != self.displays.main {
                    self.tell_displays();
                    if self.is_covered() {
                        self.update_keyboard_focus(smithay::utils::SERIAL_COUNTER.next_serial());
                    }
                }
                self.answer_displays(id, request, done);
            }
            ToCompositor::NightLight { warmth } => {
                if !self.set_warmth(warmth) {
                    tracing::debug!("Not every display can show the night light.");
                }
            }
            ToCompositor::SetKeyboard {
                layouts,
                variants,
                keys,
            } => {
                let keyboard = Keyboard::of(layouts, variants, keys);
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
            ToCompositor::Touchpad { on } => {
                let on = self
                    .backend
                    .as_mut()
                    .and_then(|backend| backend.set_touchpad(on));
                if let Some(on) = on {
                    self.desktop
                        .lines
                        .tell(Topic::Shortcuts, &ToProgram::Touchpad { on });
                }
            }
            ToCompositor::SetPointing(pointing) => {
                self.set_devices(&pointing);
                self.cursor.set_size(pointing.pointer_size.clamp(8, 256));
                self.rings.on = pointing.ctrl_shows_pointer;
                let lines = &mut self.desktop.lines;
                if lines.clicks != pointing.clicks {
                    lines.clicks = pointing.clicks;
                    lines.tell(Topic::Clicks, &ToProgram::Clicks(pointing.clicks));
                }
            }
            ToCompositor::SetShortcuts { list } => {
                let locks = list.iter().filter(|shortcut| shortcut.locks);
                lines.locks = locks.map(|shortcut| shortcut.id.clone()).collect();
                let always = list.iter().filter(|shortcut| shortcut.always);
                lines.always = always.map(|shortcut| shortcut.keys.clone()).collect();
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
            ToCompositor::Preview { request } => {
                self.preview_picture();
                self.desktop.lines.answer(id, request, Ok(()));
            }
            ToCompositor::LockScreen { pid } => self.name_lock_screen(pid),
            ToCompositor::Away {
                picture,
                password,
                displays_off,
                sleep,
                after_sleep,
            } => {
                self.lock_after_sleep(after_sleep);
                let time = |seconds: Option<u32>| Some(Duration::from_secs(seconds?.into()));
                self.set_away_times(Times {
                    picture: time(picture),
                    password: time(password),
                    displays_off: time(displays_off),
                    sleep: time(sleep),
                });
            }
            ToCompositor::KeepAwake { displays, sleep } => self.keep_awake(Held {
                everything: displays,
                sleep,
            }),
            ToCompositor::LockPicture { shows } => {
                let pid = self
                    .desktop
                    .lines
                    .server
                    .as_ref()
                    .and_then(|server| server.pid(id));
                self.lock_screen_shows(pid, shows);
            }
            ToCompositor::Stay => self.keep_pictures(),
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
            guards: None,
            looks: None,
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

    /// Looks at a program that says it is the portal. Then the number that it gets is known to nobody but what it is now.
    fn expect_proof(&mut self, id: ProgramId) -> Result<Proof, Refusal> {
        let no = |why: &str| Refusal::new(code::DENIED, why);
        let lines = &mut self.desktop.lines;
        let stranger = || {
            no(
                "Only Doma's own portal may see the screen, if systemd has started it as its service.",
            )
        };
        let (Some(program), Some(server)) = (lines.programs.get_mut(&id), &mut lines.server) else {
            return Err(stranger());
        };
        let pid = i32::try_from(program.pid).unwrap_or_default();
        // First, so that it can't be about another one with the same number.
        program.looks = clients::started(pid);
        if program.looks.is_none() || (self.sight)(pid) == Sight::Nothing {
            program.looks = None;
            tracing::warn!(
                pid,
                "\"{}\" wants to see the screen and isn't the portal.",
                program.app
            );
            return Err(stranger());
        }
        let number = server
            .expect_proof(id)
            .map_err(|error| no(&error.to_string()))?;
        Ok(Proof { number })
    }

    /// Lets in the connection that came with the number.
    fn has_proven(&mut self, id: ProgramId) -> Result<(), Refusal> {
        let no = |why: &str| Refusal::new(code::DENIED, why);
        let lines = &mut self.desktop.lines;
        let own = lines.server.as_mut().and_then(|server| server.proven(id));
        let program = lines.programs.get_mut(&id);
        let looks = program.and_then(|program| Some((program.pid, program.looks.take()?)));
        let (Some(own), Some((pid, start))) = (own, looks) else {
            tracing::warn!(
                "Another process than the portal wanted to see the screen in its place."
            );
            return Err(no("This wasn't sent by the portal that has asked."));
        };
        if i32::try_from(pid).ok().and_then(clients::started) != Some(start) {
            return Err(no("The portal that has asked is gone."));
        }
        let client = self.add_proven(own);
        client
            .map(drop)
            .ok_or_else(|| no("The connection can't be used."))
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
                Topic::Lock => Some(ToProgram::Lock {
                    state: self.desktop.lock.state,
                }),
                Topic::Away => Some(self.describe_nobody()),
                Topic::Displays => Some(self.describe_displays()),
                Topic::Seen => Some(self.first_sights()),
                Topic::Shortcuts | Topic::Lid | Topic::FullScreen
                    if !self.desktop.lines.is_session(id) =>
                {
                    continue;
                }
                Topic::FullScreen => {
                    let on = self.is_full_screen();
                    self.desktop.lines.full_screen = on;
                    Some(ToProgram::FullScreen { on })
                }
                Topic::Lid => Some(self.describe_lid()),
                Topic::Keyboard => Some(self.describe_layouts()),
                Topic::Super => {
                    // Right after sign-in, a tap is quicker than the taskbar.
                    let tapped = self.desktop.lines.tapped.take();
                    tapped
                        .filter(|at| at.elapsed() < STILL_WANTED && !self.is_covered())
                        .map(|_| ToProgram::Super)
                }
                Topic::Shortcuts => None,
                Topic::Clicks => Some(ToProgram::Clicks(self.desktop.lines.clicks)),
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

    /// Tells those who watch windows what is different. Part of the end of every turn.
    pub(super) fn tell_news(&mut self) {
        // Where a window is matters once it is let go. Until then, every step of it would wake up the taskbar and Search.
        if self.windows.wm.dragging().is_none() {
            self.tell_differences();
        }
    }

    fn tell_differences(&mut self) {
        if !std::mem::take(&mut self.desktop.lines.news) {
            return;
        }
        let on = self.is_full_screen();
        if std::mem::replace(&mut self.desktop.lines.full_screen, on) != on {
            let line = ToProgram::FullScreen { on };
            self.desktop.lines.tell(Topic::FullScreen, &line);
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
    }

    pub(super) fn news(&mut self) {
        self.desktop.lines.news = true;
        self.sights_may_differ();
    }

    /// Somebody wants to close a window whose app doesn't answer. The taskbar asks whether to end it.
    pub(super) fn tell_wants_end(&mut self, id: WindowId) {
        self.desktop
            .lines
            .tell(Topic::Windows, &ToProgram::WantsEnd { id: id.0 });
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
        // The main menu would open in the dark behind the question.
        if self.is_asking() {
            return;
        }
        let lines = &self.desktop.lines;
        if !lines.is_watched(Topic::Super) {
            // The next tap would close it again.
            let tapped = &mut self.desktop.lines.tapped;
            *tapped = tapped.is_none().then(Instant::now);
            return;
        }
        // The taskbar opens the main menu, and only a program that has the keyboard may open one that takes keys.
        let taskbar = lines
            .programs
            .values()
            .any(|program| program.app == "taskbar" && program.watches.contains(&Topic::Super))
            .then(|| self.taskbar())
            .flatten();
        let is_open = taskbar.is_some() && self.is_taskbar_menu_open();
        self.dismiss_popups();
        if is_open {
            // The tap was for closing it.
            return self.menu_is_ready();
        }
        if taskbar.is_some() {
            self.focused_layer = taskbar;
            self.update_keyboard_focus(SERIAL_COUNTER.next_serial());
        }
        self.desktop.lines.tell(Topic::Super, &ToProgram::Super);
    }

    /// Whether a menu of the taskbar has the keyboard.
    pub(crate) fn is_taskbar_menu_open(&self) -> bool {
        let grab = self.popup_grab.as_ref();
        let menu = grab.and_then(|grab| grab.current_grab());
        menu.zip(self.taskbar())
            .is_some_and(|(menu, taskbar)| menu.id().same_client_as(&taskbar.id()))
    }

    /// Whether these keys are for the session even if a lock screen is there, which would ask what to do.
    pub(crate) fn counts_always(&self, keys: &str) -> bool {
        self.desktop.lines.always.contains(keys)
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

/// Windows, for the taskbar and Search.
impl State {
    /// Whether somebody looks at a film, or at anything else that covers a whole display.
    fn is_full_screen(&self) -> bool {
        let mut windows = self.windows.wm.windows();
        windows.any(|info| info.visible && info.fullscreen)
    }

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
            shadow: self.windows.shadow(info.id),
            title_bar: rect(info.title_bar),
            active: info.active,
            visible: info.visible,
            pid: info.pid,
            has_tree: info.key.is_some()
                && programs
                    .values()
                    .any(|program| info.pid == Some(program.pid)),
            parent: info.parent.map(|parent| parent.0),
            minimized: info.minimized,
            maximized: info.maximized,
            attention: info.attention,
            silent: info.silent,
            icon: self.windows.icon_name(info.id),
            display: None,
        }
    }

    fn act_on(&mut self, id: WindowId, action: WindowAction) {
        // Usually the taskbar or Search has the keyboard right now, because it was clicked.
        match action {
            WindowAction::Activate | WindowAction::Maximize | WindowAction::Restore => {
                self.focused_layer = None;
                self.layout_changed();
            }
            _ => self.leave_taskbar(),
        }
        match action {
            WindowAction::Activate => self.activate_window(id),
            WindowAction::Close => self.close_window(id),
            WindowAction::Minimize => self.minimize_window(id),
            WindowAction::Maximize => self.maximize_window(id),
            WindowAction::Restore => self.restore_window(id),
            WindowAction::OtherDisplay => self.send_window_on(id),
            WindowAction::Unknown => {}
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
        let preview = style == "preview";
        let label = label.unwrap_or_default();
        lines
            .frames
            .retain(|wish| (wish.pid, &wish.window) != (pid, &window));
        let wish = FrameWish {
            by,
            pid,
            window,
            preview,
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
            self.set_window_preview(id, wish.preview);
            self.set_window_label(id, &wish.label);
        }
        if wish.preview || !wish.label.is_empty() {
            self.desktop.lines.frames.push(wish);
        }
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
        if let Some((preview, label)) = wish.map(|wish| (wish.preview, wish.label.clone())) {
            self.set_window_preview(id, preview);
            self.set_window_label(id, &label);
        }
    }
}

/// Keyboard and displays.
impl State {
    /// The one with this number among the layouts that are set. Also for the lock screen, so it works while covered.
    pub(super) fn set_layout(&mut self, layout: u32) {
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
        self.tell_layouts();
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
