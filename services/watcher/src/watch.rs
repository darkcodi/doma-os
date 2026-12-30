//! The watcher at work: waits for what the kernel, the compositor and the bus tell, and does something about it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::pending;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use doma_bus::preferences::Section;
use doma_bus::types::{Deed, Noticed, Sign, Trouble};
use doma_bus::{SessionProxy, WATCHER};
use doma_desktop::{Client, ClientEvent, ToCompositor, ToProgram, Topic};
use doma_processes::Reader;
use futures_util::StreamExt;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::{mpsc, oneshot};
use zbus::Connection;
use zbus::object_server::SignalEmitter;

use crate::first::First;
use crate::groups::{self, Priority, USUAL};
use crate::judge::{self, Case, Look, Verdict, Window};
use crate::policy::{self, Edit, Policy, Reply, Settings};
use crate::state::{State, did};
use crate::timers::{Alarms, Shortage, Starts, Timer};
use crate::words;

/// How much processor time an app may have before anybody looks. Tests take less.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    pub budget: Duration,
    /// Programs that start get their timers after this time, all at once. A build starts hundreds.
    pub settles: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            budget: Duration::from_secs(60),
            settles: Duration::from_secs(30),
        }
    }
}

/// After somebody has found out that an app is fine, it may have this much more.
const TRUSTED: u32 = 10;
/// Memory that runs short is only worth a balloon this often.
const REMINDS: Duration = Duration::from_secs(600);

/// So long it may take from systemd's answer until the kernel knows a priority.
const AT_ONCE: Duration = Duration::from_secs(1);
/// If a priority hasn't come back, the next try is this much later.
const AGAIN: Duration = Duration::from_secs(3);

/// What somebody asks for over the bus.
pub(super) enum Wish {
    State(oneshot::Sender<String>),
    Edit(Edit, Reply),
    Settings(Option<Settings>, Option<Reply>),
    PutBack(u32),
    Clear,
}

/// Served at `/os/doma/Watcher`.
struct Service(mpsc::UnboundedSender<Wish>);

#[zbus::interface(name = "os.doma.Watcher1")]
impl Service {
    async fn state(&self) -> Result<String, doma_bus::Error> {
        let (tell, answer) = oneshot::channel();
        self.wish(Wish::State(tell))?;
        answer.await.map_err(|_| ends())
    }

    async fn set_lowers(&self, on: bool) -> Result<(), doma_bus::Error> {
        self.edit(Edit::Lowers(on)).await
    }

    fn put_back(&self, id: u32) -> Result<(), doma_bus::Error> {
        self.wish(Wish::PutBack(id))
    }

    async fn leave_alone(
        &self,
        app: String,
        name: String,
        on: bool,
    ) -> Result<(), doma_bus::Error> {
        self.edit(Edit::LeaveAlone { app, name, on }).await
    }

    fn clear(&self) -> Result<(), doma_bus::Error> {
        self.wish(Wish::Clear)
    }

    #[zbus(signal)]
    async fn state_changed(signals: &SignalEmitter<'_>) -> zbus::Result<()>;
}

impl Service {
    async fn edit(&self, edit: Edit) -> Result<(), doma_bus::Error> {
        let (done, answer) = oneshot::channel();
        self.wish(Wish::Edit(edit, done))?;
        answer.await.map_err(|_| ends())?
    }

