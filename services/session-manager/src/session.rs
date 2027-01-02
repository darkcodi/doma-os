//! Carries out what the [machine](crate::machine) decides: starts processes, talks to the bus, and reports what happened.
//!
//! Everything runs on one thread, in one loop that sleeps until there is news. Whatever could take a while runs beside it and
//! sends its result as `News`.

use crate::apps::{self, Launch, Places};
use crate::awake::{self, Askers, What};
use crate::bus::{self, Asked, Caller, View, Wish};
use crate::clock::{self, Clock};
use crate::darker::Darker;
use crate::groups;
use crate::handover::{self, FromCompositor, Keys, Ready, ToCompositor};
use crate::journal;
use crate::line;
use crate::link::{Lines, Link};
use crate::machine::{
    Answer, Code, Effect, Event, Exit, How, Instance, Machine, Refusal, Request, Running, Signal,
    Start, Ticket,
};
use crate::media;
use crate::night::{self, NightLight};
use crate::plan::{Kind, Plan, ReadyWhen, Role, Socket};
use crate::pointers;
use crate::power::{Ask, Lid, Order, Power, today};
use crate::process::{self, Environment, Program, Rank, Started};
use crate::saved::Saved;
use crate::setup::{self, Action, Away, Keyboard, Setup};
use crate::sockets::{self, DISPLAY, Sockets, Which};
use crate::sounds::{Around, Loudspeaker, Notes as SoundNotes, Player, Sounds};
use crate::successor::{self, Luggage, Notes, PrivateBus, Waits};
use crate::surroundings::{self, Held, LoginNews, Logind, PATIENCE, Shared, within};
use crate::takeover::{self, run::Wishes};
use crate::windows;
use anyhow::{Context, Result, bail};
use doma_bus::types::BatteryLevel;
use doma_platform::backlight::{Backlight, SystemBacklight};
use doma_platform::plugs::{Plug, Plugs};
use doma_platform::power::{
    FakeModes, FakePower, ModeState, Modes, Power as Batteries, PowerProfiles, PowerState, UPower,
};
use doma_platform::sound::Playing;
use doma_profile::{PowerAction, SoundEvent};
use futures_util::{FutureExt, StreamExt};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{Interest, unix::AsyncFd};
use tokio::signal::unix::{Signal as SignalStream, SignalKind, signal};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};
use zbus::Connection;

/// How long an app that has just started may take to show up on the bus.
const APP_ANSWERS_WITHIN: Duration = Duration::from_secs(10);
/// How long a shortcut waits for the compositor's token. Without one the app still opens, maybe behind other windows.
const TOKEN_WITHIN: Duration = Duration::from_millis(500);

/// How long logind is kept from acting on the power button without a compositor.
const NEXT_WITHIN: Duration = Duration::from_secs(10);

/// A press of the power button that has woken the computer isn't a question. It can arrive this much later.
const WAKES: Duration = Duration::from_secs(2);
/// Devices that come back this soon after the computer woke up were there before.
const COME_BACK: Duration = Duration::from_secs(8);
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
    /// The power button turns the computer off without a question, as in a preview, whose window presses it.
    pub power_button_ends: bool,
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
    /// Another program keeps the computer awake, or doesn't any more.
    Askers,
    /// Somebody has plugged a device in or out.
    Plug(Plug),
    /// logind lets nobody put the computer to sleep, or does again.
    SleepBlocked(bool),
    /// Something plays although it is time to sleep, or has stopped.
    Plays(bool),
    /// What can be asked for something about power. What they say comes after it.
    Batteries(Arc<dyn Batteries>),
    Modes(Arc<dyn Modes>),
    Backlight(Arc<dyn Backlight>),
    PowerIs(PowerState),
    ModesAre(ModeState),
    /// The computer has refused what somebody asked for.
    Refused(Ask),
    Setup {
        loaded: Box<Loaded>,
        first: bool,
    },
    /// The saved state is copied away. If there is a program, the session goes on in that one.
    Kept(Option<PathBuf>),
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
        files: Vec<String>,
        token: String,
    },
    /// The power button is held, or isn't.
    Button(Option<OwnedFd>),
    /// The same for the lid and the key with the moon.
    Holds(Held, Option<OwnedFd>),
    /// The compositor has ended a while ago.
    StillNoCompositor,
    /// Nobody could ask what the computer should do.
    NobodyAsks,
    /// The disc is out, or why not.
    Ejected(Result<(), String>),
    /// The app that a key with a picture is for, if there is one.
    ForKey(Option<String>),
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
    Power,
}

/// What is told to the bus daemon and to systemd, in order.
enum Tell {
    Set(BTreeMap<String, String>),
    Up,
    Going,
    Restore(oneshot::Sender<()>),
    /// What systemd had before the session, once everything else has been told.
    Before(oneshot::Sender<BTreeMap<String, Option<String>>>),
    Separate(String, u32),
}

struct Child {
    start: Start,
    display: Option<sockets::Display>,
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
    Caller(Caller, oneshot::Sender<Result<Answer, Refusal>>),
    /// Asked the session manager before this one.
    Carried(Caller),
    /// Nobody is waiting, so a refusal becomes a notification with this title. Without a title, nobody has asked for it either,
    /// and it is only in the log.
    Nobody(String),
}

/// Something that logind acts on by itself, and only sometimes leaves to the session.
#[derive(Default)]
enum Hold {
    #[default]
    Free,
    /// logind has been asked, or has refused.
    Asked,
    Held(OwnedFd),
}

impl Hold {
    fn descriptor(&self) -> Option<&OwnedFd> {
        match self {
            Hold::Held(held) => Some(held),
            Hold::Free | Hold::Asked => None,
        }
    }
}

type Answers = oneshot::Sender<Result<Answer, Refusal>>;

struct Session {
    mode: Mode,
    store: Option<PathBuf>,
    persistent: PathBuf,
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
    /// Who waits for the picture of the screen saver.
    previews: HashMap<u64, oneshot::Sender<Result<(), String>>>,
    next_request: u64,
    setup: Setup,
    /// What [`night::follow`] goes by, and what it said last.
    night_light: watch::Sender<Option<NightLight>>,
    /// Whether the touchpad is on, for the profile, after somebody has pressed its key.
    touchpad: watch::Sender<Option<bool>>,
    warmth: Option<u32>,
    askers: Askers,
    sleep_blocked: bool,
    plays: bool,
    sounds: Sounds,
    /// A window covers a whole display.
    full_screen: bool,
    /// Somebody has asked for the lock screen. It also comes by itself, when nobody is there to hear anything.
    locks_by_hand: bool,
    /// The last warning about the battery that had a sound.
    warned: Option<BatteryLevel>,
    power: Power,
    batteries: Option<Arc<dyn Batteries>>,
    modes: Option<Arc<dyn Modes>>,
    darker: Option<Darker>,
    /// What another session manager has done to the display.
    darkened: crate::darker::Darkened,
    lid: Hold,
    moon_key: Hold,
    /// What [`takeover::run::follow`] goes by, and whether the screen is locked.
    openers: watch::Sender<Option<Wishes>>,
    is_locked: watch::Sender<bool>,
    /// Its task. Its window goes with it.
    asks: Option<JoinHandle<()>>,
    /// What [`clock::follow`] goes by.
    clock: watch::Sender<Clock>,
    no_profile: bool,
    bus: Option<Connection>,
    /// The socket of `bus`, for the next session manager.
    bus_socket: Option<OwnedFd>,
    private_bus: Option<PrivateBus>,
    /// The program that this process is about to become.
    next: Option<PathBuf>,
    /// What the keys for play and pause were for the last time.
    player: media::Last,
    logind: Option<Logind>,
    inhibitor: Option<OwnedFd>,
    /// Held until this process ends, so that the computer waits for apps to save before it goes down.
    shutdown: Option<OwnedFd>,
    /// Keeps logind from acting on the power button, for as long as the compositor can say that it was pressed.
    button: Option<OwnedFd>,
    power_button_ends: bool,
    /// `DOMA_AWAY=never`: nothing happens by itself, however long nobody is there. For tests of whole systems.
    never_away: bool,
    /// When the computer woke up for the last time.
    woke: Option<Instant>,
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
        Mode::Virtual(folder) => Some(start_bus(folder, &options.build, &mut base).await?),
        _ => None,
    };
    // Nobody works on a virtual screen or in a window for development.
    let careful = matches!(options.mode, Mode::Real | Mode::Greeter);
    let machine = Machine::new(plan, careful);
    to_its_end(options, base, machine, private_bus, None).await
}

/// Goes on with the session of another session manager, which was this process until a moment ago.
pub async fn go_on(mut notes: Notes, environment: Environment) -> Result<()> {
    let machine = Machine::go_on(std::mem::take(&mut notes.session), Instant::now())?;
    let mode = match notes.mode.folder.take() {
        Some(folder) => Mode::Virtual(folder),
        None if notes.mode.window => Mode::Window,
        None => Mode::Real,
    };
    let take = |number: Option<RawFd>| number.and_then(|number| process::take(number).ok());
    let options = Options {
        mode,
        build: machine.plan().build.clone(),
        store: notes.store.take(),
        system: Some(std::mem::take(&mut notes.system)),
        persistent: std::mem::take(&mut notes.persistent),
        compositor_arguments: notes
            .compositor_arguments
            .drain(..)
            .map(Into::into)
            .collect(),
        ready: take(notes.ready),
        screen: take(notes.screen),
        screen_owner: take(notes.screen_owner),
        // Nobody updates a preview.
        power_button_ends: false,
    };
    let private_bus = notes.private_bus.take();
    to_its_end(options, environment, machine, private_bus, Some(notes)).await
}

