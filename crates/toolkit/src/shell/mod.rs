//! Shows the windows of an app on Wayland.
//!
//! One thread waits for the compositor, for messages from slow work and for alarms, all at once and without a limit.
//! After each time it wakes up, [`Shell::settle`] does whatever has to be done, and goes back to sleep.

mod buffers;
mod clipboard;
mod desktop;
mod drag;
mod handlers;
mod input;
mod next;
mod once;
mod sound;
mod surfaces;
mod writing;

use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use calloop::{
    EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
    generic::Generic,
    ping::make_ping,
    timer::{TimeoutAction, Timer},
};
use calloop_wayland_source::WaylandSource;
use doma_look::LookPlace;
use serde_json::Value;
use smithay_client_toolkit::{
    activation::ActivationState,
    compositor::CompositorState,
    data_device_manager::DataDeviceManagerState,
    output::OutputState,
    primary_selection::PrimarySelectionManagerState,
    registry::RegistryState,
    seat::SeatState,
    session_lock::{SessionLock, SessionLockState},
    shell::{wlr_layer::LayerShell, xdg::XdgShell},
    shm::Shm,
};
use wayland_client::{
    Connection, EventQueue, QueueHandle,
    globals::{GlobalList, registry_queue_init},
};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
        pointer_gestures::zv1::client::zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
        viewporter::client::wp_viewporter::WpViewporter,
    },
    xdg::{
        dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1,
        foreign::zv2::client::{
            zxdg_exporter_v2::ZxdgExporterV2, zxdg_importer_v2::ZxdgImporterV2,
        },
        system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1,
        toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1,
        toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
    },
};

use crate::{
    app::{App, AppInfo, Cx, Start, runtime},
    event::KeyPress,
    host::{Clock, Host, Request, WinId},
    paint::Painter,
};

pub use once::{run_once, run_once_with};
use surfaces::Shown;