    fn wish(&self, wish: Wish) -> Result<(), doma_bus::Error> {
        self.0.send(wish).map_err(|_| ends())
    }
}

fn ends() -> doma_bus::Error {
    doma_bus::Error::Unavailable("The session has ended.".into())
}

/// A process with a timer.
struct Watched {
    timer: Timer,
    since: Instant,
    budget: Duration,
    unit: String,
}

/// A process that somebody looks at closely, or whose priority is low.
struct Suspect {
    start: u64,
    unit: String,
    case: Case,
    next: Instant,
    /// Its window was asked, and has had time to answer since.
    asked: bool,
    /// What it is in the list, once it is known to be stuck.
    noticed: Option<u32>,
}

/// The connection to the compositor. It is there only while somebody is suspected.
struct Desktop {
    client: Client,
    readable: AsyncFd<OwnedFd>,
    windows: HashMap<u64, doma_desktop::Window>,
}

pub struct Watcher {
    bus: Connection,
    pace: Pace,
    reader: Reader,
    /// `None` where no apps have groups.
    place: Option<PathBuf>,
    state: State,
    policy: Policy,
    settings: Option<Arc<Settings>>,
    edits: mpsc::UnboundedSender<(Arc<Settings>, Edit, Reply)>,
    watched: HashMap<i32, Watched>,
    suspects: HashMap<i32, Suspect>,
    /// Those that somebody has given their priority back.
    pardoned: HashSet<(i32, u64)>,
    desktop: Option<Desktop>,
    /// When to give timers to programs that have started.
    settle: Option<Instant>,
    /// Memory isn't worth a word before then, and nobody listens.
    reminded: Option<Instant>,
    /// Units that have to get their priority back, and when to try that again.
    owed: HashMap<String, Instant>,
    /// Balloons that are open.
    balloons: BTreeSet<u32>,
    /// Which apps go before others, because somebody sees them.
    first: First,
}

/// Runs until `end`. Every priority is as before then.
pub async fn run(pace: Pace, end: impl Future<Output = ()>) -> zbus::Result<()> {
    let (tell, mut wishes) = mpsc::unbounded_channel();
    let bus = zbus::connection::Builder::session()
        .serve_at(WATCHER.path, Service(tell.clone()))
        .name(WATCHER.bus)
        .build()
        .await?;
    let section = Section::subscribe(&bus, "watcher").await?;
    let settings = Settings::read(&section).await;
    let (edits, receive) = mpsc::unbounded_channel();
    let following = policy::follow(section, receive, tell);
    tokio::pin!(following);
    let mut watcher = Watcher {
        place: groups::place(&bus).await,
        bus,
        pace,
        reader: Reader::default(),
        state: State::open(State::place()),
        policy: settings
            .as_ref()
            .map(|s| s.policy.clone())
            .unwrap_or_default(),
        settings: settings.map(Arc::new),
        edits,
        watched: HashMap::new(),
        suspects: HashMap::new(),
        pardoned: HashSet::new(),
        desktop: None,
        settle: None,
        reminded: None,
        owed: HashMap::new(),
        balloons: BTreeSet::new(),
        first: First::default(),
    };
    watcher.put_back_what_was_left().await;
    if watcher.place.is_some() {
        watcher.first.connect();
    }
    let mut alarms = Alarms::new()?;
    let (mut starts, mut shortage) = (None, None);
    // Whether the kernel tells such things here. Older ones don't.
    let (mut tells_starts, mut tells_shortage) = (watcher.place.is_some(), watcher.place.is_some());
    watcher.watch_all();
    // A click on a balloon.
    let mut clicks = zbus::MessageStream::for_match_rule(clicks()?, &watcher.bus, None).await?;

    tokio::pin!(end);
    loop {
        // Listening again only once there is time to do something about it. News that nobody reads would wake this program, too.
        if tells_starts && starts.is_none() && watcher.settle.is_none() {
            starts = Starts::new()
                .inspect_err(|e| tracing::warn!("Apps that start later aren't watched: {e}"))
                .ok();
            tells_starts = starts.is_some();
        }
        if tells_shortage && shortage.is_none() && watcher.reminded.is_none() {
            shortage = Shortage::new()
                .inspect_err(|e| tracing::warn!("Nobody will say when memory runs short: {e}"))
                .ok();
            tells_shortage = shortage.is_some();
        }
        let due = watcher.due();
        let sleep = async {
            match due {
                Some(due) => tokio::time::sleep_until(due.into()).await,
                None => pending().await,
            }
        };
        tokio::select! {
            () = &mut end => break,
            result = &mut following => {
                if let Err(error) = result {
                    tracing::warn!("The profile service can't be followed: {error}");
                }
                break;
            }
            pid = alarms.next() => watcher.time_is_up(pid?),
            told = next_start(&mut starts) => {
                (starts, tells_starts) = (None, told.is_ok());
                watcher.settle = Some(Instant::now() + pace.settles);
            }
            told = next_shortage(&mut shortage) => {
                (shortage, tells_shortage) = (None, told.is_ok());
                watcher.memory_is_short().await;
            }
            () = readable(&watcher.desktop) => watcher.hear_desktop().await,
            () = watcher.first.readable() => watcher.first.hear(),
            Some(wish) = wishes.recv() => watcher.do_wish(wish).await,
            Some(Ok(click)) = clicks.next() => watcher.clicked(&click).await,
            () = sleep => watcher.look_again().await,
        }
    }
    watcher.put_all_back(Deed::BackAtEnd).await;
    watcher.first.end();
    watcher.put_in_order().await;
    // The next one does what is left, but that may be after the next sign-in.
    if !watcher.owed.is_empty() {
        tokio::time::sleep(AGAIN).await;
        watcher.pay().await;
    }
    Ok(())
}

fn clicks() -> zbus::Result<zbus::MatchRule<'static>> {
    zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path("/org/freedesktop/Notifications")
        .interface("org.freedesktop.Notifications")
        .build()
}

