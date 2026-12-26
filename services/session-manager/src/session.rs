//! Carries out what the [machine](crate::machine) decides: starts processes, talks to the bus, and reports what happened.
//!
//! Everything runs on one thread, in one loop that sleeps until there is news. Whatever could take a while runs beside it and
//! sends its result as `News`.

use crate::apps::{self, Launch, Places};
use crate::bus::{self, Asked, View};
use crate::handover::{self, FromCompositor, Keys, Ready, ToCompositor};
use crate::link::{Lines, Link};
use crate::machine::{
    Answer, Code, Effect, Event, Exit, How, Instance, Machine, Refusal, Request, Signal, Start,
    Ticket,
};
use crate::media;
use crate::night::{self, NightLight};
use crate::plan::{Kind, Plan, ReadyWhen, Role, Socket};
use crate::process::{self, Environment, Program, Started};
use crate::saved::Saved;
use crate::setup::{self, Action, Keyboard, Setup};
use crate::sockets::{self, DISPLAY, Sockets, Which};
use crate::surroundings::{self, LoginNews, Logind, PATIENCE, Shared, within};
use crate::windows;
use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::signal::unix::{Signal as SignalStream, SignalKind, signal};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use zbus::Connection;

/// How long an app that has just started may take to show up on the bus.
const APP_ANSWERS_WITHIN: Duration = Duration::from_secs(10);
/// How long a shortcut waits for the compositor's token. Without one the app still opens, maybe behind other windows.
const TOKEN_WITHIN: Duration = Duration::from_millis(500);
/// How long third-party apps have to end at sign-out.
const APPS_END_WITHIN: Duration = Duration::from_secs(3);
/// How long the computer has to go down after it said that it will.
const DOWN_WITHIN: Duration = Duration::from_secs(60);

/// What kind of session this is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Of somebody who signed in at this computer.
    Real,
    /// In a window of another desktop, for development. Leaves logind, systemd and the bus of that desktop alone.
    Window,
    /// Before anyone has signed in.
    Greeter,
    /// Without a monitor. Everything it needs is in this folder.
    Virtual(PathBuf),
}

#[derive(Debug)]
pub struct Options {
    pub mode: Mode,
    pub build: PathBuf,
    /// Where other builds may come from. `None`: anywhere.
    pub store: Option<PathBuf>,
    /// The running system. `None`: the usual one, or that of the virtual screen.
    pub system: Option<PathBuf>,
    /// Usually `/persistent`.
    pub persistent: PathBuf,
    pub compositor_arguments: Vec<OsString>,
    /// Gets a line once everything has started.
    pub ready: Option<OwnedFd>,
    /// The listening socket for `doma screen`, from whoever started a virtual screen. Without it, the session opens one.
    pub screen: Option<OwnedFd>,
    /// The same for the owner of the screen alone.
    pub screen_owner: Option<OwnedFd>,
}

/// What the tasks beside the loop report.
enum News {
    Event(Event),
    /// There is something to read from this part.
    Readable(Instance),
    /// A program that was started here has ended.
    Ended(u32),
    /// The bus can't start this service itself, so it is started like any other program.
    NotOnTheBus(Instance),
    ServiceUp {
        instance: Instance,
        pid: u32,
    },
    ServiceDown(Instance),
    Login(LoginNews),
    Inhibitor(Option<OwnedFd>),
    ProfileChanged {
        /// Something that the session uses.
        ours: bool,
    },
    /// The displays should be this warm from now on.
    Warmth(Option<u32>),
    Setup {
        loaded: Loaded,
        first: bool,
    },
    Found {
        ticket: Ticket,
        app: String,
        token: String,
        launches: Result<Vec<Launch>, String>,
    },
    Answered(Ticket, Result<Answer, Refusal>),
    /// Open an app for a shortcut. Nobody waits for the answer.
    Open {
        app: String,
        token: String,
    },
}

enum Loaded {
    Profile(Setup),
    /// There is no profile yet.
    None,
    /// From the running system, because the profile service doesn't answer.
    Recorded(Setup),
    Nothing(String),
}

/// What is said on the bus, in order.
enum Say {
    Part(String),
    Locked,
    Build,
}

/// What is told to the bus daemon and to systemd, in order.
enum Tell {
    Set(BTreeMap<String, String>),
    Up,
    Going,
    Restore(oneshot::Sender<()>),
    Separate(String, u32),
}

struct Child {
    start: Start,
    pid: Option<u32>,
    ready: Option<Lines>,
    /// The bus started it, so it isn't a child of this process.
    by_bus: bool,
    /// Waits for its name on the bus.
    watcher: Option<AbortHandle>,
}

impl Drop for Child {
    fn drop(&mut self) {
        if let Some(watcher) = &self.watcher {
            watcher.abort();
        }
    }
}

enum Waiting {
    Caller(oneshot::Sender<Result<Answer, Refusal>>),
    /// Nobody is waiting, so a refusal becomes a notification.
    Nobody(String),
}

struct Session {
    mode: Mode,
    system: PathBuf,
    compositor_arguments: Vec<OsString>,
    keyboard: Keyboard,
    ready: Option<OwnedFd>,
    screen: Option<OwnedFd>,
    screen_owner: Option<OwnedFd>,
    machine: Machine,
    queue: VecDeque<Event>,
    news: mpsc::UnboundedSender<News>,
    /// The environment this program was started in.
    base: Environment,
    /// What the session adds to it for apps.
    variables: BTreeMap<String, String>,
    home: PathBuf,
    sockets: Sockets,
    saved: Saved,
    children: HashMap<Instance, Child>,
    link: Option<(Instance, Link)>,
    /// Third-party apps and commands, by process ID.
    launched: HashMap<u32, String>,
    waiting: HashMap<Ticket, Waiting>,
    next_ticket: Ticket,
    tokens: HashMap<u64, oneshot::Sender<String>>,
    next_request: u64,
    setup: Setup,
    /// What [`night::follow`] goes by, and what it said last.
    night_light: watch::Sender<Option<NightLight>>,
    warmth: Option<u32>,
    no_profile: bool,
    bus: Option<Connection>,
    /// What the keys for play and pause were for the last time.
    player: media::Last,
    logind: Option<Logind>,
    inhibitor: Option<OwnedFd>,
    /// Held until this process ends, so that the computer waits for apps to save before it goes down.
    shutdown: Option<OwnedFd>,
    view: Arc<Mutex<View>>,
    say: mpsc::UnboundedSender<Say>,
    tell: Option<mpsc::UnboundedSender<Tell>>,
    announced: bool,
    finished: Option<(How, Option<String>)>,
}

/// Runs a session from its beginning to its end.
pub async fn run(options: Options, environment: Environment) -> Result<()> {
    let mut base = environment;
    // These were meant for this process alone.
    for name in [
        "NOTIFY_SOCKET",
        "LISTEN_FDS",
        "LISTEN_PID",
        "LISTEN_FDNAMES",
        "WAYLAND_SOCKET",
        "XDG_ACTIVATION_TOKEN",
        "DESKTOP_STARTUP_ID",
    ] {
        base.remove(OsStr::new(name));
    }
    let kind = if options.mode == Mode::Greeter {
        Kind::Greeter
    } else {
        Kind::Session
    };
    let plan = Arc::new(Plan::load(&options.build, kind)?);
    let private_bus = match &options.mode {
        Mode::Virtual(folder) => Some(PrivateBus::start(folder, &options.build, &mut base).await?),
        _ => None,
    };

    let result = session(options, base, plan, private_bus.as_ref()).await;
    if let Some(bus) = private_bus {
        process::signal(bus.pid, Signal::Terminate);
    }
    result
}