async fn to_its_end(
    options: Options,
    base: Environment,
    machine: Machine,
    private_bus: Option<PrivateBus>,
    before: Option<Notes>,
) -> Result<()> {
    let result = session(options, base, machine, private_bus.clone(), before).await;
    let goes_back = result.is_err() && successor::can_go_back();
    if let Some(bus) = private_bus.filter(|_| !goes_back) {
        process::signal(bus.pid, Signal::Terminate);
    }
    result
}

/// `before`: what another session manager has left to this one.
async fn session(
    options: Options,
    mut base: Environment,
    machine: Machine,
    private_bus: Option<PrivateBus>,
    before: Option<Notes>,
) -> Result<()> {
    // For every part and every app, and for what the bus starts.
    let folders = base.get(OsStr::new("XDG_DATA_DIRS")).cloned();
    if let Some(folders) = folders.and_then(|folders| folders.into_string().ok()) {
        let home = base.get(OsStr::new("HOME")).cloned();
        let folders = with_other_sources(folders, home);
        base.insert("XDG_DATA_DIRS".into(), folders.into());
    }
    let goes_on = before.is_some();
    let before = before.unwrap_or_default();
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
    let has_begun = state.join("permissions/.begun.json").exists();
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
    let keyboard = if goes_on {
        before.keyboard
    } else if greeter {
        Keyboard::of_greeter(&options.persistent, &system)
    } else {
        Keyboard::of_system(&system)
    };
    let mut sockets = if goes_on {
        Sockets::carried(before.sockets)?
    } else {
        Sockets::open(Path::new(&runtime), which)?
    };
    let noted = state.join("sounds");
    let saved = Saved::open(state)?;
    saved.follow_names(machine.next_build().unwrap_or(machine.plan()).names());

    let (requests, mut asked) = mpsc::unbounded_channel::<Asked>();
    let (previews, mut previewed) = mpsc::unbounded_channel();
    let (news, mut heard) = mpsc::unbounded_channel::<News>();
    let view = Arc::new(Mutex::new(View {
        build: machine.plan().build.clone(),
        parts: machine.parts(),
        locked: machine.locked(),
        power: doma_bus::types::PowerNow::default(),
        due: None,
    }));
    let (tabs, new_tabs) = mpsc::unbounded_channel();
    let service = bus::Session {
        view: view.clone(),
        requests,
        previews,
        store: options.store.clone(),
        tabs,
    };
    let address = private_bus.as_ref().map(|bus| bus.address.as_str());
    let take = |number: Option<RawFd>| number.and_then(|number| process::take(number).ok());
    let line = if goes_on {
        line::go_on(take(before.bus), &before.bus_guid, address, service).await
    } else {
        line::open(address, service).await
    };
    let (bus, bus_socket) = match line {
        Ok((bus, socket)) => (Some(bus), socket),
        // Before sign-in there may be no bus, and nobody to talk to on it.
        Err(e) if greeter => {
            tracing::info!("the greeter runs without a message bus: {e:#}");
            (None, None)
        }
        Err(e) => return Err(e),
    };

    let logind = if real || greeter {
        connect_logind(&get("XDG_SESSION_ID"), &news).await
    } else {
        None
    };
    let (mut inhibitor, mut shutdown) = (take(before.sleep), take(before.shutdown));
    let button = take(before.button);
    let hold = |held: Option<OwnedFd>| held.map_or(Hold::Free, Hold::Held);
    let (lid, moon_key) = (hold(take(before.lid)), hold(take(before.moon_key)));
    if let Some(logind) = &logind {
        if inhibitor.is_none() {
            inhibitor = logind.delay("sleep", "The screen has to be locked").await;
        }
        if shutdown.is_none() {
            shutdown = logind.delay("shutdown", "Apps have to save").await;
        }
        if goes_on {
            // Said between the two session managers, when nobody was listening.
            for what in logind.announced().await {
                let _ = news.send(News::Login(what));
            }
        }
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
    // Such as the display for older apps.
    variables.extend(before.variables);
    // A session in a window is a guest on the bus of another desktop, and changes nothing there.
    let mut tell = None;
    if let Some(bus) = bus.as_ref().filter(|_| real || is_virtual) {
        let mut shared = Shared::connect(bus, real, before.systemd_before).await?;
        // Before any part starts, because it could be the first to have something started.
        if !goes_on {
            shared.set(&variables).await;
            if is_virtual {
                tokio::spawn(start_guard(bus.clone()));
            }
        }
        if real {
            tokio::spawn(groups::separate_tabs(shared.clone(), new_tabs));
        }
        let (sender, tasks) = mpsc::unbounded_channel();
        tokio::spawn(tell_surroundings(shared, tasks));
        tell = Some(sender);
    }
    let (say, words) = mpsc::unbounded_channel();
    let (touchpad, touchpad_now) = watch::channel(None);
    if let Some(bus) = &bus {
        tokio::spawn(speak(bus.clone(), words));
        tokio::spawn(watch_profile(bus.clone(), news.clone()));
        if real && !has_begun {
            tokio::spawn(begin_with_permissions(bus.clone()));
        }
        tokio::spawn(remember_touchpad(bus.clone(), touchpad_now));
    }

    let mut setup = before.setup.carried();
    if setup.displays.is_none() {
        setup.displays = Setup::displays_of_system(&system);
    }
    let (night_light, light) = watch::channel(setup.night_light.clone());
    let fixed = get("DOMA_CLOCK").filter(|_| is_virtual);
    let fixed = fixed.and_then(|clock| night::fixed(clock.to_str()?));
    tokio::spawn(night::follow(light, fixed, {
        let news = news.clone();
        move |warmth| drop(news.send(News::Warmth(warmth)))
    }));
    let (clock, wanted) = watch::channel(Clock::default());
    if real {
        let persistent = options.persistent.clone();
        tokio::spawn(clock::follow(wanted, move || {
            clock::region(persistent.clone())
        }));
    }

    let never_away = get("DOMA_AWAY").is_some_and(|when| when == "never");
    let askers = Askers::new(before.awake, {
        let news = news.clone();
        move || drop(news.send(News::Askers))
    });
    // The bus of another desktop has somebody else for this.
    if let Some(bus) = bus.as_ref().filter(|_| real || is_virtual)
        && let Err(e) = within(PATIENCE, awake::serve(bus, &askers)).await
    {
        tracing::warn!("other programs can't keep the computer awake: {e}");
    }
    if let Some(logind) = logind.clone().filter(|_| real) {
        let sleep = news.clone();
        tokio::spawn(logind.follow_what_blocks_sleep(move |blocked| {
            let _ = sleep.send(News::SleepBlocked(blocked));
        }));
    }
    if real {
        let id = get("XDG_SESSION_ID").and_then(|id| id.into_string().ok());
        tokio::spawn(find_power(id, news.clone()));
    } else if is_virtual {
        // What a virtual screen pretends to be. Its brightness is nobody's business.
        follow_batteries(Arc::new(FakePower::pretend()), &news);
        follow_modes(Arc::new(FakeModes::pretend()), &news);
    }
    let mut power = Power::go_on(before.power, Instant::now(), today());
    power.set_wishes(setup.power.clone(), Instant::now());
    power.needs_password(
        !setup.away.never_password,
        !setup.away_on_battery.never_password,
    );
    if let Some(seconds) = get("DOMA_LOW_BATTERY_SECONDS")
        && let Some(seconds) = seconds.to_str().and_then(|seconds| seconds.parse().ok())
    {
        power.answer_within(Duration::from_secs(seconds));
    }

    let profile = get("DOMA_PROFILE").map(PathBuf::from);
    let player: Option<Arc<dyn Player>> = match options.mode {
        // Somebody looks at another desktop in there.
        _ if options.power_button_ends => None,
        Mode::Real => Some(Arc::new(Loudspeaker)),
        Mode::Virtual(_) => Some(Arc::new(SoundNotes(noted))),
        Mode::Window | Mode::Greeter => None,
    };
    if real && player.is_some() {
        tokio::spawn(follow_plugs(news.clone()));
    }
    let root = profile.unwrap_or_else(|| home.join(".config/doma"));
    let state = get("DOMA_STATE")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/state/doma"));
    let folder = doma_profile::local_profile(&root, &state.join("local.toml"))
        .unwrap_or_else(|_| PathBuf::from("/dev/null/doma"));
    let mut sounds = Sounds::new(player, folder);
    sounds.wishes = setup.sounds.clone();
    let warned = power.answer().0.warning.map(|warning| warning.level);

    if real {
        tokio::spawn(async {
            let first =
                async { groups::desktop_goes_first(&surroundings::system_bus().await?).await };
            if let Err(e) = first.await {
                tracing::warn!(
                    "the desktop has to share the processors with everybody else: {e:#}"
                );
            }
        });
    }

    let mut endings = Endings::new()?;
    // Everything that can go wrong on the way here has gone well.
    successor::has_arrived();
    sockets.have_arrived();
    // Only a fresh local login can prove where its listeners came from.
    // A missing broker endpoint must never keep a desktop from starting.
    let mut broker = if real && !goes_on && options.compositor_arguments.is_empty() {
        // SAFETY: the registration exclusively owns the nonblocking listener.
        doma_who::display::listener()
            .ok()
            .and_then(|fd| unsafe { AsyncFd::register(fd) }.ok())
    } else {
        None
    };
    let mut session = Session {
        machine,
        mode: options.mode,
        store: options.store,
        persistent: options.persistent,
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
        next_ticket: before.next_ticket.max(1),
        tokens: HashMap::new(),
        previews: HashMap::new(),
        next_request: 1,
        setup,
        night_light,
        touchpad,
        warmth: None,
        askers,
        sleep_blocked: false,
        plays: false,
        sounds,
        full_screen: false,
        locks_by_hand: false,
        warned,
        power,
        batteries: None,
        modes: None,
        darker: None,
        darkened: before.darkened,
        lid,
        moon_key,
        openers: watch::Sender::new(None),
        is_locked: watch::Sender::new(false),
        asks: None,
        clock,
        no_profile: false,
        bus,
        bus_socket,
        private_bus,
        next: None,
        player: Arc::new(Mutex::new(before.player)),
        logind,
        inhibitor: inhibitor.take(),
        shutdown: shutdown.take(),
        // Otherwise it is held once the compositor is there.
        button,
        power_button_ends: options.power_button_ends,
        never_away,
        woke: None,
        view,
        say,
        tell,
        announced: before.announced,
        finished: None,
    };
    session.take_in(before.launched, before.waiting);
    session.ask_about_openers();

    loop {
        session.settle_power(None);
        session.work_off();
        if let Some((how, error)) = session.finished.take() {
            return session.end(how, error, &mut heard, &mut endings).await;
        }
        if session.may_change(&heard, &asked) {
            session.become_next(&heard, &asked, &mut endings).await;
            continue;
        }
        let deadlines = [session.machine.next_deadline(), session.power.deadline()];
        let deadline = deadlines.into_iter().flatten().min();
        let alarm = async move {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            request = accept_broker(&broker) => match request {
                Ok(peer) => session.offer_display(peer),
                Err(_) => broker = None,
            },
            Some(news) = heard.recv() => session.hear(news),
            Some(Asked { request, caller, answer }) = asked.recv() => match request {
                Wish::Session(request) => session.ask(request, Waiting::Caller(caller, answer)),
                Wish::Power(ask) => session.ask_about_power(ask, answer),
                Wish::Sound(event) => {
                    session.happened(event);
                    let _ = answer.send(Ok(Answer::Done));
                }
                Wish::Hear(event, choice) => {
                    let build = session.view().build.clone();
                    let heard = session.sounds.play(event, &choice, &build);
                    tokio::spawn(async move {
                        let heard = heard.await.map(|()| Answer::Done);
                        let _ = answer.send(heard.map_err(|why| Refusal::new(Code::Failed, why)));
                    });
                }
            },
            Some(tell) = previewed.recv() => session.preview(tell),
            () = endings.next() => session.queue.push_back(Event::EndNow),
            () = alarm => session.queue.push_back(Event::Tick),
        }
    }
}

async fn accept_broker(listener: &Option<AsyncFd<OwnedFd>>) -> std::io::Result<OwnedFd> {
    let Some(listener) = listener else {
        return std::future::pending().await;
    };
    listener
        .async_io(Interest::READABLE, |fd| {
            Ok(rustix::net::accept_with(fd, doma_who::display::FLAGS)?)
        })
        .await
}

/// The signals that ask this process to end.
struct Endings([SignalStream; 3]);

impl Endings {
    fn new() -> Result<Endings> {
        let all = Endings([
            signal(SignalKind::terminate())?,
            signal(SignalKind::interrupt())?,
            signal(SignalKind::hangup())?,
        ]);
        // The session manager before may have held some back.
        process::take_signals();
        Ok(all)
    }

    async fn next(&mut self) {
        let [terminate, interrupt, hang_up] = &mut self.0;
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
            _ = hang_up.recv() => {}
        }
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

/// Looks for what the computer has. Each one says something as soon as it is there, and none waits for another.
async fn find_power(session: Option<String>, news: mpsc::UnboundedSender<News>) {
    let bus = match surroundings::system_bus().await {
        Ok(bus) => bus,
        Err(e) => return tracing::info!("nobody says how much power there is: {e:#}"),
    };
    tokio::join!(
        async { follow_batteries(Arc::new(UPower::start(&bus).await), &news) },
        async { follow_modes(Arc::new(PowerProfiles::start(&bus).await), &news) },
        async {
            let light = SystemBacklight::start(&bus, session.as_deref()).await;
            let _ = news.send(News::Backlight(Arc::new(light)));
        },
    );
}

async fn follow_plugs(news: mpsc::UnboundedSender<News>) {
    let follow = async {
        let mut plugs = Plugs::listen()?;
        while news.send(News::Plug(plugs.next().await?)).is_ok() {}
        std::io::Result::Ok(())
    };
    if let Err(e) = follow.await {
        tracing::warn!("nobody says when a device is plugged in: {e}");
    }
}

fn follow_batteries(batteries: Arc<dyn Batteries>, news: &mpsc::UnboundedSender<News>) {
    let state = batteries.state();
    let _ = news.send(News::Batteries(batteries));
    follow(state, news, News::PowerIs);
}

fn follow_modes(modes: Arc<dyn Modes>, news: &mpsc::UnboundedSender<News>) {
    let state = modes.state();
    let _ = news.send(News::Modes(modes));
    follow(state, news, News::ModesAre);
}

/// Reports what is there now, and every change.
fn follow<S: Clone + Send + Sync + 'static>(
    mut state: watch::Receiver<S>,
    news: &mpsc::UnboundedSender<News>,
    is: fn(S) -> News,
) {
    let news = news.clone();
    tokio::spawn(async move {
        loop {
            let now = state.borrow_and_update().clone();
            if news.send(is(now)).is_err() || state.changed().await.is_err() {
                return;
            }
        }
    });
}

/// The folders in which a session looks for apps, and behind them those with apps from Flathub and from files. Nobody else names
/// these, so the Start menu, Search and everybody else find them here.
fn with_other_sources(folders: String, home: Option<OsString>) -> String {
    let Some(home) = home.map(PathBuf::from).filter(|home| home.is_absolute()) else {
        return folders;
    };
    let mut all: Vec<PathBuf> = std::env::split_paths(&folders).collect();
    for (_, folder) in crate::apps::SOURCES {
        let folder = home.join(folder);
        if !all.contains(&folder) {
            all.push(folder);
        }
    }
    let joined = std::env::join_paths(all).ok();
    joined
        .and_then(|all| all.into_string().ok())
        .unwrap_or(folders)
}

/// Shows a notification of Doma itself. It is in the log all the same.
fn notify(bus: Option<Connection>, title: String, text: String) {
    tracing::warn!("{title}. {text}");
    let Some(bus) = bus else { return };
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

async fn tell_surroundings(mut shared: Shared, mut tasks: mpsc::UnboundedReceiver<Tell>) {
    while let Some(task) = tasks.recv().await {
        match task {
            Tell::Set(variables) => shared.set(&variables).await,
            Tell::Up => shared.desktop_is_up().await,
            Tell::Going => shared.desktop_is_going().await,
            Tell::Separate(app, pid) => {
                let shared = shared.clone();
                tokio::spawn(async move { shared.separate(&app, pid).await });
            }
            Tell::Before(tell) => drop(tell.send(shared.before())),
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
            Say::Power => bus::Session::power_changed(emitter).await,
        };
        if let Err(e) = said {
            tracing::debug!("nobody heard about a change: {e}");
        }
    }
}

/// At its first start, the permission service notes which apps are there already. Those stay as they are, and get no room. That has to
/// be before somebody installs a new one.
async fn begin_with_permissions(bus: Connection) {
    let asked = async {
        doma_bus::PermissionsProxy::new(&bus)
            .await?
            .everywhere()
            .await
    };
    if let Err(why) = asked.await {
        // It starts again with the first app.
        tracing::debug!("nobody notes which apps are there: {why}");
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
                "projection",
                "night-light",
                "open-with",
                "security.default-apps",
                "system.keyboard",
                "keyboard",
                "system.time-zone",
                "system.automatic-time",
                "away",
                "screen-saver",
                "power",
                "mouse",
                "touchpad",
                "trackpoint",
                "sounds",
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

/// Writes down for this computer what the key of the touchpad has done, each time it says something new.
async fn remember_touchpad(bus: Connection, mut touchpad: watch::Receiver<Option<bool>>) {
    while touchpad.changed().await.is_ok() {
        let Some(on) = *touchpad.borrow_and_update() else {
            continue;
        };
        let write = async {
            let profile = doma_bus::ProfileProxy::new(&bus).await?;
            let status: Option<doma_bus::types::Status> =
                serde_json::from_str(&profile.status().await?).ok();
            let here = status.and_then(|status| status.computer);
            let change = doma_profile::Change::Set {
                key: "touchpad.on".into(),
                value: on.into(),
                computers: match here {
                    Some(here) => doma_profile::Computers::Only(vec![here]),
                    None => doma_profile::Computers::All,
                },
            };
            let changes = serde_json::to_string(&[change]).unwrap_or_default();
            profile.apply(&changes).await
        };
        if let Err(error) = within(PATIENCE, write).await {
            tracing::warn!("the touchpad is as before after the next sign-in: {error}");
        }
    }
}

/// Asks the profile service, and falls back to what the running system was built from.
async fn load_setup(bus: Option<Connection>, system: PathBuf) -> Loaded {
    let asked = async {
        let bus = bus.ok_or_else(|| zbus::Error::Failure("no message bus".into()))?;
        let profile = doma_bus::ProfileProxy::new(&bus).await?;
        // With a mistake in the profile, the answer can be the copy of the running system. The clock of that one is older than
        // what counts already.
        let problems = profile.problems().await.unwrap_or_default();
        let is_whole = matches!(problems.as_str(), "" | "[]");
        let setup = profile.setup().await?;
        // Not worth more than a line in the log: what is plugged in shows up anyway.
        let displays = profile.displays().await;
        let displays =
            displays.inspect_err(|e| tracing::warn!("nobody knows where the displays stand: {e}"));
        let projection = profile.projection().await.ok();
        zbus::Result::Ok((setup, displays.ok(), projection, is_whole))
    };
    let problem = match within(PATIENCE, asked).await {
        Ok((json, displays, projection, is_whole)) => match Setup::parse(&json) {
            Ok(mut setup) => {
                if !is_whole {
                    setup.clock = Clock::default();
                }
                setup.displays = displays.and_then(|json| serde_json::from_str(&json).ok());
                setup.projection = projection.and_then(|json| serde_json::from_str(&json).ok());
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

/// On a computer, systemd has the guard running before anybody signs in, and no window starts it (`GuardFiles` in `crates/bus`). A virtual
/// screen has no systemd. If its build has no guard either, everything goes on without.
async fn start_guard(bus: Connection) {
    let start = async {
        let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
        let name = doma_bus::GUARD.bus.try_into()?;
        zbus::Result::Ok(dbus.start_service_by_name(name, 0).await?)
    };
    if let Err(error) = start.await {
        tracing::debug!("this screen has no guard: {error}");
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

    /// Something has happened that has a sound.
    fn happened(&mut self, event: SoundEvent) {
        let view = self.view();
        let (locked, build) = (view.locked, view.build.clone());
        drop(view);
        let around = Around {
            locked,
            full_screen: self.full_screen,
            do_not_disturb: false,
        };
        self.sounds.happened(event, around, &build, Instant::now());
    }

    fn ask(&mut self, request: Request, waiting: Waiting) {
        self.locks_by_hand |= matches!(request, Request::Lock) && self.machine.can_lock();
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.waiting.insert(ticket, waiting);
        self.queue.push_back(Event::Ask { ticket, request });
    }

    fn open_quietly(&mut self, app: String, files: Vec<String>, token: String) {
        let nobody = Waiting::Nobody(format!("\"{app}\" didn't open"));
        let request = Request::Open { app, files, token };
        self.ask(request, nobody);
    }

    fn answer(&mut self, ticket: Ticket, answer: Result<Answer, Refusal>) {
        match (self.waiting.remove(&ticket), answer) {
            (Some(Waiting::Caller(_, caller)), answer) => {
                // The caller may have gone. What it wanted is done all the same.
                let _ = caller.send(answer);
            }
            (Some(Waiting::Carried(caller)), answer) => {
                if let Some(bus) = self.bus.clone() {
                    tokio::spawn(async move {
                        if let Err(e) = caller.answer(&bus, answer).await {
                            tracing::warn!("somebody waits for an answer in vain: {e}");
                        }
                    });
                }
            }
            (Some(Waiting::Nobody(title)), Err(refusal)) if title.is_empty() => {
                tracing::info!("the computer stays awake: {}", refusal.text);
            }
            (Some(Waiting::Nobody(title)), Err(refusal)) => self.notify(title, refusal.text),
            (Some(Waiting::Nobody(_)) | None, _) => {}
        }
    }

    // ---- Another session manager ----

    /// Asks the session manager of the next build whether it can go on from here, if it is another one.
    fn ask_next(&self) -> Option<successor::Asked> {
        let program = successor::other(&self.machine.next_build()?.build)?;
        let asked = self
            .notes(&mut Luggage::default())
            .and_then(|notes| successor::ask(program, &notes, &self.base));
        asked
            .inspect_err(|e| tracing::warn!("no other session manager can take over: {e:#}"))
            .ok()
    }

    /// Whether this process may become the next session manager now: nothing is under way that only this one knows about.
    fn may_change(
        &mut self,
        heard: &mpsc::UnboundedReceiver<News>,
        asked: &mpsc::UnboundedReceiver<Asked>,
    ) -> bool {
        if self.next.is_none() {
            return false;
        }
        if self.machine.next_build().is_none() {
            // It took too long. The other build has been started from here.
            self.next = None;
            return false;
        }
        let known = self.machine.tickets();
        heard.is_empty()
            && asked.is_empty()
            && self.machine.between().is_some()
            && self.waiting.keys().all(|ticket| known.contains(ticket))
    }

    /// Goes on as the next session manager. Returns if there is something to do before, or if it doesn't work.
    async fn become_next(
        &mut self,
        heard: &mpsc::UnboundedReceiver<News>,
        asked: &mpsc::UnboundedReceiver<Asked>,
        endings: &mut Endings,
    ) {
        // The next one gets them.
        process::hold_signals();
        // Nobody would hear the answer. Whoever goes on asks again.
        if let Some(asks) = self.asks.take() {
            asks.abort();
            let _ = asks.await;
        }
        self.try_to_become_next(heard, asked, endings).await;
        process::take_signals();
        self.ask_about_openers();
    }

    async fn try_to_become_next(
        &mut self,
        heard: &mpsc::UnboundedReceiver<News>,
        asked: &mpsc::UnboundedReceiver<Asked>,
        endings: &mut Endings,
    ) {
        let mut systemd_before = BTreeMap::new();
        if self.tell.is_some() {
            let (tell, before) = oneshot::channel();
            self.tell(Tell::Before(tell));
            systemd_before = before.await.unwrap_or_default();
        }
        // Whatever the bus has said already is handled here.
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        let quiet = self
            .bus_socket
            .as_ref()
            .is_none_or(|bus| !process::is_readable(bus));
        if endings.next().now_or_never().is_some() {
            self.queue.push_back(Event::EndNow);
            return;
        }
        if !quiet || !heard.is_empty() || !asked.is_empty() {
            // Not forever.
            self.queue.push_back(Event::Tick);
            return;
        }
        let Some(program) = self.next.take() else {
            return;
        };
        let mut luggage = Luggage::default();
        let problem = match self.notes(&mut luggage) {
            Ok(mut notes) => {
                notes.systemd_before = systemd_before;
                tracing::info!("{} takes over", program.display());
                successor::become_it(&program, &notes, &luggage, &self.base)
            }
            Err(e) => e,
        };
        tracing::warn!("the session manager stays the one from before: {problem:#}");
        self.queue.push_back(Event::StateKept);
    }

    /// Asks before an app takes over a kind of link or file. The desktop around a session in a window does that itself.
    fn ask_about_openers(&mut self) {
        if !matches!(self.mode, Mode::Real | Mode::Virtual(_)) {
            return;
        }
        self.is_locked.send_replace(self.machine.locked());
        let bus = self.bus.clone();
        self.asks = Some(tokio::spawn(takeover::run::follow(
            self.openers.subscribe(),
            self.is_locked.subscribe(),
            self.saved.file("openers.json"),
            self.bus.clone(),
            move |title, text| notify(bus.clone(), title, text),
        )));
    }

    /// Everything that the next session manager has to know. Only between two builds.
    fn notes<'a>(&'a self, luggage: &mut Luggage<'a>) -> Result<Notes> {
        let session = self.machine.between();
        let session = session.context("The desktop isn't being replaced.")?;
        let waits = |(ticket, waiting): (&Ticket, &Waiting)| {
            let (caller, title) = match waiting {
                Waiting::Caller(caller, _) | Waiting::Carried(caller) => {
                    (Some(caller.clone()), String::new())
                }
                Waiting::Nobody(title) => (None, title.clone()),
            };
            Waits {
                ticket: *ticket,
                caller,
                title,
            }
        };
        let text = |argument: &OsString| argument.clone().into_string().ok();
        let arguments: Option<Vec<String>> = self.compositor_arguments.iter().map(text).collect();
        Ok(Notes {
            version: successor::VERSION,
            session,
            mode: successor::Mode {
                window: self.mode == Mode::Window,
                folder: match &self.mode {
                    Mode::Virtual(folder) => Some(folder.clone()),
                    _ => None,
                },
            },
            store: self.store.clone(),
            system: self.system.clone(),
            persistent: self.persistent.clone(),
            compositor_arguments: arguments.context("An option isn't ordinary text.")?,
            journal: journal::in_use(),
            sockets: self.sockets.notes(luggage),
            ready: luggage.maybe(self.ready.as_ref()),
            screen: luggage.maybe(self.screen.as_ref()),
            screen_owner: luggage.maybe(self.screen_owner.as_ref()),
            sleep: luggage.maybe(self.inhibitor.as_ref()),
            shutdown: luggage.maybe(self.shutdown.as_ref()),
            button: luggage.maybe(self.button.as_ref()),
            lid: luggage.maybe(self.lid.descriptor()),
            moon_key: luggage.maybe(self.moon_key.descriptor()),
            bus: luggage.maybe(self.bus_socket.as_ref()),
            bus_guid: match &self.bus {
                Some(bus) => bus.server_guid().to_string(),
                None => String::new(),
            },
            private_bus: self.private_bus.clone(),
            variables: self.variables.clone(),
            systemd_before: BTreeMap::new(),
            announced: self.announced,
            launched: self.launched.clone().into_iter().collect(),
            waiting: self.waiting.iter().map(waits).collect(),
            next_ticket: self.next_ticket,
            setup: self.setup.clone(),
            awake: self.askers.all(),
            keyboard: self.keyboard.clone(),
            player: self.player.lock().ok().and_then(|player| player.clone()),
            power: self.power.notes(Instant::now()),
            darkened: match &self.darker {
                Some(darker) => darker.darkened(),
                None => self.darkened.clone(),
            },
            program: std::env::current_exe().ok(),
            luggage: luggage.numbers(),
        })
    }

    /// The programs that the session manager before has started, and whoever waits for an answer from it.
    fn take_in(&mut self, launched: BTreeMap<u32, String>, waiting: Vec<Waits>) {
        let plan = self.machine.plan().clone();
        let parts: Vec<_> = self
            .machine
            .runs()
            .map(|(run, part)| (run, part.clone()))
            .collect();
        for (Running { instance, pid }, part) in parts {
            let start = Start {
                instance,
                part,
                plan: plan.clone(),
                locked: false,
                without_state: false,
                files: Vec::new(),
                token: String::new(),
            };
            self.children.insert(
                instance,
                Child {
                    start,
                    display: None,
                    pid: Some(pid),
                    ready: None,
                    by_bus: false,
                    watcher: None,
                },
            );
            self.watch_again(pid);
        }
        for pid in launched.keys() {
            process::is_no_part(*pid);
            self.watch_again(*pid);
        }
        self.launched = launched.into_iter().collect();
        for Waits {
            ticket,
            caller,
            title,
        } in waiting
        {
            let waiting = match caller {
                Some(caller) => Waiting::Carried(caller),
                None => Waiting::Nobody(title),
            };
            self.waiting.insert(ticket, waiting);
        }
    }

    fn watch_again(&self, pid: u32) {
        match process::watch(pid) {
            Some(end) => self.watch(Started { pid, end }),
            None => drop(self.news.send(News::Ended(pid))),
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
            Effect::End { pid } => process::signal(pid, Signal::Kill),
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
                let asked = self.ask_next();
                let next = self.machine.next_build().cloned();
                self.beside(async move {
                    let work = move || {
                        let result = if going_back {
                            saved.bring_back()
                        } else {
                            saved.keep()
                        };
                        saved.follow_names(next.iter().flat_map(|plan| plan.names()));
                        result
                    };
                    match tokio::task::spawn_blocking(work).await {
                        Ok(Ok(())) => {}
                        // A copy is a precaution. The state itself is still in its place.
                        Ok(Err(e)) => tracing::warn!("{e:#}"),
                        Err(e) => tracing::warn!("{e}"),
                    }
                    News::Kept(match asked {
                        Some(asked) => asked.agrees().await,
                        None => None,
                    })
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
                self.is_locked.send_replace(locked);
                self.view().locked = locked;
                let _ = self.say.send(Say::Locked);
                match std::mem::take(&mut self.locks_by_hand) {
                    _ if !locked => self.happened(SoundEvent::Unlocked),
                    true => self.happened(SoundEvent::Locked),
                    false => {}
                }
                if let Some(logind) = self.logind.clone() {
                    tokio::spawn(async move { logind.set_locked(locked).await });
                }
            }
            Effect::IdleChanged(idle) => {
                if let Some(logind) = self.logind.clone() {
                    tokio::spawn(async move { logind.set_idle(idle).await });
                }
            }
            Effect::BuildChanged(build) => {
                tracing::info!("the desktop runs from {}", build.display());
                self.view().build = build;
                let _ = self.say.send(Say::Build);
            }
            Effect::Notice { title, text } => self.notify(title, text),
            Effect::Ending { asked } => {
                if let Some(bus) = self.bus.clone() {
                    tokio::spawn(async move {
                        if let Ok(profile) = doma_bus::ProfileProxy::new(&bus).await {
                            let _ = profile.signing_out().await;
                        }
                    });
                }
                if asked {
                    self.happened(SoundEvent::Leave);
                }
                self.tell(Tell::Going);
                // Before the first part goes, so that nobody sees the desktop fall apart.
                if let Some((_, link)) = &self.link {
                    link.send(&ToCompositor::Stay);
                }
                for pid in self.launched.keys() {
                    process::signal_group(*pid, Signal::Terminate);
                }
            }
            Effect::Finished { how, error } => self.finished = Some((how, error)),
        }
    }

    /// Tells the owner something, as a notification and in the log.
    fn notify(&self, title: String, text: String) {
        let bus = self.bus.clone().filter(|_| self.mode != Mode::Window);
        notify(bus, title, text);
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
                display: None,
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
            rank: Rank::of(role),
        })
        .with_context(|| format!("{} can't be started.", part.program.display()))?;
        let pid = started.pid;
        let display = if role == Role::Compositor
            && self.mode == Mode::Real
            && has_proxy
            && part.ready == ReadyWhen::Line
            && part
                .arguments
                .windows(2)
                .any(|pair| pair == ["--wayland-fd", "{wayland-fd}"])
            && part
                .arguments
                .windows(2)
                .any(|pair| pair == ["--desktop-fd", "{desktop-fd}"])
            && doma_who::is_installed(&start.plan.build)
        {
            sockets::Display::started(&self.sockets, &started.end)
        } else {
            None
        };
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
            child.display = display;
            child.ready = ready;
            child.watcher = watcher;
        }

        if role == Role::Compositor {
            match Link::connect(self.sockets.desktop.path(), readable(&self.news)) {
                Ok(link) => {
                    self.link = Some((instance, link));
                    self.power.lid_is(None);
                    self.full_screen = false;
                    if self.lid.descriptor().is_some() {
                        self.look_after_a_while();
                    }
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
                            what: ["lock", "shortcuts", "lid", "full-screen"]
                                .map(Into::into)
                                .into(),
                        },
                    );
                    // The layouts are among its options. How the keys behave is not.
                    if self.keyboard.keys.is_some() {
                        self.send_keyboard();
                    }
                    self.send_shortcuts();
                    self.send_displays();
                    self.send_pointing();
                    self.hold_the_power_button();
                    if self.warmth.is_some() {
                        self.send_warmth();
                    }
                    self.send_away();
                    self.send_awake();
                }
                Err(e) => tracing::error!("the session can't talk to the compositor: {e}"),
            }
        }
        Ok(pid)
    }

    fn offer_display(&self, peer: OwnedFd) {
        if let Some(instance) = self.machine.running_compositor()
            && self.link.as_ref().is_some_and(|(of, _)| *of == instance)
            && let Some(display) = self
                .children
                .get(&instance)
                .and_then(|child| child.display.as_ref())
            && let Some(pins) = display.pins(&self.sockets)
        {
            // One nonblocking reply. There is no command or launch request
            // to parse, and losing the peer only cancels this handoff.
            let _ = doma_who::display::to_root(peer.as_fd(), pins);
        }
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
            // The next one is usually there in a moment.
            let holds = [&self.lid, &self.moon_key].map(Hold::descriptor);
            if self.button.is_some() || holds.iter().any(Option::is_some) {
                self.look_after_a_while();
            }
            self.tokens.clear();
            self.previews.clear();
        }
        self.queue.push_back(Event::Exited { instance, exit });
    }

    /// Gives back to logind what no compositor watches by then.
    fn look_after_a_while(&self) {
        self.beside(async {
            tokio::time::sleep(NEXT_WITHIN).await;
            News::StillNoCompositor
        });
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
            let event = match serde_json::from_str::<Ready>(&line) {
                Ok(Ready {
                    failed: Some(text), ..
                }) => Event::GivesUp { instance, text },
                Ok(Ready { x11, retires, .. }) => {
                    if retires {
                        self.queue.push_back(Event::CanRetire { instance });
                    }
                    Event::Ready { instance, x11 }
                }
                Err(e) => Event::GivesUp {
                    instance,
                    text: format!("Its ready line can't be read: {e}."),
                },
            };
            self.queue.push_back(event);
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
            Ok(FromCompositor::Sleep) => self.sleep_if_it_is_silent(),
            Ok(FromCompositor::LockScreenStuck { pid }) => {
                self.queue.push_back(Event::LockScreenStuck { pid });
            }
            Ok(FromCompositor::Touchpad { on }) => {
                self.tell_taskbar(format!("touchpad-{}", if on { "on" } else { "off" }));
                // The switch in Mouse Properties says the same from now on, also after the next sign-in.
                if let Some(pointing) = &mut self.setup.pointing
                    && pointing.touchpad != on
                {
                    pointing.touchpad = on;
                    self.touchpad.send_replace(Some(on));
                }
            }
            Ok(FromCompositor::Lid { alone, .. }) => self.power.lid_is(Some(Lid { alone })),
            Ok(FromCompositor::FullScreen { on }) => self.full_screen = on,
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
                if let Some(waiting) = self.previews.remove(&request) {
                    let why = message.clone().unwrap_or_default();
                    let _ = waiting.send(if ok { Ok(()) } else { Err(why) });
                }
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
                .map(|(keys, action)| Keys {
                    id: keys.clone(),
                    keys: keys.clone(),
                    locks: *action == Action::Do("lock".into()) && self.machine.can_lock(),
                    // The lock screen asks what to do. It doesn't know what else the owner may want.
                    always: *action == Action::Do("power-button".into())
                        && self.power.power_button() != PowerAction::Ask,
                })
                .collect();
            link.send(&ToCompositor::SetShortcuts { list });
        }
    }

    fn send_keyboard(&self) {
        if let Some((_, link)) = &self.link {
            link.send(&ToCompositor::SetKeyboard {
                layouts: self.keyboard.layouts.clone(),
                variants: self.keyboard.variants.clone(),
                keys: self.keyboard.keys.clone(),
            });
        }
    }

    fn send_displays(&mut self) {
        let displays = self.setup.displays.clone().unwrap_or_default();
        let projection = self.setup.projection.clone();
        let nothing =
            displays.is_empty() && projection.as_ref().is_none_or(|known| known.is_empty());
        if let Some((_, link)) = self.link.as_ref().filter(|_| !nothing) {
            let request = self.next_request;
            self.next_request += 1;
            link.send(&ToCompositor::SetDisplays {
                request,
                displays,
                projection,
            });
        }
    }

    fn send_pointing(&self) {
        let Some((_, link)) = &self.link else { return };
        let pointing = self.setup.pointing.map(serde_json::to_value);
        if let Some(Ok(serde_json::Value::Object(pointing))) = pointing {
            link.send(&ToCompositor::SetPointing { pointing });
        }
    }

    /// For apps that draw the pointer themselves. The compositor and whoever asks it for a pointer know it already.
    fn tell_pointer_size(&mut self, before: Option<u32>, first: bool) {
        let Some(size) = self.setup.pointing.map(|now| now.pointer_size) else {
            return;
        };
        // A session in a window is a guest, and the desktop around it has its own pointers.
        if self.tell.is_none() || !first && before == Some(size) {
            return;
        }
        // Without it, X11 apps choose one that fits the display, and that isn't worse than the usual one.
        let is_usual = size == pointers::USUAL && !self.variables.contains_key(pointers::VARIABLE);
        if !is_usual {
            let said = size.to_string();
            self.variables.insert(pointers::VARIABLE.into(), said);
            self.tell(Tell::Set(self.variables.clone()));
        }
        let bus = self.bus.clone().filter(|_| !first);
        tokio::spawn(pointers::tell(size, self.environment(), bus));
    }

    fn send_warmth(&self) {
        if let Some((_, link)) = &self.link {
            link.send(&ToCompositor::NightLight {
                warmth: self.warmth,
            });
        }
    }

    // ---- When nobody is there ----

    /// Tells the compositor, which has the clock, after how long what happens.
    fn send_away(&mut self) {
        let locks_with_sleep = self.locks_with_sleep();
        self.machine.lock_with_sleep(locks_with_sleep);
        let Some((_, link)) = &self.link else {
            return;
        };
        let mut away = match self.power.on_battery() {
            true => self.setup.away_on_battery,
            false => self.setup.away,
        };
        // The session in a window belongs to somebody who is busy with another desktop, a preview to somebody who doesn't know
        // its password, and before the sign-in there is nothing to lock.
        let is_guest = matches!(self.mode, Mode::Window | Mode::Greeter) || self.power_button_ends;
        if is_guest || self.never_away {
            away = Away::default();
        }
        if !self.machine.can_lock() {
            // Nothing could draw the picture, and nothing could open the session again.
            (away.picture, away.password) = (None, None);
        }
        link.send(&ToCompositor::Away {
            picture: away.picture,
            password: away.password,
            displays_off: away.displays_off,
            sleep: away.sleep,
            // As before every sleep, see `Event::SleepComing`.
            after_sleep: matches!(self.mode, Mode::Real)
                && self.machine.can_lock()
                && locks_with_sleep,
        });
    }

    /// Whether the password is needed after sleeping. Not if the owner has turned it off, for everything that this computer can
    /// run from: whoever wants it on battery doesn't want a laptop that was closed at the desk and opened by somebody else on a
    /// train. A profile that nobody can read turns nothing off.
    fn locks_with_sleep(&self) -> bool {
        let off_on_battery = !self.power.has_battery() || self.setup.away_on_battery.never_password;
        !(self.setup.away.never_password && off_on_battery)
    }

    /// Shows the picture of the lock screen at once. It takes away what is on the displays and nothing else: the first touch brings
    /// that back, without a password.
    fn preview(&mut self, tell: oneshot::Sender<Result<(), String>>) {
        let Some((_, link)) = self.link.as_ref().filter(|_| self.machine.can_lock()) else {
            let _ = tell.send(Err("Nothing here can show the screen saver.".into()));
            return;
        };
        let request = self.next_request;
        self.next_request += 1;
        self.previews.insert(request, tell);
        link.send(&ToCompositor::Preview { request });
    }

    fn send_awake(&self) {
        if let Some((_, link)) = &self.link {
            link.send(&ToCompositor::KeepAwake {
                displays: self.askers.wants(What::Everything) || self.power.stays_awake(),
                sleep: self.askers.wants(What::Sleep) || self.sleep_blocked || self.plays,
            });
        }
    }

    /// Nobody has been there for long enough. Whether something plays is only asked now: until here it didn't matter.
    fn sleep_if_it_is_silent(&mut self) {
        if self.logind.is_none() {
            tracing::info!("nobody is there, and this session has no computer that could sleep");
            return;
        }
        let news = self.news.clone();
        tokio::spawn(async move {
            let playing = Playing::look().await.filter(Playing::now);
            let _ = news.send(News::Plays(playing.is_some()));
            if let Some(playing) = playing {
                playing.silence().await;
                let _ = news.send(News::Plays(false));
            }
        });
    }

    // ---- Power ----

    /// Does what follows from everything that is known about power now. `asker` hears how that went.
    fn settle_power(&mut self, mut asker: Option<(Ask, Answers)>) {
        for order in self.power.settle(Instant::now()) {
            match order {
                Order::Tell => {
                    let (power, due) = self.power.answer();
                    let level = power.warning.as_ref().map(|warning| warning.level);
                    if std::mem::replace(&mut self.warned, level) != level && level.is_some() {
                        self.happened(SoundEvent::BatteryLow);
                    }
                    let mut view = self.view();
                    let same = view.power.awake == power.awake;
                    (view.power, view.due) = (power, due);
                    drop(view);
                    if !same {
                        self.send_awake();
                    }
                    let _ = self.say.send(Say::Power);
                }
                // Whoever is there had a minute to stay on, and a battery doesn't wait for a program that asks to wait.
                Order::Leave(how) => {
                    let request = Request::Leave { how, anyway: true };
                    let ups = self
                        .power
                        .answer()
                        .0
                        .warning
                        .is_some_and(|warning| warning.ups);
                    let reason = if ups {
                        "The UPS is nearly empty"
                    } else {
                        "The battery is nearly empty"
                    };
                    let nobody = Waiting::Nobody(reason.into());
                    self.ask(request, nobody);
                }
                Order::Lid(action) => self.do_it(action),
                Order::LimitCharging(on) => {
                    if let Some(batteries) = self.batteries.clone() {
                        let ask = async move { batteries.limit_charging(on).await };
                        self.order_from_computer(ask, asker.take());
                    }
                }
                Order::Run(mode) => {
                    if let Some(modes) = self.modes.clone() {
                        let ask = async move { modes.choose(mode).await };
                        self.order_from_computer(ask, asker.take());
                    }
                }
            }
        }
        if let Some((_, answer)) = asker {
            let _ = answer.send(Ok(Answer::Done));
        }
        if let (Some(darker), Some(wanted)) = (&self.darker, self.power.is_darker()) {
            darker.set(wanted);
        }
        // A new compositor is about to say how the lid is. If it doesn't, see `News::StillNoCompositor`.
        if let Some(wanted) = self.power.holds_the_lid() {
            self.hold(Held::Lid, wanted);
        }
        self.hold(Held::MoonKey, self.power.holds_the_moon_key());
    }

    fn order_from_computer(
        &self,
        ask: impl Future<Output = doma_platform::Result<()>> + Send + 'static,
        asker: Option<(Ask, Answers)>,
    ) {
        let news = self.news.clone();
        tokio::spawn(async move {
            let result = ask.await;
            if let Err(e) = &result {
                tracing::warn!("the computer refuses something about its power: {e}");
            }
            let Some((ask, answer)) = asker else {
                return;
            };
            if result.is_err() {
                let _ = news.send(News::Refused(ask));
            }
            let refusal = |e: doma_platform::Error| Refusal::new(Code::Failed, e.to_string());
            let _ = answer.send(result.map(|()| Answer::Done).map_err(refusal));
        });
    }

    fn ask_about_power(&mut self, ask: Ask, answer: Answers) {
        match self.power.ask(ask, Instant::now(), today()) {
            Ok(()) => self.settle_power(Some((ask, answer))),
            Err(refusal) => drop(answer.send(Err(refusal))),
        }
    }

    /// Has logind leave something to the session, or not any longer. It goes back at once.
    fn hold(&mut self, key: Held, wanted: bool) {
        let Some(logind) = self.logind.clone().filter(|_| self.mode == Mode::Real) else {
            return;
        };
        let there = self.link.is_some();
        let hold = self.held(key);
        match hold {
            Hold::Free if wanted && there => {
                *hold = Hold::Asked;
                self.beside(async move { News::Holds(key, logind.hold(key).await) });
            }
            Hold::Asked | Hold::Held(_) if !wanted => *hold = Hold::Free,
            _ => {}
        }
    }

    fn held(&mut self, key: Held) -> &mut Hold {
        match key {
            Held::Lid => &mut self.lid,
            Held::MoonKey | Held::PowerButton => &mut self.moon_key,
        }
    }

    /// What the owner has chosen for a button, the key with the moon or the lid.
    fn do_it(&mut self, action: PowerAction) {
        match action {
            PowerAction::Ask => self.ask_what_to_do(),
            PowerAction::Sleep => {
                let how = How::Sleep;
                let nobody = Waiting::Nobody("The computer stays awake".into());
                self.ask(Request::Leave { how, anyway: false }, nobody);
            }
            PowerAction::Lock => self.act("lock"),
            PowerAction::ShutDown => self.turn_off(),
            PowerAction::Nothing => {}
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
                self.woke = Some(Instant::now());
                self.power.has_woken(Instant::now(), today());
                if let Some(logind) = self.logind.clone() {
                    self.beside(async move {
                        News::Inhibitor(logind.delay("sleep", "The screen has to be locked").await)
                    });
                }
            }
            News::Inhibitor(inhibitor) => self.inhibitor = inhibitor,
            // The compositor may have gone since.
            News::Button(button) => self.button = button.filter(|_| self.link.is_some()),
            // A button that does nothing would be worse than one that doesn't ask.
            News::StillNoCompositor if self.link.is_none() => {
                self.power.lid_is(None);
                (self.lid, self.moon_key) = (Hold::Free, Hold::Free);
                self.button = None;
            }
            // An older one doesn't say how the lid is.
            News::StillNoCompositor if self.power.holds_the_lid().is_none() => {
                self.lid = Hold::Free;
            }
            News::StillNoCompositor => {}
            News::Holds(key, held) => {
                let hold = self.held(key);
                // Something else can be wanted by now.
                if let (Hold::Asked, Some(held)) = (&hold, held) {
                    *hold = Hold::Held(held);
                }
            }
            News::NobodyAsks => self.turn_off(),
            News::Warmth(warmth) => {
                self.warmth = warmth;
                self.send_warmth();
            }
            News::Askers => self.send_awake(),
            News::Plug(plug) => {
                if self.woke.is_none_or(|woke| woke.elapsed() >= COME_BACK) {
                    self.happened(match plug {
                        Plug::In => SoundEvent::Plugged,
                        Plug::Out => SoundEvent::Unplugged,
                    });
                }
            }
            News::SleepBlocked(blocked) => {
                self.sleep_blocked = blocked;
                self.send_awake();
            }
            // It is silent, and has been since it was time to sleep.
            News::Plays(false) if !self.plays => {
                let request = Request::Leave {
                    how: How::Sleep,
                    anyway: false,
                };
                self.ask(request, Waiting::Nobody(String::new()));
            }
            // The compositor counts again from the moment when it stops.
            News::Plays(plays) => {
                self.plays = plays;
                self.send_awake();
            }
            News::Batteries(batteries) => self.batteries = Some(batteries),
            News::Modes(modes) => self.modes = Some(modes),
            News::Backlight(light) => {
                self.darker = Some(Darker::start(light, self.darkened.take()));
            }
            News::PowerIs(state) => {
                let kind = |power: &Power| (power.on_battery(), power.has_battery());
                let before = kind(&self.power);
                self.power.computer_is(state);
                if kind(&self.power) != before {
                    self.send_away();
                }
            }
            News::ModesAre(modes) => self.power.modes_are(modes),
            News::Refused(ask) => self.power.take_back(ask),
            News::ProfileChanged { ours } => {
                // A profile that has just been created is new as a whole.
                if ours || self.no_profile {
                    self.load_setup(false);
                }
            }
            News::Setup { loaded, first } => self.set_up(*loaded, first),
            News::Kept(Some(program)) if self.machine.next_build().is_some() => {
                self.next = Some(program);
            }
            News::Kept(_) => self.queue.push_back(Event::StateKept),
            News::Found {
                ticket,
                app,
                token,
                launches,
            } => {
                // Nobody types in a terminal that a program has opened, until the owner does. So nothing in there counts as typed.
                let is_asked = match self.waiting.get(&ticket) {
                    Some(Waiting::Caller(caller, _) | Waiting::Carried(caller)) => {
                        !caller.is_program
                    }
                    _ => true,
                };
                let rank = if is_asked { Rank::App } else { Rank::Unasked };
                let answer = launches
                    .and_then(|launches| self.launch(&app, &token, launches, rank))
                    .map(Answer::Pid)
                    .map_err(|text| Refusal::new(Code::NotFound, text));
                self.answer(ticket, answer);
            }
            News::Answered(ticket, answer) => self.answer(ticket, answer),
            News::Open { app, files, token } => self.open_quietly(app, files, token),
            News::ForKey(Some(app)) => self.open_with_token(app, Vec::new()),
            News::Ejected(Ok(())) => {}
            News::Ejected(Err(why)) => self.notify("The disc didn't come out".into(), why),
            News::ForKey(None) => tracing::info!("there is no app for the key that was pressed"),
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
                loaded: Box::new(load_setup(bus, system).await),
                first,
            }
        });
    }

    fn set_up(&mut self, loaded: Loaded, first: bool) {
        self.no_profile = matches!(loaded, Loaded::None);
        // Only this one, for the same reason as in `load_setup`.
        if let Loaded::Profile(setup) = &loaded {
            self.clock.send_if_modified(|now| {
                let changed = *now != setup.clock;
                now.clone_from(&setup.clock);
                changed
            });
        }
        let has_said = matches!(loaded, Loaded::Profile(_) | Loaded::Recorded(_));
        let setup = match loaded {
            Loaded::Profile(setup) => setup,
            Loaded::None => {
                let plan = self.machine.plan();
                let has_welcome = plan
                    .parts
                    .iter()
                    .any(|part| part.role == Role::App && part.name == "welcome");
                if first && has_welcome {
                    self.open_quietly("welcome".into(), Vec::new(), String::new());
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
        let mut before = std::mem::replace(&mut self.setup, setup);
        self.sounds.wishes = self.setup.sounds.clone();
        if first {
            self.happened(SoundEvent::Start);
        }
        let button = self.power.power_button();
        self.power
            .set_wishes(self.setup.power.clone(), Instant::now());
        self.power.needs_password(
            !self.setup.away.never_password,
            !self.setup.away_on_battery.never_password,
        );
        // Without a profile, whatever is there stays.
        if has_said {
            self.openers.send_replace(Some(Wishes {
                places: self.places(),
                open_with: self.setup.open_with.clone(),
                apps: self.setup.apps.clone(),
                asks: self.setup.default_apps,
                environment: self.environment(),
            }));
        }
        if self.setup.shortcuts != before.shortcuts || self.power.power_button() != button {
            self.send_shortcuts();
        }
        if self.setup.displays.is_none() {
            self.setup.displays = before.displays.take();
            self.setup.projection = before.projection.take();
        } else if self.setup.displays != before.displays
            || self.setup.projection != before.projection
        {
            self.send_displays();
        }
        // The system still has the old layouts until its next version is there. This session needn't wait for that.
        if let Some(keyboard) = self.setup.keyboard.clone().filter(|k| *k != self.keyboard) {
            self.keyboard = keyboard;
            self.send_keyboard();
        }
        if self.setup.pointing != before.pointing {
            self.send_pointing();
        }
        self.tell_pointer_size(before.pointing.map(|before| before.pointer_size), first);
        let away = |setup: &Setup| (setup.away, setup.away_on_battery);
        if away(&self.setup) != away(&before) {
            self.send_away();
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
                    Action::Open(app) => self.open_quietly(app, Vec::new(), String::new()),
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
        let harmless = matches!(&action, Some(Action::Do(what)) if setup::is_harmless(what));
        if self.machine.locked() && !harmless {
            match &action {
                // The lock screen asks itself. If the owner wants the question and it comes here, there is no lock screen.
                Some(Action::Do(what)) if what == "power-button" => {
                    match self.power.power_button() {
                        PowerAction::Ask => self.turn_off(),
                        _ => self.power_button(),
                    }
                }
                // Nobody could ask.
                Some(Action::Do(what))
                    if what == "moon-key" && self.power.moon_key() != PowerAction::Ask =>
                {
                    self.moon_key();
                }
                _ => {}
            }
            return;
        }
        match action {
            Some(Action::Do(what)) if what == "project" && !setup::is_held(id) => {
                self.act("project-stays")
            }
            Some(Action::Do(what)) => self.act(&what),
            Some(Action::Run(command)) => self.run_command(&command),
            Some(Action::Open(app)) => self.open_with_token(app, Vec::new()),
            None => tracing::debug!("nobody knows the shortcut {id}"),
        }
    }

    /// Something that Doma does itself.
    fn act(&mut self, what: &str) {
        let to_window = match what {
            "nothing" => return,
            "touchpad" | "touchpad-on" | "touchpad-off" => {
                let on = match what {
                    "touchpad" => None,
                    what => Some(what == "touchpad-on"),
                };
                if let Some((_, link)) = &self.link {
                    link.send(&ToCompositor::Touchpad { on });
                }
                return;
            }
            what if apps::Kind::named(what).is_some() => {
                if let Some(kind) = apps::Kind::named(what) {
                    self.open_for_key(kind);
                }
                return;
            }
            what if what.starts_with("settings/") => {
                self.open_with_token("settings".into(), vec![format!("doma:{what}")]);
                return;
            }
            "eject" => {
                self.beside(async { News::Ejected(media::eject_disc().await) });
                return;
            }
            "power-button" => {
                self.power_button();
                return;
            }
            "moon-key" => {
                self.moon_key();
                return;
            }
            // The taskbar has the list of what was missed, the box with what helps when nothing else works, and the list with
            // what several displays can show. It stays open if nothing is held that could be let go.
            "notifications" | "ctrl-alt-del" | "project" | "project-stays" => {
                self.tell_taskbar(what.to_owned());
                return;
            }
            what if setup::is_for_the_computer(what) => {
                self.tell_taskbar(what.to_owned());
                return;
            }
            what if media::order(what).is_some() => {
                self.tell_player(what);
                return;
            }
            "lock" => {
                let nobody = Waiting::Nobody("The screen isn't locked".into());
                self.ask(Request::Lock, nobody);
                return;
            }
            "snip" => {
                self.open_with_token("snipping".into(), vec!["doma:snipping/area".into()]);
                return;
            }
            // The portal can already take pictures for apps, and says itself how it went.
            "screenshot" => {
                let launch = Launch {
                    program: self.machine.plan().build.join("bin/doma-portal"),
                    arguments: vec!["picture".into()],
                    folder: None,
                    id: None,
                    room: None,
                };
                if let Err(text) = self.launch("picture", "", vec![launch], Rank::App) {
                    self.notify("No picture was taken".into(), text);
                }
                return;
            }
            "close-window" => "close",
            "minimize-window" => "minimize",
            "maximize-window" => "maximize",
            "next-window" => "activate",
            "other-display" => "other-display",
            _ => {
                self.notify(
                    "Nothing happened".into(),
                    format!("This version of Doma can't do \"{what}\" yet."),
                );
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

    /// Opens an app in front of everything, because somebody has just asked for it.
    fn open_with_token(&mut self, app: String, files: Vec<String>) {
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
                files,
                token: token.ok().and_then(Result::ok).unwrap_or_default(),
            }
        });
    }

    /// A key for a kind of app. Without such an app nothing happens: the person can't do anything about it with this key.
    fn open_for_key(&self, kind: apps::Kind) {
        let (places, chosen) = (self.places(), self.setup.open_with.clone());
        self.beside(async move {
            let find = move || apps::of_kind(kind, &places, &chosen);
            let found = tokio::task::spawn_blocking(find).await;
            News::ForKey(found.unwrap_or_default())
        });
    }

    fn tell_player(&self, what: &str) {
        let (Some(bus), Some(order)) = (self.bus.clone(), media::order(what)) else {
            return;
        };
        let player = self.player.clone();
        tokio::spawn(async move {
            if let Err(error) = media::tell(bus, order, player).await {
                tracing::warn!("no player did {order:?}: {error}");
            }
        });
    }

    fn hold_the_power_button(&self) {
        if let Some(logind) = self
            .logind
            .clone()
            .filter(|_| !self.power_button_ends && self.button.is_none())
        {
            self.beside(async move { News::Button(logind.hold(Held::PowerButton).await) });
        }
    }

    /// Whether a key that was pressed now has just woken the computer, and means nothing else.
    fn has_just_woken(&self) -> bool {
        self.woke.is_some_and(|woke| woke.elapsed() < WAKES)
    }

    fn power_button(&mut self) {
        if !self.has_just_woken() {
            self.do_it(self.power.power_button());
        }
    }

    /// To sleep is what logind does with this key itself, as long as nobody holds it.
    fn moon_key(&mut self) {
        let action = self.power.moon_key();
        if action != PowerAction::Sleep && !self.has_just_woken() {
            self.do_it(action);
        }
    }

    /// The taskbar asks what the computer should do. If it doesn't answer, the computer turns off, as any computer does.
    fn ask_what_to_do(&mut self) {
        let Some(bus) = self.bus.clone() else {
            return self.turn_off();
        };
        let news = self.news.clone();
        tokio::spawn(async move {
            if let Err(why) = tell_taskbar(&bus, "power-button").await {
                tracing::warn!("nobody asks what the computer should do: {why}");
                let _ = news.send(News::NobodyAsks);
            }
        });
    }

    fn turn_off(&mut self) {
        let nobody = Waiting::Nobody("The computer stays on".into());
        let request = Request::Leave {
            how: How::ShutDown,
            anyway: false,
        };
        self.ask(request, nobody);
    }

    fn tell_taskbar(&self, what: String) {
        let Some(bus) = self.bus.clone() else {
            return;
        };
        tokio::spawn(async move {
            if let Err(why) = tell_taskbar(&bus, &what).await {
                tracing::warn!("the key for {what} did nothing: {why}");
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

    fn launch(
        &mut self,
        app: &str,
        token: &str,
        launches: Vec<Launch>,
        rank: Rank,
    ) -> Result<u32, String> {
        let mut environment = self.environment();
        if !token.is_empty() {
            environment.insert("XDG_ACTIVATION_TOKEN".into(), token.into());
        }
        let mut first = None;
        let doma_room = self.machine.plan().build.join("bin/doma-room");
        for launch in launches {
            // If the room fails, it says so itself, and the app doesn't start.
            let launch = launch
                .in_room(&doma_room)
                .map_err(|why| format!("\"{app}\" can't be opened. {why}"))?;
            // By this, the portal knows whose the process is.
            let id = launch.id.unwrap_or_else(|| app.to_owned());
            let folder = launch.folder.as_deref().unwrap_or(self.folder());
            let started = process::start(&Program {
                path: &launch.program,
                arguments: &launch.arguments,
                environment: &environment,
                folder,
                descriptors: &[],
                belongs_to_us: false,
                rank,
            })
            .map_err(|e| format!("\"{app}\" can't be started: {e}."))?;
            let pid = started.pid;
            self.watch(started);
            self.launched.insert(pid, app.to_owned());
            self.tell(Tell::Separate(id, pid));
            first.get_or_insert(pid);
        }
        first.ok_or_else(|| format!("\"{app}\" can't be started."))
    }

    fn run_command(&mut self, command: &str) {
        let launch = Launch {
            program: "/bin/sh".into(),
            arguments: vec!["-c".into(), command.into()],
            folder: None,
            id: None,
            room: None,
        };
        if let Err(text) = self.launch("command", "", vec![launch], Rank::App) {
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
        let mut places = Places::from_environment(get, &self.home);
        // Terminal comes with the build and starts as any other app, also where no system has installed it.
        let build = &self.machine.plan().build;
        places.data.push(build.join("share"));
        places.programs.push(build.join("bin"));
        places.build = Some(build.clone());
        places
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
        endings: &mut Endings,
    ) -> Result<()> {
        if let Some(darker) = self.darker.take() {
            darker.end().await;
        }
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
        self.sounds.finish().await;
        if self.tell.is_some() {
            let (done, restored) = oneshot::channel();
            self.tell(Tell::Restore(done));
            // Each of the few calls has its own time limit. This one is for all of them.
            let _ = tokio::time::timeout(3 * PATIENCE, restored).await;
        }
        if matches!(self.mode, Mode::Real) && !matches!(how, How::Restart | How::ShutDown) {
            let stays = match std::env::current_exe() {
                Ok(program) => groups::stay_for_tabs(&program, &self.base).await,
                Err(e) => Err(e.into()),
            };
            if let Err(e) = stays {
                tracing::warn!("what still runs in Terminal ends with this session: {e:#}");
            }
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
            let _ = tokio::time::timeout(DOWN_WITHIN, endings.next()).await;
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

/// Makes the folders and the environment of a virtual screen, and starts its message bus. That serves as session and as system
/// bus, so nothing in there reaches the computer.
async fn start_bus(
    folder: &Path,
    build: &Path,
    environment: &mut Environment,
) -> Result<PrivateBus> {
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
    // What `/nix/store` and the owner's links to sets of apps are on a real computer. Only the stand-ins for tests put
    // something there. Whoever compares paths in the store has them without links on the way.
    let store = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
    environment.insert("DOMA_STORE".into(), store.join("store").into());
    let apps = folder.join("apps");
    environment.insert("DOMA_APPS".into(), apps.clone().into());
    let present = apps.join("profile");
    let list = |folders: Vec<PathBuf>| {
        std::env::join_paths(folders)
            .context("The folder of a virtual screen has to have an ordinary name.")
    };
    // Its programs come last, or an app called `bash` would be the shell of this screen.
    let programs = environment.get(OsStr::new("PATH")).cloned();
    let programs = programs.unwrap_or_default();
    let programs = std::env::split_paths(&programs)
        .filter(|folder| !folder.as_os_str().is_empty())
        .chain([present.join("bin")]);
    environment.insert("PATH".into(), list(programs.collect())?);
    // The apps of the profile, then those of the system that runs, as on a real computer, and before those of the computer it
    // runs on.
    let shared = environment
        .get(OsStr::new("XDG_DATA_DIRS"))
        .filter(|folders| !folders.is_empty())
        .cloned()
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let installed = folder.join("system/sw/share");
    // Doma's own are among them there: which files the viewer and Notepad open.
    let own = [present.join("share"), installed, build.join("share")];
    let folders = own.into_iter().chain(std::env::split_paths(&shared));
    environment.insert("XDG_DATA_DIRS".into(), list(folders.collect())?);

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
        rank: Rank::Part,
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

/// Has the taskbar do what is on a key. Returns once it has understood.
async fn tell_taskbar(bus: &Connection, what: &str) -> Result<(), String> {
    let (values, about) = (Vec::new(), HashMap::new());
    let words: (
        &str,
        Vec<zbus::Variant<'_>>,
        HashMap<&str, zbus::Variant<'_>>,
    ) = (what, values, about);
    let told = bus.call_method(
        Some("os.doma.App.taskbar"),
        "/os/doma/App/taskbar",
        Some("org.freedesktop.Application"),
        "ActivateAction",
        &words,
    );
    match tokio::time::timeout(PATIENCE, told).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("the taskbar is silent".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A build without `doma-room` must not fall back to running an isolated app unconfined.
    #[test]
    fn an_app_that_needs_a_room_does_not_start_without_one() {
        let needs_room = Launch {
            program: "/the-app".into(),
            arguments: vec!["--open".into()],
            folder: None,
            id: Some("org.gimp.GIMP".into()),
            room: Some(apps::InRoom {
                id: "org.gimp.GIMP".into(),
                ..Default::default()
            }),
        };
        // No `doma-room` here: the app is refused, not run with the owner's rights.
        let missing = Path::new("/nowhere/doma-room");
        assert!(needs_room.clone().in_room(missing).is_err());
        // An app that needs no room starts as before, even without `doma-room`.
        let free = Launch {
            room: None,
            ..needs_room.clone()
        };
        assert_eq!(free.clone().in_room(missing).unwrap(), free);
        // With a real `doma-room`, the launch is wrapped: it becomes `doma-room run …`.
        let real = std::env::current_exe().unwrap();
        let wrapped = needs_room.in_room(&real).unwrap();
        assert_eq!(wrapped.program, real);
        assert_eq!(
            wrapped.arguments.first().map(OsString::as_os_str),
            Some(OsStr::new("run"))
        );
    }

    #[test]
    fn unusual_folders_are_escaped() {
        assert_eq!(
            escape_address(Path::new("/tmp/a b,c;d=é")).unwrap(),
            "/tmp/a%20b%2cc%3bd%3d%c3%a9"
        );
        assert_eq!(escape_xml("a<b>&"), "a&lt;b&gt;&amp;");
    }
}