async fn next_start(starts: &mut Option<Starts>) -> io::Result<()> {
    match starts {
        Some(starts) => starts.next().await,
        None => pending().await,
    }
}

async fn next_shortage(shortage: &mut Option<Shortage>) -> io::Result<()> {
    match shortage {
        Some(shortage) => shortage.next().await,
        None => pending().await,
    }
}

async fn readable(desktop: &Option<Desktop>) {
    match desktop {
        Some(desktop) => {
            if let Ok(mut ready) = desktop.readable.readable().await {
                ready.clear_ready();
            }
        }
        None => pending().await,
    }
}

impl Watcher {
    fn due(&self) -> Option<Instant> {
        let suspects = self.suspects.values().map(|suspect| suspect.next);
        let owed = self.owed.values().copied();
        let others = self.settle.into_iter().chain(self.reminded).chain(owed);
        let others = others.chain(self.first.due);
        suspects.chain(others).min()
    }

    /// Gives every process of every app a timer, unless it has one.
    fn watch_all(&mut self) {
        let Some(place) = &self.place else { return };
        let all: HashMap<i32, String> = groups::processes(place).into_iter().collect();
        self.watched.retain(|pid, _| all.contains_key(pid));
        self.pardoned.retain(|(pid, _)| all.contains_key(pid));
        for (pid, unit) in all {
            let budget = self.pace.budget;
            if let Some(watched) = self.watched.get_mut(&pid) {
                watched.unit = unit;
            } else if let Ok(timer) = Timer::new(pid, budget) {
                let since = Instant::now();
                let watched = Watched {
                    timer,
                    since,
                    budget,
                    unit,
                };
                self.watched.insert(pid, watched);
            }
        }
    }

    /// A process has had a processor for so long. Usually in small pieces, over hours.
    fn time_is_up(&mut self, pid: i32) {
        self.watch_all();
        let Some(watched) = self.watched.get(&pid) else {
            return;
        };
        let (mut since, took) = (watched.since, watched.since.elapsed());
        let share = watched.budget.as_secs_f64() / took.as_secs_f64();
        // It may have had pauses, or others wanted the processor, too. Only a closer look can tell, and counts from now on.
        if share < 0.75 {
            since = Instant::now();
        }
        let in_one_go = share >= 0.25;
        let unit = watched.unit.clone();
        let process = self.reader.process(pid).filter(|_| in_one_go);
        let process = process.filter(|process| {
            let app = groups::app_of(&unit);
            !judge::is_build(&process.name)
                && !self.pardoned.contains(&process.key())
                && !self.policy.left_alone.contains_key(&app)
        });
        let look = process.as_ref().and_then(|process| {
            let look = Look::at(self.reader.proc(), pid, process.memory)?;
            Some((look, process.start))
        });
        let Some((look, start)) = look else {
            return self.trust(pid, 1);
        };
        if self.suspects.contains_key(&pid) {
            return;
        }
        tracing::debug!("{pid} in {unit} was busy for {took:?}");
        let suspect = Suspect {
            start,
            unit,
            case: Case::new(since, look),
            next: Instant::now() + judge::EVERY,
            asked: false,
            noticed: None,
        };
        self.suspects.insert(pid, suspect);
        self.connect();
    }

    /// Lets a process be until it has had a processor for `times` as long as usual.
    fn trust(&mut self, pid: i32, times: u32) {
        if let Some(watched) = self.watched.get_mut(&pid) {
            watched.budget = self.pace.budget * times;
            watched.since = Instant::now();
            if watched.timer.set(watched.budget).is_err() {
                self.watched.remove(&pid);
            }
        }
    }