async fn session(
    options: Options,
    base: Environment,
    plan: Arc<Plan>,
    private_bus: Option<&PrivateBus>,
) -> Result<()> {
    let get = |name: &str| {
        base.get(OsStr::new(name))
            .filter(|v| !v.is_empty())
            .cloned()
    };
    let runtime = get("XDG_RUNTIME_DIR")
        .context("XDG_RUNTIME_DIR isn't set. It has to name a folder for the session's sockets.")?;
    let home: PathBuf = get("HOME")
        .context("HOME isn't set. It has to name your home folder.")?
        .into();
    let state = get("DOMA_STATE")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/state/doma"));

    let real = matches!(options.mode, Mode::Real);
    let is_virtual = matches!(options.mode, Mode::Virtual(_));
    let greeter = options.mode == Mode::Greeter;
    let which = Which {
        app: !greeter,
        screen: is_virtual && options.screen.is_none(),
    };
    let system = options.system.unwrap_or_else(|| match &options.mode {
        // It has nothing to do with the system of the computer that it runs on.
        Mode::Virtual(folder) => folder.join("system"),
        _ => "/run/current-system".into(),
    });
    let keyboard = if greeter {
        Keyboard::of_greeter(&options.persistent)
    } else {
        Keyboard::of_system(&system)
    };
    let sockets = Sockets::open(Path::new(&runtime), which)?;
    let saved = Saved::open(state)?;

    let (requests, mut asked) = mpsc::unbounded_channel::<Asked>();
    let (news, mut heard) = mpsc::unbounded_channel::<News>();
    let view = Arc::new(Mutex::new(View {
        build: plan.build.clone(),
        ..View::default()
    }));
    let service = bus::Session {
        view: view.clone(),
        requests,
        store: options.store,
    };
    let bus = match serve(service, private_bus).await {
        Ok(bus) => Some(bus),
        // Before sign-in there may be no bus, and nobody to talk to on it.
        Err(e) if greeter => {
            tracing::info!("the greeter runs without a message bus: {e:#}");
            None
        }
        Err(e) => return Err(e),
    };

    let logind = if real || greeter {
        connect_logind(&get("XDG_SESSION_ID"), &news).await
    } else {
        None
    };
    let (mut inhibitor, mut shutdown) = (None, None);
    if let Some(logind) = &logind {
        inhibitor = logind.delay("sleep", "The screen has to be locked").await;
        shutdown = logind.delay("shutdown", "Apps have to save").await;
    }

    let mut variables: BTreeMap<String, String> = [
        ("WAYLAND_DISPLAY", DISPLAY),
        ("XDG_CURRENT_DESKTOP", "Doma"),
        ("XDG_SESSION_DESKTOP", "doma"),
        ("XDG_SESSION_TYPE", "wayland"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .into();
    // Programs that the bus or systemd starts have to find the same apps and files as all others.
    for name in ["PATH", "XDG_DATA_DIRS", "XDG_CONFIG_DIRS"] {
        if let Some(value) = get(name).and_then(|value| value.into_string().ok()) {
            variables.insert(name.into(), value);
        }
    }
    // A session in a window is a guest on the bus of another desktop, and changes nothing there.
    let mut tell = None;
    if let Some(bus) = bus.as_ref().filter(|_| real || is_virtual) {
        let mut shared = Shared::connect(bus, real).await?;
        // Before any part starts, because it could be the first to have something started.
        shared.set(&variables).await;
        let (sender, tasks) = mpsc::unbounded_channel();
        tokio::spawn(tell_surroundings(shared, tasks));
        tell = Some(sender);
    }
    let (say, words) = mpsc::unbounded_channel();
    if let Some(bus) = &bus {
        tokio::spawn(speak(bus.clone(), words));
        tokio::spawn(watch_profile(bus.clone(), news.clone()));
    }

    let (night_light, light) = watch::channel(None);
    let clock = get("DOMA_CLOCK").filter(|_| is_virtual);
    let clock = clock.and_then(|clock| night::fixed(clock.to_str()?));
    tokio::spawn(night::follow(light, clock, {
        let news = news.clone();
        move |warmth| drop(news.send(News::Warmth(warmth)))
    }));

    let mut session = Session {
        // Nobody works on a virtual screen or in a window for development.
        machine: Machine::new(plan, real || greeter),
        mode: options.mode,
        system,
        compositor_arguments: options.compositor_arguments,
        keyboard,
        ready: options.ready,
        screen: options.screen,
        screen_owner: options.screen_owner,
        queue: VecDeque::from([Event::Tick]),
        news,
        base,
        variables,
        home,
        sockets,
        saved,
        children: HashMap::new(),
        link: None,
        launched: HashMap::new(),
        waiting: HashMap::new(),
        next_ticket: 1,
        tokens: HashMap::new(),
        next_request: 1,
        setup: Setup::default(),
        night_light,
        warmth: None,
        no_profile: false,
        bus,
        player: media::Last::default(),
        logind,
        inhibitor: inhibitor.take(),
        shutdown: shutdown.take(),
        view,
        say,
        tell,
        announced: false,
        finished: None,
    };

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hang_up = signal(SignalKind::hangup())?;
    loop {
        session.work_off();
        if let Some((how, error)) = session.finished.take() {
            return session.end(how, error, &mut heard, &mut terminate).await;
        }
        let deadline = session.machine.next_deadline();
        let alarm = async move {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            Some(news) = heard.recv() => session.hear(news),
            Some((request, answer)) = asked.recv() => {
                session.ask(request, Waiting::Caller(answer));
            }
            _ = terminate.recv() => session.queue.push_back(Event::EndNow),
            _ = interrupt.recv() => session.queue.push_back(Event::EndNow),
            _ = hang_up.recv() => session.queue.push_back(Event::EndNow),
            () = alarm => session.queue.push_back(Event::Tick),
        }
    }
}

/// Offers `os.doma.Session1` on the session bus.
async fn serve(service: bus::Session, private: Option<&PrivateBus>) -> Result<Connection> {
    let name = doma_bus::SESSION;
    let builder = match private {
        Some(bus) => zbus::connection::Builder::address(bus.address.as_str()),
        None => zbus::connection::Builder::session(),
    };
    let connection = builder
        .serve_at(name.path, service)
        .name(name.bus)
        .allow_name_replacements(false)
        .replace_existing_names(false)
        .build();
    match tokio::time::timeout(PATIENCE, connection).await {
        Ok(Ok(connection)) => Ok(connection),
        Ok(Err(zbus::Error::NameTaken)) => {
            bail!("Another Doma session is running already on this message bus.")
        }
        Ok(Err(e)) => Err(e).context("The session can't use the message bus."),
        Err(_) => bail!("The message bus doesn't answer."),
    }
}

async fn connect_logind(
    id: &Option<OsString>,
    news: &mpsc::UnboundedSender<News>,
) -> Option<Logind> {
    let connect = async {
        let bus = surroundings::system_bus().await?;
        let id = id.as_ref().and_then(|id| id.to_str());
        let logind = Logind::connect(&bus, id).await?;
        let news = news.clone();
        logind
            .listen(move |what| {
                let _ = news.send(News::Login(what));
            })
            .await?;
        anyhow::Ok(logind)
    };
    match connect.await {
        Ok(logind) => Some(logind),
        Err(e) => {
            tracing::warn!(
                "the session can't restart the computer or notice when it sleeps: {e:#}"
            );
            None
        }
    }
}

async fn tell_surroundings(mut shared: Shared, mut tasks: mpsc::UnboundedReceiver<Tell>) {
    while let Some(task) = tasks.recv().await {
        match task {
            Tell::Set(variables) => shared.set(&variables).await,
            Tell::Up => shared.desktop_is_up().await,
            Tell::Going => shared.desktop_is_going().await,
            Tell::Separate(app, pid) => shared.separate(&app, pid).await,
            Tell::Restore(done) => {
                shared.restore().await;
                let _ = done.send(());
            }
        }
    }
}

async fn speak(bus: Connection, mut words: mpsc::UnboundedReceiver<Say>) {
    let server = bus.object_server();
    let Ok(service) = server
        .interface::<_, bus::Session>(doma_bus::SESSION.path)
        .await
    else {
        return;
    };
    let emitter = service.signal_emitter();
    while let Some(word) = words.recv().await {
        let said = match word {
            Say::Part(json) => bus::Session::part_changed(emitter, json).await,
            Say::Locked => service.get().await.locked_changed(emitter).await,
            Say::Build => service.get().await.build_changed(emitter).await,
        };
        if let Err(e) = said {
            tracing::debug!("nobody heard about a change: {e}");
        }
    }
}

/// Reports when the profile has changed.
async fn watch_profile(bus: Connection, news: mpsc::UnboundedSender<News>) {
    let changes = async {
        doma_bus::ProfileProxy::new(&bus)
            .await?
            .receive_changed()
            .await
    };
    let Ok(mut changes) = changes.await else {
        return;
    };
    while let Some(change) = changes.next().await {
        // `profile` says that there is one now, or none any more, and then everything may be different.
        let concerns = |key: &String| {
            let ours = [
                "profile",
                "shortcut",
                "display",
                "night-light",
                "system.keyboard",
            ];
            ours.iter().any(|name| key.starts_with(name)) || key == "system"
        };
        let ours = change
            .args()
            .is_ok_and(|args| args.keys.iter().any(concerns));
        if news.send(News::ProfileChanged { ours }).is_err() {
            return;
        }
    }
}

/// Asks the profile service, and falls back to what the running system was built from.
async fn load_setup(bus: Option<Connection>, system: PathBuf) -> Loaded {
    let asked = async {
        let bus = bus.ok_or_else(|| zbus::Error::Failure("no message bus".into()))?;
        let profile = doma_bus::ProfileProxy::new(&bus).await?;
        let setup = profile.setup().await?;
        // Not worth more than a line in the log: what is plugged in shows up anyway.
        let displays = profile.displays().await;
        let displays =
            displays.inspect_err(|e| tracing::warn!("nobody knows where the displays stand: {e}"));
        zbus::Result::Ok((setup, displays.ok()))
    };
    let problem = match within(PATIENCE, asked).await {
        Ok((json, displays)) => match Setup::parse(&json) {
            Ok(mut setup) => {
                setup.displays = displays.and_then(|json| serde_json::from_str(&json).ok());
                return Loaded::Profile(setup);
            }
            Err(e) => format!("{e:#}"),
        },
        Err(zbus::Error::MethodError(name, ..)) if name.as_str() == "os.doma.Error.NotFound" => {
            return Loaded::None;
        }
        Err(e) => e.to_string(),
    };
    tracing::warn!("the profile service doesn't give the setup: {problem}");
    match tokio::task::spawn_blocking(move || Setup::recorded(&system)).await {
        Ok(Ok(setup)) => Loaded::Recorded(setup),
        Ok(Err(e)) => Loaded::Nothing(format!("{e:#}")),
        Err(e) => Loaded::Nothing(e.to_string()),
    }
}

/// Has the bus start a service, and reports how that goes.
async fn start_service(
    bus: Connection,
    name: String,
    instance: Instance,
    news: mpsc::UnboundedSender<News>,
) {
    let tell = |what: News| {
        let _ = news.send(what);
    };
    let start = async {
        let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
        let known = dbus.list_activatable_names().await?;
        if !known.iter().any(|known| known.as_str() == name) {
            return Ok(None);
        }
        let changes = dbus
            .receive_name_owner_changed_with_args(&[(0, name.as_str())])
            .await?;
        dbus.start_service_by_name(name.as_str().try_into()?, 0)
            .await?;
        let pid = dbus
            .get_connection_unix_process_id(name.as_str().try_into()?)
            .await?;
        zbus::Result::Ok(Some((changes, pid)))
    };
    match start.await {
        Ok(None) => tell(News::NotOnTheBus(instance)),
        Ok(Some((mut changes, pid))) => {
            tell(News::ServiceUp { instance, pid });
            while let Some(change) = changes.next().await {
                // The changes from before it had started are in there, too.
                let gone = change.args().is_ok_and(|args| args.new_owner.is_none());
                if gone {
                    break;
                }
            }
            tell(News::ServiceDown(instance));
        }
        Err(e) => {
            tell(News::Event(Event::GivesUp {
                instance,
                text: format!("The message bus couldn't start {name}: {e}."),
            }));
            tell(News::Event(Event::Exited {
                instance,
                exit: Exit::NeverRan,
            }));
        }
    }
}

/// Waits until this process has the name on the bus.
async fn wait_for_name(bus: Connection, name: String, pid: u32) -> zbus::Result<()> {
    let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
    let mut changes = dbus
        .receive_name_owner_changed_with_args(&[(0, name.as_str())])
        .await?;
    loop {
        // Another process could still have it, such as one from before a restart.
        let owner = dbus
            .get_connection_unix_process_id(name.as_str().try_into()?)
            .await;
        if owner.is_ok_and(|owner| owner == pid) {
            return Ok(());
        }
        if changes.next().await.is_none() {
            return Err(zbus::Error::Failure("the bus is gone".into()));
        }
    }
}

/// Hands files to an app that runs already, over `org.freedesktop.Application`.
async fn show(bus: Connection, app: String, files: Vec<String>, token: String) -> zbus::Result<()> {
    let name = format!("os.doma.App.{app}");
    let path = format!("/os/doma/App/{}", app.replace('-', "_"));
    let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
    let mut changes = dbus
        .receive_name_owner_changed_with_args(&[(0, name.as_str())])
        .await?;
    // It may have been started a moment ago.
    while !dbus.name_has_owner(name.as_str().try_into()?).await? {
        if changes.next().await.is_none() {
            return Err(zbus::Error::Failure("the bus is gone".into()));
        }
    }
    let mut about: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
    if !token.is_empty() {
        about.insert("activation-token", token.as_str().into());
    }
    let interface = Some("org.freedesktop.Application");
    let to = Some(name.as_str());
    if files.is_empty() {
        bus.call_method(to, path.as_str(), interface, "Activate", &(about,))
            .await?;
    } else {
        bus.call_method(to, path.as_str(), interface, "Open", &(files, about))
            .await?;
    }
    Ok(())
}

impl Session {
    /// Handles every waiting event and everything that follows from it.
    fn work_off(&mut self) {
        while let Some(event) = self.queue.pop_front() {
            for effect in self.machine.handle(event, Instant::now()) {
                self.perform(effect);
            }
            let parts = self.machine.parts();
            self.view().parts = parts;
        }
    }

    fn view(&self) -> std::sync::MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ask(&mut self, request: Request, waiting: Waiting) {
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.waiting.insert(ticket, waiting);
        self.queue.push_back(Event::Ask { ticket, request });
    }

    fn open_quietly(&mut self, app: String, token: String) {
        let nobody = Waiting::Nobody(format!("\"{app}\" didn't open"));
        let request = Request::Open {
            app,
            files: Vec::new(),
            token,
        };
        self.ask(request, nobody);
    }

    fn answer(&mut self, ticket: Ticket, answer: Result<Answer, Refusal>) {
        match (self.waiting.remove(&ticket), answer) {
            (Some(Waiting::Caller(caller)), answer) => {
                // The caller may have gone. What it wanted is done all the same.
                let _ = caller.send(answer);
            }
            (Some(Waiting::Nobody(title)), Err(refusal)) => self.notify(title, refusal.text),
            (Some(Waiting::Nobody(_)) | None, _) => {}
        }
    }

    /// Reports when this program has ended.
    fn watch(&self, started: Started) {
        self.beside(async move {
            process::end_of(started.end).await;
            News::Ended(started.pid)
        });
    }

    /// Runs something beside the loop.
    fn beside(&self, task: impl Future<Output = News> + Send + 'static) -> AbortHandle {
        let news = self.news.clone();
        tokio::spawn(async move {
            let _ = news.send(task.await);
        })
        .abort_handle()
    }

    fn tell(&self, what: Tell) {
        if let Some(tell) = &self.tell {
            let _ = tell.send(what);
        }
    }

    // ---- Effects ----

    fn perform(&mut self, effect: Effect) {
        match effect {
            Effect::Start(start) => self.start(start),
            Effect::Signal { instance, signal } => self.signal(instance, signal),
            Effect::Cover { instance } => {
                let request = self.next_request;
                self.next_request += 1;
                self.send(instance, &ToCompositor::Lock { request });
            }
            Effect::LockScreen { compositor, pid } => {
                self.send(compositor, &ToCompositor::LockScreen { pid });
            }
            Effect::Show {
                app,
                pid,
                files,
                token,
                ticket,
            } => self.show(app, pid, files, token, ticket),
            Effect::Launch {
                app,
                files,
                token,
                ticket,
            } => {
                let (name, places) = (app.clone(), self.places());
                self.beside(async move {
                    let search =
                        tokio::task::spawn_blocking(move || apps::find(&name, &files, &places));
                    News::Found {
                        ticket,
                        app,
                        token,
                        launches: search.await.unwrap_or_else(|e| Err(e.to_string())),
                    }
                });
            }
            Effect::Answer { ticket, answer } => self.answer(ticket, answer),
            Effect::AskToLeave {
                ticket,
                how,
                anyway,
            } => match self.logind.clone() {
                Some(logind) => {
                    self.beside(async move {
                        let answer = logind.may(how, anyway).await;
                        News::Event(Event::MayLeave {
                            ticket,
                            how,
                            answer,
                        })
                    });
                }
                None => {
                    let text = match self.mode {
                        Mode::Real | Mode::Greeter => "The computer doesn't answer.",
                        Mode::Window | Mode::Virtual(_) => {
                            "This session doesn't have the computer to itself. It can only sign out."
                        }
                    };
                    self.queue.push_back(Event::MayLeave {
                        ticket,
                        how,
                        answer: Err(Refusal::new(Code::Unavailable, text)),
                    });
                }
            },
            Effect::Sleep { ticket } => {
                let (logind, anyway) = (self.logind.clone(), self.machine.anyway());
                self.beside(async move {
                    let result = match logind {
                        Some(logind) => logind.go(How::Sleep, anyway).await,
                        None => Err(Refusal::new(
                            Code::Unavailable,
                            "The computer doesn't answer.",
                        )),
                    };
                    News::Answered(ticket, result.map(|()| Answer::Done))
                });
            }
            // logind goes on as soon as the descriptor is closed.
            Effect::SleepMayGo => self.inhibitor = None,
            Effect::KeepState { going_back } => {
                let saved = self.saved.clone();
                self.beside(async move {
                    let work = move || {
                        if going_back {
                            saved.bring_back()
                        } else {
                            saved.keep()
                        }
                    };
                    match tokio::task::spawn_blocking(work).await {
                        Ok(Ok(())) => {}
                        // A copy is a precaution. The state itself is still in its place.
                        Ok(Err(e)) => tracing::warn!("{e:#}"),
                        Err(e) => tracing::warn!("{e}"),
                    }
                    News::Event(Event::StateKept)
                });
            }
            Effect::CompositorUp { x11 } => {
                let before = match &x11 {
                    Some(display) => self.variables.insert("DISPLAY".into(), display.clone()),
                    None => self.variables.remove("DISPLAY"),
                };
                if before != x11 {
                    self.tell(Tell::Set(self.variables.clone()));
                }
                if !std::mem::replace(&mut self.announced, true) {
                    self.tell(Tell::Up);
                }
            }
            Effect::Startup => {
                if self.mode != Mode::Greeter {
                    self.load_setup(true);
                }
                self.say_ready();
            }
            Effect::PartChanged(part) => {
                if let Ok(json) = serde_json::to_string(&part) {
                    let _ = self.say.send(Say::Part(json));
                }
            }
            Effect::LockedChanged(locked) => {
                self.view().locked = locked;
                let _ = self.say.send(Say::Locked);
                if let Some(logind) = self.logind.clone() {
                    tokio::spawn(async move { logind.set_locked(locked).await });
                }
            }
            Effect::BuildChanged(build) => {
                tracing::info!("the desktop runs from {}", build.display());
                self.view().build = build;
                let _ = self.say.send(Say::Build);
            }
            Effect::Notice { title, text } => self.notify(title, text),
            Effect::Ending => {
                self.tell(Tell::Going);
                for pid in self.launched.keys() {
                    process::signal_group(*pid, Signal::Terminate);
                }
            }
            Effect::Finished { how, error } => self.finished = Some((how, error)),
        }
    }

    /// Tells the owner something, as a notification and in the log.
    fn notify(&self, title: String, text: String) {
        tracing::warn!("{title}. {text}");
        let Some(bus) = self.bus.clone().filter(|_| self.mode != Mode::Window) else {
            return;
        };
        tokio::spawn(async move {
            let hints: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
            let actions: [&str; 0] = [];
            let body = ("Doma", 0u32, "", title, text, &actions[..], hints, -1i32);
            let call = async {
                bus.call_method(
                    Some("org.freedesktop.Notifications"),
                    "/org/freedesktop/Notifications",
                    Some("org.freedesktop.Notifications"),
                    "Notify",
                    &body,
                )
                .await
            };
            if let Err(e) = within(Duration::from_secs(30), call).await {
                tracing::debug!("no notification: {e}");
            }
        });
    }

    fn say_ready(&mut self) {
        let Some(fd) = self.ready.take() else { return };
        let path = |socket: Option<&sockets::Listening>| {
            socket.map(|socket| socket.path().to_string_lossy().into_owned())
        };
        let bus = self.base.get(OsStr::new("DBUS_SESSION_BUS_ADDRESS"));
        let line = serde_json::json!({
            "wayland": path(self.sockets.app.as_ref()),
            "shell": path(Some(&self.sockets.shell)),
            "desktop": path(Some(&self.sockets.desktop)),
            "screen": path(self.sockets.screen.as_ref()),
            "bus": bus.map(|bus| bus.to_string_lossy()),
            "x11": self.variables.get("DISPLAY"),
            "pid": std::process::id(),
        });
        // Shorter than a pipe holds, so this doesn't wait.
        if let Err(e) = rustix::io::write(&fd, format!("{line}\n").as_bytes()) {
            tracing::warn!("nobody reads the ready line: {e}");
        }
    }

    // ---- Parts ----

    fn start(&mut self, start: Start) {
        let instance = start.instance;
        let service = match &start.part.ready {
            ReadyWhen::Bus(name) => self.bus.clone().map(|bus| (bus, name.clone())),
            _ => None,
        };
        self.children.insert(
            instance,
            Child {
                start,
                pid: None,
                ready: None,
                by_bus: false,
                watcher: None,
            },
        );
        match service {
            Some((bus, name)) => {
                let task = tokio::spawn(start_service(bus, name, instance, self.news.clone()));
                if let Some(child) = self.children.get_mut(&instance) {
                    child.by_bus = true;
                    child.watcher = Some(task.abort_handle());
                }
            }
            None => self.start_program(instance),
        }
    }

    fn start_program(&mut self, instance: Instance) {
        match self.try_start_program(instance) {
            Ok(pid) => {
                self.queue.push_back(Event::Spawned { instance, pid });
            }
            Err(e) => {
                self.children.remove(&instance);
                self.queue.push_back(Event::GivesUp {
                    instance,
                    text: format!("{e:#}"),
                });
                self.queue.push_back(Event::Exited {
                    instance,
                    exit: Exit::NeverRan,
                });
            }
        }
    }

    fn try_start_program(&mut self, instance: Instance) -> Result<u32> {
        let child = self
            .children
            .get_mut(&instance)
            .context("It was stopped before it started.")?;
        child.by_bus = false;
        let start = child.start.clone();
        let (part, role) = (start.part.clone(), start.part.role);
        let has_proxy = start.plan.has(Role::Proxy);
        if start.without_state
            && let Err(e) = self.saved.put_aside()
        {
            tracing::warn!("{e:#}");
        }
        if matches!(role, Role::Compositor | Role::Proxy) {
            self.sockets.prepare(has_proxy)?;
        }

        let mut arguments: Vec<OsString> = Vec::new();
        if role == Role::Compositor {
            arguments.extend(self.compositor_arguments.iter().cloned());
        }
        let (read_end, write_end) = std::io::pipe().context("There are too many open files.")?;
        let mut descriptors: Vec<BorrowedFd<'_>> = Vec::new();
        let is_virtual = matches!(self.mode, Mode::Virtual(_));
        let keyboard = if start.without_state {
            // The last try, without anything that could be in the way.
            Keyboard::default()
        } else {
            self.keyboard.clone()
        };
        let more = part.virtual_arguments.iter().filter(|_| is_virtual);
        for argument in part.arguments.iter().chain(more) {
            let given = match argument.as_str() {
                "{wayland-fd}" if role == Role::Compositor && has_proxy => {
                    descriptor(role, self.sockets.direct.as_ref(), argument)?
                }
                "{wayland-fd}" => descriptor(role, self.sockets.app.as_ref(), argument)?,
                "{shell-fd}" => descriptor(role, Some(&self.sockets.shell), argument)?,
                "{desktop-fd}" => descriptor(role, Some(&self.sockets.desktop), argument)?,
                "{screen-fd}" => match &self.screen {
                    Some(given) => descriptor(role, Some(given), argument)?,
                    None => descriptor(role, self.sockets.screen.as_ref(), argument)?,
                },
                "{ready-fd}" => write_end.as_fd(),
                "{keyboard}" => {
                    arguments.push(keyboard.layouts.clone().into());
                    continue;
                }
                "{keyboard-variant}" => {
                    arguments.push(keyboard.variants.clone().into());
                    continue;
                }
                "{state}" => {
                    arguments.push(self.saved.windows().into());
                    continue;
                }
                "{wayland-direct}" => {
                    let direct = self.sockets.direct.as_ref();
                    let direct = direct.context("There is no socket for the app proxy.")?;
                    arguments.push(direct.path().into());
                    continue;
                }
                other if other.starts_with('{') && other.ends_with('}') => {
                    bail!("It asks for {other}, which this session manager doesn't know.");
                }
                other => {
                    arguments.push(other.into());
                    continue;
                }
            };
            arguments.push(given.as_raw_fd().to_string().into());
            descriptors.push(given);
        }
        if let Some(owner) = self
            .screen_owner
            .as_ref()
            .filter(|_| role == Role::Compositor)
        {
            arguments.extend([
                "--screen-owner-fd".into(),
                owner.as_raw_fd().to_string().into(),
            ]);
            descriptors.push(owner.as_fd());
        }
        if start.locked {
            arguments.push("--locked".into());
        }
        let places = self.places();
        arguments.extend(start.files.iter().map(|file| places.expand(file)));

        let mut environment = match role {
            // It talks to what is outside the session.
            Role::Compositor => self.base.clone(),
            _ => self.environment(),
        };
        if role != Role::Compositor {
            let direct = self.sockets.direct.as_ref().filter(|_| has_proxy);
            let display = match part.socket {
                Socket::Shell => Some(&self.sockets.shell),
                Socket::App => direct,
            };
            if let Some(display) = display {
                environment.insert("WAYLAND_DISPLAY".into(), display.path().into());
            }
            if !start.token.is_empty() {
                environment.insert("XDG_ACTIVATION_TOKEN".into(), start.token.clone().into());
            }
        }

        let started = process::start(&Program {
            path: &part.program,
            arguments: &arguments,
            environment: &environment,
            folder: self.folder(),
            descriptors: &descriptors,
            belongs_to_us: true,
        })
        .with_context(|| format!("{} can't be started.", part.program.display()))?;
        let pid = started.pid;
        tracing::info!(part = part.name, pid, "started");
        self.watch(started);
        drop(write_end);

        let readable = |news: &mpsc::UnboundedSender<News>| {
            let news = news.clone();
            move || {
                let _ = news.send(News::Readable(instance));
            }
        };
        let ready = match part.ready {
            ReadyWhen::Line => Some(Lines::new(read_end.into(), readable(&self.news))?),
            ReadyWhen::Started | ReadyWhen::Bus(_) => None,
        };
        let mut watcher = None;
        if let (ReadyWhen::Bus(name), Some(bus)) = (&part.ready, self.bus.clone()) {
            let name = name.clone();
            watcher = Some(self.beside(async move {
                match wait_for_name(bus, name, pid).await {
                    Ok(()) => News::Event(Event::Ready {
                        instance,
                        x11: None,
                    }),
                    Err(e) => News::Event(Event::GivesUp {
                        instance,
                        text: format!("Its name can't be found on the message bus: {e}."),
                    }),
                }
            }));
        }
        if let Some(child) = self.children.get_mut(&instance) {
            child.pid = Some(pid);
            child.ready = ready;
            child.watcher = watcher;
        }

        if role == Role::Compositor {
            match Link::connect(self.sockets.desktop.path(), readable(&self.news)) {
                Ok(link) => {
                    self.link = Some((instance, link));
                    self.send(
                        instance,
                        &ToCompositor::Hello {
                            version: handover::VERSION,
                            app: "session".into(),
                            build: start.plan.build_name(),
                        },
                    );
                    self.send(
                        instance,
                        &ToCompositor::Watch {
                            what: vec!["lock".into(), "shortcuts".into()],
                        },
                    );
                    self.send_shortcuts();
                    self.send_displays();
                    if self.warmth.is_some() {
                        self.send_warmth();
                    }
                }
                Err(e) => tracing::error!("the session can't talk to the compositor: {e}"),
            }
        }
        Ok(pid)
    }

    fn signal(&mut self, instance: Instance, signal: Signal) {
        let Some(child) = self.children.get(&instance) else {
            return;
        };
        match child.pid {
            Some(pid) => process::signal(pid, signal),
            // The bus hasn't started it yet. If it still does, the next start finds it there.
            None => {
                self.children.remove(&instance);
                self.queue.push_back(Event::Exited {
                    instance,
                    exit: Exit::NeverRan,
                });
            }
        }
    }

    /// Finds out how a program ended.
    fn collect(&mut self, pid: u32) {
        let exit = process::collect(pid);
        // First everything that was written before. A compositor's last line may say that it is covered, and the lock screen
        // ends right after the compositor said that it is open.
        let mut all: Vec<Instance> = self.children.keys().copied().collect();
        all.sort_unstable();
        for instance in all {
            self.read(instance);
        }
        self.launched.remove(&pid);
        let child = self
            .children
            .iter()
            .find(|(_, child)| child.pid == Some(pid) && !child.by_bus)
            .map(|(instance, _)| *instance);
        if let Some(instance) = child {
            self.ended(instance, exit);
        }
    }

    fn ended(&mut self, instance: Instance, exit: Exit) {
        if let Some(child) = self.children.remove(&instance) {
            tracing::info!(part = child.start.part.name, "ended. {exit}");
        }
        if self.link.as_ref().is_some_and(|(of, _)| *of == instance) {
            self.link = None;
            self.tokens.clear();
        }
        self.queue.push_back(Event::Exited { instance, exit });
    }

    /// Reads what a part has written, and queues what it means.
    fn read(&mut self, instance: Instance) {
        let ready = self
            .children
            .get_mut(&instance)
            .and_then(|child| child.ready.as_mut())
            .map(Lines::read)
            .unwrap_or_default();
        for line in ready {
            self.queue
                .push_back(match serde_json::from_str::<Ready>(&line) {
                    Ok(Ready { failed: None, x11 }) => Event::Ready { instance, x11 },
                    Ok(Ready {
                        failed: Some(text), ..
                    }) => Event::GivesUp { instance, text },
                    Err(e) => Event::GivesUp {
                        instance,
                        text: format!("Its ready line can't be read: {e}."),
                    },
                });
        }
        let lines = match &mut self.link {
            Some((of, link)) if *of == instance => link.lines.read(),
            _ => Vec::new(),
        };
        for line in lines {
            self.understand(instance, &line);
        }
    }

    fn understand(&mut self, instance: Instance, line: &str) {
        let value: serde_json::Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(e) => {
                tracing::warn!("the compositor wrote a line that isn't JSON: {e}");
                return;
            }
        };
        let request = value.get("request").and_then(|request| request.as_u64());
        match serde_json::from_value(value) {
            Ok(FromCompositor::Lock { state }) => {
                self.queue.push_back(Event::LockState { instance, state });
            }
            Ok(FromCompositor::Shortcut { id }) => self.shortcut(&id),
            Ok(FromCompositor::Leave { how }) => match bus::parse_how(&how) {
                Some((how, anyway)) => {
                    let nobody = Waiting::Nobody("The session goes on".into());
                    self.ask(Request::Leave { how, anyway }, nobody);
                }
                None => tracing::warn!("the compositor asks to leave by \"{how}\""),
            },
            Ok(FromCompositor::Done {
                request,
                ok,
                result,
                message,
                ..
            }) => {
                if !ok {
                    let why = message.unwrap_or_default();
                    tracing::warn!("the compositor refused something: {why}");
                }
                let token = result
                    .as_ref()
                    .and_then(|result| result.get("token")?.as_str());
                if let (Some(waiting), Some(token)) = (self.tokens.remove(&request), token) {
                    let _ = waiting.send(token.to_owned());
                }
            }
            Ok(FromCompositor::Unknown) => {
                if let Some(request) = request {
                    let answer = ToCompositor::Done {
                        request,
                        ok: false,
                        code: Some("unsupported".into()),
                        message: Some("This session manager doesn't know that.".into()),
                    };
                    self.send(instance, &answer);
                }
            }
            Err(e) => tracing::warn!("the compositor wrote a line that can't be read: {e}"),
        }
    }

    fn send(&self, instance: Instance, line: &ToCompositor) {
        if let Some((of, link)) = &self.link
            && *of == instance
        {
            link.send(line);
        }
    }

    fn send_shortcuts(&self) {
        if let Some((_, link)) = &self.link {
            let list = self
                .setup
                .shortcuts
                .iter()
                .map(|(keys, _)| Keys {
                    id: keys.clone(),
                    keys: keys.clone(),
                })
                .collect();
            link.send(&ToCompositor::SetShortcuts { list });
        }
    }

    fn send_displays(&mut self) {
        let displays = self.setup.displays.clone().unwrap_or_default();
        if let Some((_, link)) = self.link.as_ref().filter(|_| !displays.is_empty()) {
            let request = self.next_request;
            self.next_request += 1;
            link.send(&ToCompositor::SetDisplays { request, displays });
        }
    }

    fn send_warmth(&self) {
        if let Some((_, link)) = &self.link {
            link.send(&ToCompositor::NightLight {
                warmth: self.warmth,
            });
        }
    }

    // ---- News ----

    fn hear(&mut self, news: News) {
        match news {
            News::Event(event) => {
                if let Event::Exited { instance, .. } = &event {
                    self.children.remove(instance);
                }
                if let Event::Ready { instance, .. } = &event {
                    self.service_ready(*instance);
                }
                self.queue.push_back(event);
            }
            News::Readable(instance) => self.read(instance),
            News::Ended(pid) => self.collect(pid),
            News::NotOnTheBus(instance) => {
                if self.children.contains_key(&instance) {
                    self.start_program(instance);
                }
            }
            News::ServiceUp { instance, pid } => {
                if let Some(child) = self.children.get_mut(&instance) {
                    child.pid = Some(pid);
                    tracing::info!(part = child.start.part.name, pid, "started by the bus");
                    self.queue.push_back(Event::Spawned { instance, pid });
                    self.queue.push_back(Event::Ready {
                        instance,
                        x11: None,
                    });
                    self.service_ready(instance);
                }
            }
            News::ServiceDown(instance) => {
                if self.children.contains_key(&instance) {
                    self.ended(instance, Exit::Code(0));
                }
            }
            News::Login(LoginNews::Lock) => self.queue.push_back(Event::LockNow),
            News::Login(LoginNews::SleepComing) => self.queue.push_back(Event::SleepComing),
            News::Login(LoginNews::ShuttingDown) => self.queue.push_back(Event::EndNow),
            News::Login(LoginNews::Woke) => {
                if let Some(logind) = self.logind.clone() {
                    self.beside(async move {
                        News::Inhibitor(logind.delay("sleep", "The screen has to be locked").await)
                    });
                }
            }
            News::Inhibitor(inhibitor) => self.inhibitor = inhibitor,
            News::Warmth(warmth) => {
                self.warmth = warmth;
                self.send_warmth();
            }
            News::ProfileChanged { ours } => {
                // A profile that has just been created is new as a whole.
                if ours || self.no_profile {
                    self.load_setup(false);
                }
            }
            News::Setup { loaded, first } => self.set_up(loaded, first),
            News::Found {
                ticket,
                app,
                token,
                launches,
            } => {
                let answer = launches
                    .and_then(|launches| self.launch(&app, &token, launches))
                    .map(Answer::Pid)
                    .map_err(|text| Refusal::new(Code::NotFound, text));
                self.answer(ticket, answer);
            }
            News::Answered(ticket, answer) => self.answer(ticket, answer),
            News::Open { app, token } => self.open_quietly(app, token),
        }
    }

    fn service_ready(&self, instance: Instance) {
        let Some(child) = self.children.get(&instance) else {
            return;
        };
        if child.start.part.ready == ReadyWhen::Bus(doma_bus::PROFILE.bus.into()) {
            self.load_setup(false);
        }
    }

    fn load_setup(&self, first: bool) {
        let (bus, system) = (self.bus.clone(), self.system.clone());
        self.beside(async move {
            News::Setup {
                loaded: load_setup(bus, system).await,
                first,
            }
        });
    }

    fn set_up(&mut self, loaded: Loaded, first: bool) {
        self.no_profile = matches!(loaded, Loaded::None);
        let setup = match loaded {
            Loaded::Profile(setup) => setup,
            Loaded::None => {
                let plan = self.machine.plan();
                let has_welcome = plan
                    .parts
                    .iter()
                    .any(|part| part.role == Role::App && part.name == "welcome");
                if first && has_welcome {
                    self.open_quietly("welcome".into(), String::new());
                }
                Setup::default()
            }
            // Later on, what was read before is better than either.
            Loaded::Recorded(_) | Loaded::Nothing(_) if !first => return,
            Loaded::Recorded(setup) => {
                self.notify(
                    "Your profile can't be read".into(),
                    "This session uses the copy from when this version was built.".into(),
                );
                setup
            }
            Loaded::Nothing(why) => {
                self.notify("Your profile can't be read".into(), why);
                Setup::default()
            }
        };
        let before = std::mem::replace(&mut self.setup, setup);
        if self.setup.shortcuts != before.shortcuts {
            self.send_shortcuts();
        }
        if self.setup.displays.is_none() {
            self.setup.displays = before.displays;
        } else if self.setup.displays != before.displays {
            self.send_displays();
        }
        // The system still has the old layouts until its next version is there. This session needn't wait for that.
        if let Some(keyboard) = self.setup.keyboard.clone().filter(|k| *k != self.keyboard) {
            if let Some((_, link)) = &self.link {
                link.send(&ToCompositor::SetKeyboard {
                    layouts: keyboard.layouts.clone(),
                    variants: keyboard.variants.clone(),
                });
            }
            self.keyboard = keyboard;
        }
        let night_light = self.setup.night_light.clone();
        self.night_light.send_if_modified(|now| {
            let changed = *now != night_light;
            *now = night_light;
            changed
        });
        if first {
            for action in self.setup.startup.clone() {
                match action {
                    Action::Open(app) => self.open_quietly(app, String::new()),
                    Action::Run(command) => self.run_command(&command),
                    Action::Do(_) => {}
                }
            }
        }
    }

    // ---- Apps ----

    fn shortcut(&mut self, id: &str) {
        let action = self
            .setup
            .shortcuts
            .iter()
            .find(|(keys, _)| keys == id)
            .map(|(_, action)| action.clone());
        let harmless = matches!(&action, Some(Action::Do(what)) if setup::is_for_the_computer(what) || media::method(what).is_some());
        if self.machine.locked() && !harmless {
            return;
        }
        match action {
            Some(Action::Do(what)) => self.act(&what),
            Some(Action::Run(command)) => self.run_command(&command),
            Some(Action::Open(app)) => {
                let request = self.next_request;
                self.next_request += 1;
                let (tell, token) = oneshot::channel();
                if let Some((_, link)) = &self.link {
                    self.tokens.insert(request, tell);
                    link.send(&ToCompositor::Token {
                        request,
                        app: app.clone(),
                    });
                }
                self.beside(async move {
                    let token = tokio::time::timeout(TOKEN_WITHIN, token).await;
                    News::Open {
                        app,
                        token: token.ok().and_then(Result::ok).unwrap_or_default(),
                    }
                });
            }
            None => tracing::debug!("nobody knows the shortcut {id}"),
        }
    }

    /// Something that Doma does itself.
    fn act(&mut self, what: &str) {
        let to_window = match what {
            "nothing" => return,
            what if setup::is_for_the_computer(what) => {
                self.tell_deskbar(what.to_owned());
                return;
            }
            what if media::method(what).is_some() => {
                self.tell_player(what);
                return;
            }
            "lock" => {
                let nobody = Waiting::Nobody("The screen isn't locked".into());
                self.ask(Request::Lock, nobody);
                return;
            }
            // The portal can already take pictures for apps, and says itself how it went.
            "screenshot" => {
                let launch = Launch {
                    program: self.machine.plan().build.join("bin/doma-portal"),
                    arguments: vec!["picture".into()],
                    folder: None,
                };
                if let Err(text) = self.launch("picture", "", vec![launch]) {
                    self.notify("No picture was taken".into(), text);
                }
                return;
            }
            "close-window" => "close",
            "hide-window" => "hide",
            "zoom-window" => "zoom",
            "next-window" => "activate",
            _ => {
                let workspace = what
                    .strip_prefix("workspace-")
                    .and_then(|number| number.parse().ok());
                match (workspace, &self.link) {
                    (Some(workspace), Some((_, link))) => {
                        link.send(&windows::Line::ShowWorkspace { workspace });
                    }
                    (Some(_), None) => {}
                    (None, _) => self.notify(
                        "Nothing happened".into(),
                        format!("This version of Doma can't do \"{what}\" yet."),
                    ),
                }
                return;
            }
        };
        let path = self.sockets.desktop.path().to_owned();
        let build = self.machine.plan().build_name();
        tokio::spawn(async move {
            let done = windows::act(&path, build, to_window);
            match tokio::time::timeout(PATIENCE, done).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!("the shortcut for a window did nothing: {e}"),
                Err(_) => tracing::warn!("the compositor doesn't list its windows"),
            }
        });
    }

    fn tell_player(&self, what: &str) {
        let (Some(bus), Some(method)) = (self.bus.clone(), media::method(what)) else {
            return;
        };
        let player = self.player.clone();
        tokio::spawn(async move {
            if let Err(error) = media::tell(bus, method, player).await {
                tracing::warn!("no player did {method}: {error}");
            }
        });
    }

    fn tell_deskbar(&self, what: String) {
        let Some(bus) = self.bus.clone() else {
            return;
        };
        tokio::spawn(async move {
            let (values, about) = (Vec::new(), HashMap::new());
            let words: (
                &str,
                Vec<zbus::Variant<'_>>,
                HashMap<&str, zbus::Variant<'_>>,
            ) = (what.as_str(), values, about);
            let told = bus.call_method(
                Some("os.doma.App.deskbar"),
                "/os/doma/App/deskbar",
                Some("org.freedesktop.Application"),
                "ActivateAction",
                &words,
            );
            match tokio::time::timeout(PATIENCE, told).await {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => tracing::warn!("the key for {what} did nothing: {e}"),
                Err(_) => tracing::warn!("the key for {what} did nothing: the Deskbar is silent"),
            }
        });
    }

    fn show(&mut self, app: String, pid: u32, files: Vec<String>, token: String, ticket: Ticket) {
        let Some(bus) = self.bus.clone() else {
            let refusal = Refusal::new(Code::Unavailable, "There is no message bus.");
            self.answer(ticket, Err(refusal));
            return;
        };
        let places = self.places();
        let addresses = files
            .iter()
            .map(|file| apps::to_address(&places.expand(file)))
            .collect();
        let end = process::watch(pid);
        self.beside(async move {
            let call = show(bus, app.clone(), addresses, token.clone());
            let mut ended = std::pin::pin!(async {
                if let Some(end) = end {
                    process::end_of(end).await;
                }
            });
            let has_ended = tokio::select! {
                biased;
                answer = tokio::time::timeout(APP_ANSWERS_WITHIN, call) => match answer {
                    Ok(Ok(())) => return News::Answered(ticket, Ok(Answer::Pid(pid))),
                    // It may be ending at this moment.
                    Ok(Err(e)) => {
                        tracing::info!("\"{app}\" doesn't answer: {e}");
                        tokio::time::timeout(PATIENCE, ended).await.is_ok()
                    }
                    Err(_) => false,
                },
                () = &mut ended => true,
            };
            if !has_ended {
                let text = format!("\"{app}\" is running, but doesn't answer.");
                return News::Answered(ticket, Err(Refusal::new(Code::Unavailable, text)));
            }
            // It was closed just before, so it starts again.
            News::Event(Event::Ask {
                ticket,
                request: Request::Open { app, files, token },
            })
        });
    }

    fn launch(&mut self, app: &str, token: &str, launches: Vec<Launch>) -> Result<u32, String> {
        let mut environment = self.environment();
        if !token.is_empty() {
            environment.insert("XDG_ACTIVATION_TOKEN".into(), token.into());
        }
        let mut first = None;
        for launch in launches {
            let folder = launch.folder.as_deref().unwrap_or(self.folder());
            let started = process::start(&Program {
                path: &launch.program,
                arguments: &launch.arguments,
                environment: &environment,
                folder,
                descriptors: &[],
                belongs_to_us: false,
            })
            .map_err(|e| format!("\"{app}\" can't be started: {e}."))?;
            let pid = started.pid;
            self.watch(started);
            self.launched.insert(pid, app.to_owned());
            self.tell(Tell::Separate(app.to_owned(), pid));
            first.get_or_insert(pid);
        }
        first.ok_or_else(|| format!("\"{app}\" can't be started."))
    }

    fn run_command(&mut self, command: &str) {
        let launch = Launch {
            program: "/bin/sh".into(),
            arguments: vec!["-c".into(), command.into()],
            folder: None,
        };
        if let Err(text) = self.launch("command", "", vec![launch]) {
            self.notify("A command didn't start".into(), text);
        }
    }

    /// What apps get: the environment of this program without the desktop around it, and with this one.
    fn environment(&self) -> Environment {
        let mut environment = self.base.clone();
        environment.remove(OsStr::new("DISPLAY"));
        environment.remove(OsStr::new("XAUTHORITY"));
        for (name, value) in &self.variables {
            environment.insert(name.into(), value.into());
        }
        environment
    }

    fn places(&self) -> Places {
        let get = |name: &str| self.base.get(OsStr::new(name)).cloned();
        Places::from_environment(get, &self.home)
    }

    /// Where programs start.
    fn folder(&self) -> &Path {
        if self.home.is_dir() {
            &self.home
        } else {
            Path::new("/")
        }
    }

    // ---- The end ----

    async fn end(
        mut self,
        how: How,
        error: Option<String>,
        heard: &mut mpsc::UnboundedReceiver<News>,
        terminate: &mut SignalStream,
    ) -> Result<()> {
        // All of them have been asked. Whoever is still busy after this isn't saving any more.
        let patience = tokio::time::sleep(APPS_END_WITHIN);
        tokio::pin!(patience);
        while !self.launched.is_empty() {
            tokio::select! {
                Some(news) = heard.recv() => {
                    if let News::Ended(pid) = news {
                        process::collect(pid);
                        self.launched.remove(&pid);
                    }
                }
                () = &mut patience => {
                    for (pid, app) in self.launched.drain() {
                        tracing::warn!("\"{app}\" didn't end by itself");
                        process::signal_group(pid, Signal::Kill);
                    }
                }
            }
        }
        if self.tell.is_some() {
            let (done, restored) = oneshot::channel();
            self.tell(Tell::Restore(done));
            // Each of the few calls has its own time limit. This one is for all of them.
            let _ = tokio::time::timeout(3 * PATIENCE, restored).await;
        }
        if let Some(error) = error {
            bail!(error);
        }
        if let (How::Restart | How::ShutDown, Some(logind)) = (how, &self.logind) {
            let anyway = self.machine.anyway();
            // It waits for this process otherwise.
            self.shutdown = None;
            if let Err(refusal) = logind.go(how, anyway).await {
                bail!(refusal.text);
            }
            // Ending now would show the greeter for a moment.
            let _ = tokio::time::timeout(DOWN_WITHIN, terminate.recv()).await;
        }
        Ok(())
    }
}