/// Why an app can't start or go on.
#[derive(Debug, thiserror::Error)]
enum Problem {
    #[error(transparent)]
    Desktop(#[from] doma_desktop::ConnectError),
    #[error("There is no Wayland desktop to show windows on: {0}")]
    Connect(#[from] wayland_client::ConnectError),
    #[error("This desktop doesn't belong to the session, so it could click by itself.")]
    Stranger,
    #[error("The desktop lacks something every window needs: {0}")]
    Global(String),
    #[error("{0}")]
    Font(#[from] crate::text::MissingFont),
    #[error("The system has no room for an event loop: {0}")]
    Loop(String),
}

impl Problem {
    fn code(&self) -> ExitCode {
        match self {
            // As for `doma screen` and all other commands of Doma.
            Problem::Desktop(_) | Problem::Connect(_) | Problem::Stranger => ExitCode::from(9),
            _ => ExitCode::FAILURE,
        }
    }
}

/// Runs an app until it quits or has no window left. This is all that `main` has to do.
///
/// ```no_run
/// # use doma_toolkit::*;
/// # struct Notes;
/// # impl App for Notes {
/// #     type Msg = ();
/// #     fn windows(&self) -> Vec<WindowSpec> { vec![] }
/// #     fn view(&self, _: &str, _: &ViewCx) -> View { View::new() }
/// #     fn event(&mut self, _: Event, _: &mut Cx<()>) {}
/// # }
/// fn main() -> std::process::ExitCode {
///     let info = AppInfo { id: "notes", name: "Notes" };
///     doma_toolkit::run(info, |start, cx| Notes)
/// }
/// ```
pub fn run<A: App>(info: AppInfo, make: impl FnOnce(Start, &mut Cx<A::Msg>) -> A) -> ExitCode {
    doma_log::start(doma_log::APPS);
    run_with(info, make, |_| Ok(()))
}

static ONLY_IN_THE_SESSION: AtomicBool = AtomicBool::new(false);

/// For a program in which a click gives something away that is secret. Call this before [`run`].
///
/// Every program of the owner could put a desktop of its own in the place of the real one, and click there by itself. So this one ends
/// unless a real part of Doma is at the other end. No debugger gets into it either.
///
/// Where the program itself isn't a part of an installed system, as on a virtual screen, there is nothing to compare with.
pub fn only_in_the_session() {
    only_on_the_real_desktop();
    let hidden = rustix::process::DumpableBehavior::NotDumpable;
    if let Err(error) = rustix::process::set_dumpable_behavior(hidden) {
        tracing::warn!("Other programs can look into this one: {error}");
    }
}

/// The same for a program that only knows names which nobody else may hear, such as Search. The rest of the desktop still sees which program it
/// is: the compositor takes a choice in a window only from the real Search.
pub fn only_on_the_real_desktop() {
    ONLY_IN_THE_SESSION.store(true, Ordering::Relaxed);
    leaves_no_copy();
}

/// For a program with something secret in it: from now on, a crash leaves no copy of its memory. Every program of the owner could make it crash, and read
/// what systemd keeps of it.
pub fn leaves_no_copy() {
    use rustix::process::{Resource, Rlimit};
    // With 0, systemd would hear of it all the same.
    let quietly = Rlimit {
        current: Some(1),
        maximum: Some(1),
    };
    if let Err(error) = rustix::process::setrlimit(Resource::Core, quietly) {
        tracing::warn!("A crash would leave a copy of this program: {error}");
    }
}

/// Who is at the other end. For a socket that waits, the kernel names the one who has made it.
fn peer(socket: std::os::fd::BorrowedFd<'_>) -> Option<i32> {
    let peer = rustix::net::sockopt::socket_peercred(socket).ok()?;
    Some(peer.pid.as_raw_nonzero().get())
}

/// With something else that the loop listens to.
fn run_with<A: App>(
    info: AppInfo,
    make: impl FnOnce(Start, &mut Cx<A::Msg>) -> A,
    listen: impl FnOnce(&LoopHandle<'static, Shell>) -> Result<(), String>,
) -> ExitCode {
    match start(info, make) {
        Ok((mut events, mut shell)) => {
            if let Err(error) = listen(&shell.events) {
                tracing::warn!("Nobody can ask this app to open something: {error}");
            }
            loop {
                shell.settle();
                if shell.exit.is_none() && !shell.is_gone {
                    let run = events.run(None, &mut shell, Shell::settle);
                    if let Err(error) = run {
                        // The compositor is gone. The session manager starts the app again once there is another one.
                        tracing::info!("The desktop is gone: {error}");
                        let _ = shell.save_now();
                        shell.is_gone = true;
                    }
                }
                if !shell.is_gone || shell.exit.is_some() {
                    break;
                }
                if !shell.host.outlives_desktop() || !next::is_there() {
                    // Also for the lock screen: the next compositor starts covered, and the session manager starts
                    // the next lock screen.
                    shell.exit.get_or_insert(0);
                    break;
                }
                match shell.go_on(info.id) {
                    Ok(next) => shell = next,
                    Err(problem) => {
                        tracing::error!("{problem}");
                        return problem.code();
                    }
                }
            }
            shell.end()
        }
        Err(problem) => {
            tracing::error!("{problem}");
            problem.code()
        }
    }
}

/// What only happens once an event was handled and nothing is locked any more.
pub(crate) struct Shell {
    conn: Connection,
    qh: QueueHandle<Shell>,
    events: LoopHandle<'static, Shell>,
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    xdg: XdgShell,
    shm: Shm,
    layers: Option<LayerShell>,
    locks: SessionLockState,
    lock: Option<SessionLock>,
    copying: Option<DataDeviceManagerState>,
    marking: Option<PrimarySelectionManagerState>,
    activation: Option<ActivationState>,
    viewporter: Option<WpViewporter>,
    fractions: Option<WpFractionalScaleManagerV1>,
    tags: Option<XdgToplevelTagManagerV1>,
    icons: Option<XdgToplevelIconManagerV1>,
    dialogs: Option<XdgWmDialogV1>,
    exporter: Option<ZxdgExporterV2>,
    importer: Option<ZxdgImporterV2>,
    inhibit: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    gestures: Option<ZwpPointerGesturesV1>,
    awake: Option<ZwpIdleInhibitManagerV1>,
    bell: Option<XdgSystemBellV1>,

    host: Host,
    shown: Vec<Shown>,
    seat: Option<input::Seat>,
    /// Keys that repeat. They arrive while a lock is held, so they wait here.
    repeated: Vec<KeyPress>,
    /// The window that the keyboard is on, or whose menu it is on.
    keyboard_on: Option<WinId>,
    /// Alt went down, and nothing else has happened since.
    alt_alone: bool,
    /// The number of the last click or key, needed to open menus and to copy.
    serial: Option<u32>,
    /// Whether a person caused what is being handled right now.
    by_person: bool,
    clipboard: clipboard::Clipboard,
    dragging: drag::Dragging,
    method: writing::Method,
    desktop: Option<desktop::Desktop>,
    alarm: Option<(Instant, RegistrationToken)>,
    /// Lets the first window come to the front, from whoever started this program.
    start_token: Option<String>,
    state_file: Option<PathBuf>,
    /// Ends the loop.
    stop: LoopSignal,
    /// What listens to the desktop, for as long as that is there.
    links: Vec<RegistrationToken>,
    /// The desktop has ended, and this program goes on with the next one.
    is_gone: bool,
    /// What the program ends with, once it is over.
    exit: Option<u8>,
}

fn start<A: App>(
    info: AppInfo,
    make: impl FnOnce(Start, &mut Cx<A::Msg>) -> A,
) -> Result<(EventLoop<'static, Shell>, Shell), Problem> {
    let events: EventLoop<Shell> =
        EventLoop::try_new().map_err(|error| Problem::Loop(error.to_string()))?;
    let handle = events.handle();
    if let Err(error) = end_on_signals(&handle) {
        tracing::warn!("This program can't save when it is told to stop: {error}");
    }
    let failed = |error: &dyn std::fmt::Display| Problem::Loop(error.to_string());
    let link = Link::new(info.id)?;
    let place = LookPlace::find();
    let state_file = state_file(info.id);
    let saved = state_file.as_deref().map(read_state).unwrap_or_default();
    let host = Host::new(
        info,
        place.clone(),
        Painter::new(),
        Clock::of(|name| std::env::var(name).ok()),
        Vec::new(),
        saved,
        std::env::args().skip(1).collect(),
        crate::preferences::Preferences::start(A::PREFERENCES),
        make,
    )?;
    let (ping, pings) = make_ping().map_err(|error| failed(&error))?;
    host.set_waker(Arc::new(move || ping.ping()));
    // The message itself is in the app's mailbox. This only wakes the loop.
    handle
        .insert_source(pings, |(), (), _| {})
        .map_err(|error| failed(&error))?;
    match place.watch() {
        Ok(Some(watch)) => {
            let source = Generic::new(watch, Interest::READ, Mode::Level);
            handle
                .insert_source(source, |_, watch, shell: &mut Shell| {
                    if watch.changed()
                        && let Err(problem) = shell.host.reload_look()
                    {
                        tracing::error!("The look stays as it was. {problem}");
                    }
                    Ok(PostAction::Continue)
                })
                .map_err(|error| failed(&error))?;
        }
        Ok(None) => {}
        Err(error) => tracing::warn!("Changes of the look won't show by themselves: {error}"),
    }
    let shell = show_on(link, host, state_file, handle, events.get_signal())?;
    Ok((events, shell))
}

/// A connection to the desktop that nothing was done with yet.
struct Link {
    client: Option<doma_desktop::Client>,
    conn: Connection,
    globals: GlobalList,
    queue: EventQueue<Shell>,
}

impl Link {
    fn new(app: &str) -> Result<Link, Problem> {
        let client = doma_desktop::Client::connect(app, env!("CARGO_PKG_VERSION"))?;
        let conn = connect()?;
        if ONLY_IN_THE_SESSION.load(Ordering::Relaxed) {
            let lines = client.as_ref().map(|client| client.peer());
            let pictures = peer(conn.backend().poll_fd());
            let mut both = lines.into_iter().chain([pictures]);
            if !both.all(|pid| pid.is_some_and(|pid| doma_who::is_fellow_part(pid, None))) {
                return Err(Problem::Stranger);
            }
        }
        let (globals, queue) =
            registry_queue_init(&conn).map_err(|error| Problem::Global(error.to_string()))?;
        Ok(Link {
            client,
            conn,
            globals,
            queue,
        })
    }
}

/// Shows an interface on the desktop, and hears from there what happens to it.
fn show_on(
    link: Link,
    host: Host,
    state_file: Option<PathBuf>,
    handle: LoopHandle<'static, Shell>,
    stop: LoopSignal,
) -> Result<Shell, Problem> {
    let Link {
        client,
        conn,
        globals,
        mut queue,
    } = link;
    let qh: QueueHandle<Shell> = queue.handle();
    let lacks = |error: wayland_client::globals::BindError| Problem::Global(error.to_string());
    let failed = |error: &dyn std::fmt::Display| Problem::Loop(error.to_string());
    let mut shell = Shell {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(lacks)?,
        xdg: XdgShell::bind(&globals, &qh).map_err(lacks)?,
        shm: Shm::bind(&globals, &qh).map_err(lacks)?,
        layers: LayerShell::bind(&globals, &qh).ok(),
        locks: SessionLockState::new(&globals, &qh),
        lock: None,
        copying: DataDeviceManagerState::bind(&globals, &qh).ok(),
        marking: PrimarySelectionManagerState::bind(&globals, &qh).ok(),
        activation: ActivationState::bind(&globals, &qh).ok(),
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        fractions: globals.bind(&qh, 1..=1, ()).ok(),
        tags: globals.bind(&qh, 1..=1, ()).ok(),
        icons: globals.bind(&qh, 1..=1, ()).ok(),
        dialogs: globals.bind(&qh, 1..=1, ()).ok(),
        exporter: globals.bind(&qh, 1..=1, ()).ok(),
        importer: globals.bind(&qh, 1..=1, ()).ok(),
        inhibit: globals.bind(&qh, 1..=1, ()).ok(),
        // Older ones don't know of fingers that rest.
        gestures: globals.bind(&qh, 3..=3, ()).ok(),
        awake: globals.bind(&qh, 1..=1, ()).ok(),
        bell: globals.bind(&qh, 1..=1, ()).ok(),
        host,
        shown: Vec::new(),
        seat: None,
        repeated: Vec::new(),
        keyboard_on: None,
        alt_alone: false,
        serial: None,
        by_person: false,
        clipboard: clipboard::Clipboard::default(),
        dragging: drag::Dragging::default(),
        method: writing::Method::bind(&globals, &qh),
        desktop: None,
        alarm: None,
        start_token: std::env::var("XDG_ACTIVATION_TOKEN")
            .ok()
            .filter(|token| !token.is_empty()),
        state_file,
        stop,
        links: Vec::new(),
        is_gone: false,
        exit: None,
        conn: conn.clone(),
        qh,
        events: handle.clone(),
    };

    // Everything that can wake the app up.
    shell
        .clipboard
        .listen(&handle)
        .map_err(|error| failed(&error))?;
    if let Some(client) = client {
        let (desktop, link) =
            desktop::Desktop::new(client, &handle).map_err(|error| failed(&error))?;
        shell.desktop = Some(desktop);
        shell.links.push(link);
    }
    // The displays and seats that are there already.
    for _ in 0..2 {
        queue
            .roundtrip(&mut shell)
            .map_err(|error| Problem::Global(error.to_string()))?;
    }
    let wayland = WaylandSource::new(conn, queue)
        .insert(handle)
        .map_err(|error| failed(&error))?;
    shell.links.push(wayland);
    shell.read_displays();
    Ok(shell)
}

/// Saves and ends when the session manager or a terminal says so.
///
/// Threads that hold the signals back would do without this one, but only if none of them is older. An app may have
/// started some before it got here, and the signal would end it without a word.
fn end_on_signals(events: &LoopHandle<'static, Shell>) -> Result<(), String> {
    use tokio::signal::unix::{SignalKind, signal};
    let said = |error: &dyn std::fmt::Display| error.to_string();
    let (stop, stopped) = make_ping().map_err(|error| said(&error))?;
    let (mut term, mut int) = {
        let _inside = runtime().enter();
        let listen = |kind| signal(kind).map_err(|error| said(&error));
        (
            listen(SignalKind::terminate())?,
            listen(SignalKind::interrupt())?,
        )
    };
    runtime().spawn(async move {
        loop {
            tokio::select! {
                _ = term.recv() => {}
                _ = int.recv() => {}
            }
            stop.ping();
            next::give_up();
        }
    });
    events
        .insert_source(stopped, |(), (), shell: &mut Shell| {
            let _ = shell.save_now();
            shell.exit.get_or_insert(0);
        })
        .map_err(|error| said(&error))?;
    Ok(())
}

impl Shell {
    /// Does everything that can be done now. Called after every time the loop woke up.
    fn settle(&mut self) {
        self.host.counts.wakeups += 1;
        for press in std::mem::take(&mut self.repeated) {
            self.press(&press);
        }
        self.follow_keyboard();
        // What the app does can open windows, and what windows do can change the app.
        for _ in 0..8 {
            self.host.settle();
            let requests = self.host.take_requests();
            if requests.is_empty() {
                break;
            }
            for request in requests {
                self.fulfill(request);
            }
        }
        if self
            .clipboard
            .private
            .as_ref()
            .is_some_and(|text| text.expired())
        {
            self.forget_private();
        }
        self.follow_lock();
        let ids: Vec<WinId> = self.shown.iter().map(|shown| shown.id).collect();
        let mut painted = false;
        for id in ids {
            painted |= self.show(id);
        }
        if painted {
            self.host.tidy();
        }
        self.answer_desktop();
        self.by_person = false;
        self.set_alarm();
        // Whoever types the secret before the desktop has said that it is locked still gets in: the unlocking follows
        // once it has.
        let unlocks = self.exit == Some(0) && self.lock.is_some() && !self.host.wants_lock();
        if (self.exit.is_some() || self.is_gone) && !unlocks {
            self.stop.stop();
            self.stop.wakeup();
        }
        if let Err(error) = self.conn.flush() {
            tracing::debug!("the desktop doesn't listen: {error}");
        }
    }

    fn fulfill(&mut self, request: Request) {
        match request {
            Request::Open(id) => self.open(id),
            Request::Close(id) => self.close(id),
            Request::Changed(id) => self.changed(id),
            Request::Resize(id) => self.resize(id),
            Request::Cursor(id, cursor) => self.set_cursor(id, cursor),
            Request::Copy(carried) => self.copy(carried, None),
            Request::CopyPrivate(text) => self.copy(
                crate::Carried::text("").also("x-kde-passwordManagerHint", "secret"),
                Some(text),
            ),
            Request::ForgetPrivate => self.forget_private(),
            Request::OfferMarked(text) => self.offer_marked(text),
            Request::Ring(id) => {
                if let (Some(bell), Some(at)) = (&self.bell, self.shown(id)) {
                    bell.ring(Some(&self.shown[at].surface));
                }
            }
            Request::MoveWindow(id) => self.move_window(id),
            Request::Sound(event) => sound::tell(event),
            Request::PasteMarked => self.paste_marked(),
            Request::PasteFiles => self.paste_files(),
            Request::Paste => self.paste(),
            Request::PasteAs(forms, to, limit) => self.paste_as(forms, to, limit),
            Request::Handle(id, asked) => self.ask_handle(id, asked),
            Request::Token(asked) => self.ask_token(asked),
            Request::AllKeys(id, all) => self.all_keys(id, all),
            Request::Window(id, action) => self.act_on(id, action),
            Request::Desktop(line) => {
                if let Some(desktop) = &mut self.desktop {
                    desktop.client.send(&line);
                }
            }
            Request::Save => self.save_later(),
            Request::Quit => {
                let _ = self.save_now();
                self.exit.get_or_insert(0);
            }
            Request::TextArea(id, area) => self.write_in(id, area),
            Request::Drag(id) => self.drag(id),
            Request::DragOver => self.stop_dragging(),
            Request::Accept(_, form) => self.answer_drag(form),
        }
    }

    /// Wakes the loop for the next alarm of the host, and for nothing else.
    fn set_alarm(&mut self) {
        let next = self.host.next_alarm();
        if self.alarm.as_ref().map(|(at, _)| *at) == next {
            return;
        }
        if let Some((_, old)) = self.alarm.take() {
            self.events.remove(old);
        }
        let Some(at) = next else { return };
        let timer =
            self.events
                .insert_source(Timer::from_deadline(at), |_, _, shell: &mut Shell| {
                    shell.alarm = None;
                    TimeoutAction::Drop
                });
        match timer {
            Ok(token) => self.alarm = Some((at, token)),
            Err(error) => tracing::error!("An alarm can't be set: {error}"),
        }
    }

    /// Writes the state if it is different, on a thread, because a disk can be slow.
    fn save_later(&mut self) {
        let Some(file) = self.state_file.clone() else {
            return;
        };
        if let Some(state) = self.host.unsaved() {
            let turn = SAVES.next();
            std::thread::spawn(move || {
                if let Err(error) = SAVES.write(turn, &file, &state) {
                    tracing::warn!("{} can't be written: {error}", file.display());
                }
            });
        }
    }

    /// The same, but it is on the disk afterwards.
    pub(super) fn save_now(&mut self) -> std::io::Result<()> {
        let Some(file) = &self.state_file else {
            return Ok(());
        };
        let state = self.host.saved();
        SAVES
            .write(SAVES.next(), file, &state)
            .inspect_err(|error| {
                tracing::warn!("{} can't be written: {error}", file.display());
            })
    }

    /// Takes the interface to the next desktop.
    fn go_on(mut self, app: &str) -> Result<Shell, Problem> {
        for link in self.links.drain(..) {
            self.events.remove(link);
        }
        if let Some((_, alarm)) = self.alarm.take() {
            self.events.remove(alarm);
        }
        // Whatever hangs on the old connection goes with it, but not the interface.
        let Shell {
            mut host,
            state_file,
            events,
            stop,
            ..
        } = self;
        host.open_again();
        show_on(Link::new(app)?, host, state_file, events, stop)
    }

    fn end(mut self) -> ExitCode {
        self.host.close_menus();
        let menus: Vec<WinId> = self
            .host
            .take_requests()
            .into_iter()
            .filter_map(|request| match request {
                Request::Close(id) => Some(id),
                _ => None,
            })
            .collect();
        menus.into_iter().for_each(|id| self.close(id));
        if self.lock.is_some() {
            // Whoever ends without unlocking leaves the session covered. Destroying the lock would be a mistake that
            // the compositor answers by cutting the connection, so just go.
            let _ = self.conn.flush();
            std::process::exit(self.exit.unwrap_or(1).into());
        }
        self.shown.clear();
        // Or the last requests may be lost.
        let _ = self.conn.roundtrip();
        self.exit.unwrap_or(0).into()
    }
}

/// Doma's own programs talk to the desktop itself. `WAYLAND_DISPLAY` names the socket for apps, and the app proxy may stand
/// behind that one: the desktop would take this program for a stranger. The session manager says the right one to the
/// programs it starts, but not to those that the bus starts, such as the confirmation prompt.
fn connect() -> Result<Connection, wayland_client::ConnectError> {
    let is = |name: &str, value: &str| std::env::var_os(name).is_some_and(|is| is == value);
    if std::env::var_os("WAYLAND_SOCKET").is_none()
        && is("WAYLAND_DISPLAY", "wayland-doma-0")
        && let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        && let Ok(direct) = UnixStream::connect(Path::new(&runtime).join("doma/wayland-direct"))
    {
        return Connection::from_socket(direct)
            .map_err(|_| wayland_client::ConnectError::NoCompositor);
    }
    Connection::connect_to_env()
}

/// `~/.local/state/doma/apps/files.json`, or below `DOMA_STATE`.
fn state_file(app: &str) -> Option<PathBuf> {
    let folder = match std::env::var_os("DOMA_STATE").filter(|folder| !folder.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => std::env::home_dir()?.join(".local/state/doma"),
    };
    Some(folder.join("apps").join(format!("{app}.json")))
}

/// Never fails: an app without its old state is better than none.
fn read_state(file: &std::path::Path) -> Value {
    let text = match std::fs::read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Value::Null,
        Err(error) => {
            tracing::warn!("{} can't be read: {error}", file.display());
            return Value::Null;
        }
    };
    serde_json::from_slice(&text).unwrap_or_else(|error| {
        // Kept for whoever wants to know what happened.
        let aside = file.with_extension("broken.json");
        tracing::warn!(
            "{} is broken and was moved to {}: {error}",
            file.display(),
            aside.display()
        );
        let _ = std::fs::rename(file, &aside);
        Value::Null
    })
}

/// Keeps a slow thread from putting an old state over a new one.
struct Saves {
    given: AtomicU64,
    /// The newest one on the disk.
    written: Mutex<u64>,
}

static SAVES: Saves = Saves {
    given: AtomicU64::new(0),
    written: Mutex::new(0),
};

impl Saves {
    fn next(&self) -> u64 {
        self.given.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn write(&self, turn: u64, file: &std::path::Path, state: &Value) -> std::io::Result<()> {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if turn > *written {
            write_state(file, state)?;
            *written = turn;
        }
        Ok(())
    }
}

/// All of it or nothing, also when the power fails.
fn write_state(file: &std::path::Path, state: &Value) -> std::io::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let folder = file.parent().unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(folder)?;
    let part = file.with_extension(format!("{}.part", std::process::id()));
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        // Unsaved text can be private.
        .mode(0o600)
        .open(&part)?;
    out.write_all(&serde_json::to_vec(state)?)?;
    out.sync_all()?;
    std::fs::rename(&part, file)?;
    std::fs::File::open(folder)?.sync_all()
}

/// How long a program may take to give or take what is on the clipboard.
const CLIPBOARD_PATIENCE: Duration = Duration::from_secs(10);

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn whoever_only_belongs_to_the_real_desktop_leaves_no_copy_of_its_memory() {
        use rustix::process::{DumpableBehavior, Resource, dumpable_behavior, getrlimit};
        only_on_the_real_desktop();
        // The limit goes up for nobody again, and 1 is the one with which the kernel tells nobody.
        let limit = getrlimit(Resource::Core);
        assert_eq!((limit.current, limit.maximum), (Some(1), Some(1)));
        // The compositor still sees which program it is.
        assert_eq!(dumpable_behavior().unwrap(), DumpableBehavior::Dumpable);
    }

    #[test]
    fn state_is_written_whole_and_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("apps/files.json");
        assert_eq!(read_state(&file), Value::Null);
        write_state(&file, &json!({"app": 1})).unwrap();
        write_state(&file, &json!({"app": 2})).unwrap();
        assert_eq!(read_state(&file), json!({"app": 2}));
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn an_old_state_never_replaces_a_new_one() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("files.json");
        let saves = Saves {
            given: AtomicU64::new(0),
            written: Mutex::new(0),
        };
        let (old, new) = (saves.next(), saves.next());
        saves.write(new, &file, &json!("new")).unwrap();
        saves.write(old, &file, &json!("old")).unwrap();
        assert_eq!(read_state(&file), json!("new"));
    }

    #[test]
    fn broken_state_is_put_aside() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("files.json");
        std::fs::write(&file, "{\"app\": ").unwrap();
        assert_eq!(read_state(&file), Value::Null);
        assert!(!file.exists());
        assert!(folder.path().join("files.broken.json").exists());
    }
}