    // ---- The compositor ----

    fn connect(&mut self) {
        if self.desktop.is_some() {
            return;
        }
        let made = Client::connect("watcher", env!("CARGO_PKG_VERSION"));
        let Ok(Some(mut client)) = made else { return };
        client.send(&ToCompositor::Watch {
            what: vec![Topic::Windows],
        });
        let readable = client.as_fd().try_clone_to_owned();
        let readable = readable.and_then(|fd| crate::timers::watch(fd, Interest::READABLE));
        if let Ok(readable) = readable {
            self.desktop = Some(Desktop {
                client,
                readable,
                windows: HashMap::new(),
            });
        }
    }

    async fn hear_desktop(&mut self) {
        let Some(desktop) = &mut self.desktop else {
            return;
        };
        for event in desktop.client.dispatch() {
            match event {
                ClientEvent::Line(ToProgram::Windows { list, .. }) => {
                    desktop.windows = list.into_iter().map(|w| (w.id, w)).collect();
                }
                ClientEvent::Line(ToProgram::WindowChanged { window }) => {
                    desktop.windows.insert(window.id, window);
                }
                ClientEvent::Line(ToProgram::WindowClosed { id }) => {
                    desktop.windows.remove(&id);
                }
                ClientEvent::Line(line) => {
                    if let Some(request) = line.request() {
                        let refusal = doma_desktop::Refusal::new(
                            doma_desktop::code::UNSUPPORTED,
                            "The watcher has no window.",
                        );
                        let refused = Err::<(), _>(refusal);
                        desktop.client.answer(request, refused);
                    }
                }
                ClientEvent::Gone => {
                    self.desktop = None;
                    break;
                }
            }
        }
        self.maybe_back().await;
    }

    /// Gives an app its priority back as soon as it answers, or somebody comes to it and it does answer.
    async fn maybe_back(&mut self) {
        let lowered = self.suspects.iter().filter_map(|(pid, suspect)| {
            let id = suspect.noticed?;
            let was_silent = suspect.case.is_silent();
            let window = self.window_of(*pid, true);
            match window {
                Window::Answers if was_silent => Some((*pid, id, Deed::BackByItself)),
                Window::None if self.is_in_front(&suspect.unit) => {
                    Some((*pid, id, Deed::BackInFront))
                }
                _ => None,
            }
        });
        for (pid, id, why) in lowered.collect::<Vec<_>>() {
            self.acquit(pid, id, why).await;
        }
    }

    fn windows(&self) -> impl Iterator<Item = &doma_desktop::Window> {
        self.desktop
            .iter()
            .flat_map(|desktop| desktop.windows.values())
    }

    fn window_of(&self, pid: i32, asked: bool) -> Window {
        let mut own = self
            .windows()
            .filter(|window| window.pid == Some(pid as u32))
            .peekable();
        match (own.peek().is_some(), own.any(|window| window.silent)) {
            (false, _) => Window::None,
            (true, true) => Window::Silent,
            (true, false) if asked => Window::Answers,
            (true, false) => Window::Unknown,
        }
    }

    fn is_in_front(&self, unit: &str) -> bool {
        self.windows()
            .any(|window| window.active && !window.silent && self.unit_of(window) == Some(unit))
    }

    fn unit_of(&self, window: &doma_desktop::Window) -> Option<&str> {
        let pid = i32::try_from(window.pid?).ok()?;
        Some(&*self.watched.get(&pid)?.unit)
    }

    // ---- Looking closer ----

    async fn look_again(&mut self) {
        let now = Instant::now();
        if self.settle.is_some_and(|settle| settle <= now) {
            self.settle = None;
            self.watch_all();
        }
        self.reminded = self.reminded.filter(|at| *at > now);
        self.pay().await;
        if self.first.is_due() {
            self.put_in_order().await;
        }
        let due = self
            .suspects
            .iter()
            .filter(|(_, suspect)| suspect.next <= now);
        for pid in due.map(|(pid, _)| *pid).collect::<Vec<_>>() {
            self.look_at(pid).await;
        }
        if self.suspects.is_empty() {
            self.desktop = None;
        }
    }