/// The listening socket that a part asks for. Only two parts may accept connections.
fn descriptor<'a>(
    role: Role,
    socket: Option<&'a impl AsFd>,
    argument: &str,
) -> Result<BorrowedFd<'a>> {
    socket
        .filter(|_| matches!(role, Role::Compositor | Role::Proxy))
        .map(|socket| socket.as_fd())
        .with_context(|| format!("It asks for {argument}, which it can't have."))
}

/// The message bus of a virtual screen. It serves as session and as system bus, so nothing in there reaches the computer.
struct PrivateBus {
    address: String,
    pid: u32,
}

/// What a virtual screen inherits. Everything else could lead out of it, such as the socket of an SSH agent.
///
/// The folders in here are those that `doma screen` has made for this screen. The compositor puts its pictures there, and
/// the stand-ins for tests keep folders there.
const INHERITED: &[&str] = &[
    "DOMA_CLOCK",
    "DOMA_CONFIRM",
    "DOMA_FOREIGN",
    "DOMA_LOG",
    "DOMA_LOGS",
    "DOMA_LOOK",
    "DOMA_NIX",
    "DOMA_PERSISTENT",
    "DOMA_PICTURES",
    "DOMA_SEED",
    "FONTCONFIG_FILE",
    "LANG",
    "LANGUAGE",
    "LD_LIBRARY_PATH",
    "LOCALE_ARCHIVE",
    "LOGNAME",
    "PATH",
    "RUST_BACKTRACE",
    "TZ",
    "TZDIR",
    "USER",
    "XDG_CONFIG_DIRS",
    "XDG_DATA_DIRS",
];