    async fn look_at(&mut self, pid: i32) {
        let Some(suspect) = self.suspects.get(&pid) else {
            return;
        };
        let (unit, noticed, asked) = (suspect.unit.clone(), suspect.noticed, suspect.asked);
        let process = self.reader.process(pid);
        let process = process.filter(|process| process.start == suspect.start);
        let look = process
            .as_ref()
            .and_then(|process| Look::at(self.reader.proc(), pid, process.memory));
        let (Some(process), Some(look)) = (process, look) else {
            self.watched.remove(&pid);
            match noticed {
                Some(id) => self.acquit(pid, id, Deed::Gone).await,
                None => drop(self.suspects.remove(&pid)),
            }
            return;
        };
        let window = self.window_of(pid, asked);
        let in_front = self.is_in_front(&unit);
        let Some(suspect) = self.suspects.get_mut(&pid) else {
            return;
        };
        if let Some(id) = noticed {
            // Once a minute is enough to see that it has calmed down.
            suspect.next = Instant::now() + 4 * judge::EVERY;
            if suspect.case.has_calmed_down(look) {
                self.acquit(pid, id, Deed::BackByItself).await;
            } else {
                // The compositor may have been replaced. Without one, nobody would hear that the app answers again.
                self.connect();
            }
            return;
        }
        match suspect.case.look(look, window, in_front) {
            Verdict::Wait(time) => {
                suspect.next = Instant::now() + time;
                if window == Window::Unknown {
                    suspect.asked = true;
                    self.ask_windows_of(pid);
                }
            }
            Verdict::Fine => {
                self.suspects.remove(&pid);
                self.trust(pid, TRUSTED);
            }
            Verdict::Stuck => {
                suspect.next = Instant::now() + 4 * judge::EVERY;
                if self.has_a_reason(&unit) {
                    self.suspects.remove(&pid);
                    return self.trust(pid, TRUSTED);
                }
                self.is_stuck(pid, &unit, &process).await;
            }
        }
    }

    fn ask_windows_of(&mut self, pid: i32) {
        let Some(desktop) = &mut self.desktop else {
            return;
        };
        let windows = desktop.windows.values();
        let own = windows.filter(|window| window.pid == Some(pid as u32));
        for id in own.map(|window| window.id).collect::<Vec<_>>() {
            desktop.client.send(&ToCompositor::AskForAnswer { id });
        }
    }

    /// Sound that would stutter, or a build somewhere in it.
    fn has_a_reason(&mut self, unit: &str) -> bool {
        let Some(place) = &self.place else {
            return true;
        };
        let all = groups::processes(place);
        let mut own = all.iter().filter(|(_, other)| other == unit);
        own.any(|(pid, _)| {
            doma_processes::plays_sound(self.reader.proc(), *pid)
                || self
                    .reader
                    .process(*pid)
                    .is_some_and(|process| judge::is_build(&process.name))
        })
    }

    async fn is_stuck(&mut self, pid: i32, unit: &str, process: &doma_processes::Process) {
        let own = self
            .windows()
            .filter(|window| self.unit_of(window) == Some(unit));
        let apps: BTreeSet<String> = own.map(|window| window.app.clone()).collect();
        let title = self
            .windows()
            .find(|window| window.pid == Some(pid as u32))
            .map(|window| window.title.clone());
        let Some(suspect) = self.suspects.get(&pid) else {
            return;
        };
        let app = groups::app_of(unit);
        let known = apps.first().filter(|_| apps.len() == 1);
        let ids = [
            known.map_or("", String::as_str),
            &app,
            &app.replace('_', "-"),
        ];
        let name = words::name_of(&ids, data_folders()).unwrap_or_else(|| process.name.to_string());
        let mut noticed = Noticed {
            what: Trouble::Stuck,
            app,
            name,
            part: title.unwrap_or_else(|| process.name.to_string()),
            pid,
            start: process.start,
            signs: suspect.case.signs(),
            did: vec![did(Deed::Noticed)],
            ..Noticed::default()
        };
        // An app that has started another one shares its group with it. The other one has done nothing.
        if self.policy.lowers && apps.len() < 2 && self.lower(unit).await {
            noticed.lowered = true;
            noticed.did.push(did(Deed::Lowered));
        }
        tracing::info!(
            "{unit} seems to be stuck in process {pid}: {:?}",
            noticed.signs
        );
        // Written down before the balloon, so that whoever is lowered can always be found in the list.
        let id = self.state.add(noticed.clone());
        if let Some(suspect) = self.suspects.get_mut(&pid) {
            suspect.noticed = Some(id);
        }
        self.changed().await;
        if self.tell(&noticed).await {
            if let Some(noticed) = self.state.get(id) {
                noticed.did.push(did(Deed::Told));
            }
            self.changed().await;
        }
    }

    // ---- Priorities ----

    async fn lower(&mut self, unit: &str) -> bool {
        let is_known = self.state.low.iter().any(|low| low == unit);
        if !is_known {
            let place = self.place.as_ref();
            if !place.is_some_and(|place| groups::is_usual(place, unit)) {
                tracing::info!("{unit} has a priority of its own, and keeps it");
                return false;
            }
            // Written down first. If this program is cut off now, the next one puts it back.
            self.state.low.push(unit.to_owned());
            self.state.save();
        }
        self.owed.remove(unit);
        let set = groups::set(&self.bus, unit, Priority::Low).await;
        if let Err(e) = &set {
            tracing::warn!("the priority of {unit} stays: {e}");
            // Nobody knows whether it has come through.
            self.owe(unit);
        }
        set.is_ok()
    }

    /// Gives each app its place in the line, by what somebody sees of it.
    async fn put_in_order(&mut self) {
        let Some(place) = &self.place else { return };
        let is_low = |unit: &str| {
            self.owed.contains_key(unit) || self.state.low.iter().any(|low| low == unit)
        };
        let changes = self.first.changes(self.reader.proc(), place, is_low);
        for change in changes {
            let (unit, weight) = (&change.unit, change.weight);
            tracing::debug!("{unit} gets the weight {weight}");
            if let Err(e) = groups::set(&self.bus, unit, as_before(weight)).await {
                // Usually because the app has just ended.
                tracing::debug!("{unit} keeps its weight: {e}");
            }
        }
    }

    /// Gives a unit its priority back, unless somebody else in it is stuck.
    async fn raise(&mut self, unit: &str) {
        let others = self.suspects.values();
        let is_needed = |other: &Suspect| other.noticed.is_some() && other.unit == unit;
        if !self.state.low.iter().any(|low| low == unit) || others.into_iter().any(is_needed) {
            return;
        }
        self.owe(unit);
        self.pay().await;
    }

    /// From now on, this unit has to get its priority back.
    fn owe(&mut self, unit: &str) {
        self.owed.insert(unit.to_owned(), Instant::now());
    }

    /// Gives units their priority back, until the kernel says that they have it. No app stays slow because systemd was busy.
    async fn pay(&mut self) {
        let now = Instant::now();
        let due = self.owed.iter().filter(|(_, at)| **at <= now);
        for unit in due.map(|(unit, _)| unit.clone()).collect::<Vec<_>>() {
            let priority = as_before(self.first.weight(&unit).unwrap_or(USUAL));
            if let Err(e) = groups::set(&self.bus, &unit, priority).await {
                // Usually because the app has ended, and its unit with it.
                tracing::debug!("{unit} can't get its priority back: {e}");
            }
            // systemd does it a moment after it has answered.
            let since = Instant::now();
            loop {
                let is_low = self
                    .place
                    .as_ref()
                    .and_then(|place| groups::is_low(place, &unit));
                if is_low != Some(true) {
                    self.owed.remove(&unit);
                    self.state.low.retain(|low| *low != unit);
                    self.state.save();
                    break;
                }
                if since.elapsed() >= AT_ONCE {
                    tracing::warn!("{unit} still has a low priority. It gets another try");
                    self.owed.insert(unit.clone(), Instant::now() + AGAIN);
                    break;
                }
                tokio::time::sleep(AT_ONCE / 20).await;
            }
        }
    }

    /// It isn't stuck any more, or has gone.
    async fn acquit(&mut self, pid: i32, id: u32, why: Deed) {
        let Some(suspect) = self.suspects.remove(&pid) else {
            return;
        };
        if let Some(noticed) = self.state.get(id) {
            let was_low = std::mem::take(&mut noticed.lowered);
            noticed.over = true;
            if was_low || matches!(why, Deed::Gone | Deed::BackByItself) {
                noticed.did.push(did(why));
            }
        }
        // Whatever the list says.
        self.raise(&suspect.unit).await;
        self.trust(pid, TRUSTED);
        if self.suspects.is_empty() {
            self.desktop = None;
        }
        self.changed().await;
    }