impl PrivateBus {
    /// Makes the folders and the environment of a virtual screen, and starts its bus.
    async fn start(folder: &Path, build: &Path, environment: &mut Environment) -> Result<Self> {
        sockets::make_private_folder(folder)?;
        let (runtime, home) = (folder.join("run"), folder.join("home"));
        sockets::make_private_folder(&runtime)?;
        std::fs::create_dir_all(&home)
            .with_context(|| format!("{} can't be created.", home.display()))?;
        environment.retain(|name, _| {
            name.to_str()
                .is_some_and(|name| INHERITED.contains(&name) || name.starts_with("LC_"))
        });
        let name = folder.file_name().unwrap_or(OsStr::new("screen"));
        let socket = folder.join("bus.sock");
        let address = format!("unix:path={}", escape_address(&socket)?);
        for (key, value) in [
            ("HOME", home.as_os_str()),
            ("XDG_RUNTIME_DIR", runtime.as_os_str()),
            ("DOMA_SCREEN", name),
            ("DBUS_SESSION_BUS_ADDRESS", address.as_ref()),
            ("DBUS_SYSTEM_BUS_ADDRESS", address.as_ref()),
        ] {
            environment.insert(key.into(), value.to_owned());
        }
        // The apps of the system that runs, as on a real computer, and before those of the computer it runs on.
        let shared = environment
            .get(OsStr::new("XDG_DATA_DIRS"))
            .filter(|folders| !folders.is_empty())
            .cloned()
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let installed = folder.join("system/sw/share");
        let folders = std::iter::once(installed).chain(std::env::split_paths(&shared));
        let folders = std::env::join_paths(folders)
            .context("The folder of a virtual screen has to have an ordinary name.")?;
        environment.insert("XDG_DATA_DIRS".into(), folders);

        let config = folder.join("bus.conf");
        // Only services of this build. The standard folders would start the owner's own programs in here.
        let services = build.join("share/dbus-1/services");
        std::fs::write(
            &config,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>{}</listen>
  <servicedir>{}</servicedir>
  <policy context="default">
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
                escape_xml(&address),
                escape_xml(&services.to_string_lossy())
            ),
        )
        .with_context(|| format!("{} can't be written.", config.display()))?;
        // From a screen that was cut off. Two screens with one folder are refused below, by the lock beside the sockets.
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            bail!(
                "Another virtual screen is running already in {}.",
                folder.display()
            );
        }
        let _ = std::fs::remove_file(&socket);

        let get = |name: &str| environment.get(OsStr::new(name)).cloned();
        let daemon = apps::find("dbus-daemon", &[], &Places::from_environment(get, &home))
            .map_err(|_| anyhow::anyhow!("A virtual screen needs the program dbus-daemon."))?;
        let daemon = daemon.first().context("dbus-daemon can't be started.")?;
        let (read_end, write_end) = std::io::pipe()?;
        let fd = write_end.as_fd();
        let pid = process::start(&Program {
            path: &daemon.program,
            arguments: &[
                format!("--config-file={}", config.display()).into(),
                "--nofork".into(),
                format!("--print-address={}", fd.as_raw_fd()).into(),
            ],
            environment,
            folder: &home,
            descriptors: &[fd],
            belongs_to_us: true,
        })
        .context("dbus-daemon can't be started.")?
        .pid;
        drop(write_end);
        let (tell, mut news) = mpsc::unbounded_channel();
        let mut lines = Lines::new(read_end.into(), move || {
            let _ = tell.send(());
        })?;
        // It writes its address once it listens. At its end, there is something to read as well: nothing.
        let listens =
            tokio::time::timeout(PATIENCE, news.recv()).await.is_ok() && !lines.read().is_empty();
        if !listens {
            process::signal(pid, Signal::Kill);
            bail!("The message bus of the virtual screen didn't start.");
        }
        Ok(PrivateBus { address, pid })
    }
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A path the way D-Bus addresses write it.
fn escape_address(path: &Path) -> Result<String> {
    let path = path
        .to_str()
        .context("The folder of a virtual screen has to have an ordinary name.")?;
    Ok(path
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'/' | b'.' | b'*' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02x}"),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusual_folders_are_escaped() {
        assert_eq!(
            escape_address(Path::new("/tmp/a b,c;d=é")).unwrap(),
            "/tmp/a%20b%2cc%3bd%3d%c3%a9"
        );
        assert_eq!(escape_xml("a<b>&"), "a&lt;b&gt;&amp;");
    }
}