    async fn put_all_back(&mut self, why: Deed) {
        let all = self.suspects.iter();
        let all = all.filter_map(|(pid, suspect)| Some((*pid, suspect.noticed?)));
        for (pid, id) in all.collect::<Vec<_>>() {
            self.acquit(pid, id, why).await;
        }
    }

    /// Those of a watcher that was cut off.
    async fn put_back_what_was_left(&mut self) {
        let mut left = self.state.low.clone();
        // And those of which nobody has written anything down, on a full disk for example.
        left.extend(self.place.iter().flat_map(|place| groups::low_ones(place)));
        for unit in left {
            self.owe(&unit);
        }
        self.pay().await;
        for noticed in &mut self.state.watched.noticed {
            if std::mem::take(&mut noticed.lowered) {
                noticed.did.push(did(Deed::BackAtEnd));
            }
        }
        self.state.save();
    }

    // ---- Memory ----

    /// Something had to wait for memory. Says who holds the most of it, if there really is little left.
    async fn memory_is_short(&mut self) {
        // Until then, nobody listens, and nothing wakes this up.
        self.reminded = Some(Instant::now() + Duration::from_secs(60));
        let Some(place) = self.place.clone() else {
            return;
        };
        let look = self.reader.look();
        let (all, free) = (look.computer.memory, look.computer.free);
        tracing::debug!("programs wait for memory: {free} of {all} bytes are free");
        if free > all / 10 {
            return;
        }
        let most = groups::held(&place)
            .into_iter()
            .max_by_key(|(_, held)| *held);
        let Some((unit, bytes)) = most.filter(|(_, held)| *held > all / 4) else {
            return;
        };
        // The largest of its processes, to name one.
        let own = groups::processes(&place).into_iter();
        let own = own.filter(|(_, other)| *other == unit);
        let largest = own.max_by_key(|(pid, _)| look.get(*pid).map_or(0, |process| process.memory));
        let Some((pid, _)) = largest else { return };
        let app = groups::app_of(&unit);
        let Some(process) = look.get(pid) else { return };
        if self.policy.left_alone.contains_key(&app) {
            return;
        }
        self.reminded = Some(Instant::now() + REMINDS);
        let ids = [&*app, &app.replace('_', "-")];
        let name = words::name_of(&ids, data_folders()).unwrap_or_else(|| process.name.to_string());
        let mut noticed = Noticed {
            what: Trouble::Memory,
            part: process.name.to_string(),
            app,
            name,
            pid,
            start: process.start,
            signs: vec![Sign::Holds { bytes, of: all }],
            did: vec![did(Deed::Noticed)],
            // Nothing goes on that somebody could take back.
            over: true,
            ..Noticed::default()
        };
        if self.tell(&noticed).await {
            noticed.did.push(did(Deed::Told));
        }
        self.state.add(noticed);
        self.changed().await;
    }

    // ---- People ----

    async fn do_wish(&mut self, wish: Wish) {
        match wish {
            Wish::State(tell) => {
                let watched = self.policy.watched(&self.state.watched.noticed);
                let state = serde_json::to_string(&watched).unwrap_or_default();
                let _ = tell.send(state);
                return;
            }
            Wish::Edit(edit, done) => {
                if let Some(current) = self.settings.clone() {
                    let _ = self.edits.send((current, edit, done));
                } else {
                    let _ = done.send(Err(policy::unavailable()));
                }
                return;
            }
            Wish::Settings(settings, done) => {
                self.settings = settings.map(Arc::new);
                if let Some(current) = &self.settings
                    && self.policy != current.policy
                {
                    self.set_policy(current.policy.clone()).await;
                }
                if let Some(done) = done {
                    let _ = done.send(
                        self.settings
                            .as_ref()
                            .map(|_| ())
                            .ok_or_else(policy::unavailable),
                    );
                }
                return;
            }
            Wish::PutBack(id) => {
                // The whole app gets it back, whoever else in it is stuck.
                let mut all = self.suspects.values();
                let unit = all.find(|suspect| suspect.noticed == Some(id));
                if let Some(unit) = unit.map(|suspect| suspect.unit.clone()) {
                    self.pardon(|other, _| other == unit).await;
                }
            }
            Wish::Clear => self.state.clear(),
        }
        self.changed().await;
    }

    /// A restored profile can also give a running app its priority back. An
    /// exception ends when removed, unlike a manual pardon of one process.
    async fn set_policy(&mut self, policy: Policy) {
        let before = std::mem::replace(&mut self.policy, policy);
        if before.lowers && !self.policy.lowers {
            self.put_all_back(Deed::BackAsked).await;
        }
        let exempt = self.suspects.iter().filter_map(|(pid, suspect)| {
            let app = groups::app_of(&suspect.unit);
            self.policy
                .left_alone
                .contains_key(&app)
                .then_some((*pid, suspect.noticed))
        });
        for (pid, noticed) in exempt.collect::<Vec<_>>() {
            if let Some(id) = noticed {
                self.acquit(pid, id, Deed::BackAsked).await;
            } else {
                self.suspects.remove(&pid);
                self.trust(pid, 1);
            }
        }
        if self.suspects.is_empty() {
            self.desktop = None;
        }
        self.announce().await;
    }

    /// Somebody knows better. These are never lowered again.
    async fn pardon(&mut self, whom: impl Fn(&str, u32) -> bool) {
        let all = self.suspects.iter().filter_map(|(pid, suspect)| {
            let id = suspect.noticed?;
            whom(&suspect.unit, id).then_some((*pid, suspect.start, id))
        });
        for (pid, start, id) in all.collect::<Vec<_>>() {
            self.pardoned.insert((pid, start));
            self.acquit(pid, id, Deed::BackAsked).await;
        }
    }

    async fn changed(&mut self) {
        self.state.save();
        self.announce().await;
    }

    async fn announce(&self) {
        if let Ok(signals) = SignalEmitter::new(&self.bus, WATCHER.path) {
            let _ = Service::state_changed(&signals).await;
        }
    }

    async fn tell(&mut self, noticed: &Noticed) -> bool {
        let (title, text) = words::balloon(noticed);
        let hints: HashMap<&str, zbus::Variant<'_>> =
            HashMap::from([("desktop-entry", "tasks".into())]);
        let body = (
            "Task Manager",
            0u32,
            "tasks",
            title,
            text,
            &["default", "Show"][..],
            hints,
            -1i32,
        );
        let call = self.bus.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &body,
        );
        let reply = match tokio::time::timeout(Duration::from_secs(10), call).await {
            Ok(Ok(reply)) => reply.body().deserialize::<u32>(),
            Ok(Err(e)) => Err(e),
            Err(_) => return false,
        };
        match reply {
            Ok(id) => self.balloons.insert(id),
            Err(e) => {
                tracing::warn!("nobody shows a balloon: {e}");
                return false;
            }
        };
        true
    }

    async fn clicked(&mut self, message: &zbus::Message) {
        let header = message.header();
        let member = header.member().map(|member| member.as_str().to_owned());
        let body = message.body();
        match member.as_deref() {
            Some("ActionInvoked") => {
                let Ok((id, _)) = body.deserialize::<(u32, String)>() else {
                    return;
                };
                if self.balloons.remove(&id)
                    && let Ok(session) = SessionProxy::new(&self.bus).await
                    && let Err(e) = session.open("tasks", &["problems"], "").await
                {
                    tracing::warn!("Task Manager doesn't open: {e}");
                }
            }
            Some("NotificationClosed") => {
                if let Ok((id, _)) = body.deserialize::<(u32, u32)>() {
                    self.balloons.remove(&id);
                }
            }
            _ => {}
        }
    }
}

/// The priority of an app that isn't stuck.
fn as_before(weight: u64) -> Priority {
    match weight {
        USUAL => Priority::Usual,
        weight => Priority::Weight(weight),
    }
}

/// Where the desktop files of apps are.
fn data_folders() -> impl Iterator<Item = PathBuf> {
    let get = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let own = get("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(get("HOME")?).join(".local/share")));
    let shared = get("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let shared: Vec<PathBuf> = std::env::split_paths(&shared).collect();
    own.into_iter().chain(shared)
}
