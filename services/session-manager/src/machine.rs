//! Every decision the session manager makes, without processes, clocks or a bus.
//!
//! [`Machine::handle`] takes what happened and the time, and returns what to do about it. [`crate::session`] does it and
//! reports back. So late answers, crashes in the middle of a replacement and hours of waiting are tested in microseconds.
//!
//! There is hardly any sequence in here. For every part there is one question, "should it run now?" (`Machine::wanted`),
//! and one step towards the answer (`Machine::step`). Starting, replacing, going back and signing out only change the
//! question. The order follows from which part comes after which.

use crate::handover::LockState;
use crate::names;
use crate::plan::{Kind, Part, Plan, ReadyWhen, Role};
use anyhow::{Result, bail};
use doma_bus::types;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A part that ran this long is steady. Its next failure is the first one again.
pub const STEADY: Duration = Duration::from_secs(10);
/// This many failures in a row are too many.
pub const LIMIT: u32 = 3;
/// How long a new compositor has to stay before it counts as good.
pub const TRIAL: Duration = Duration::from_secs(10);
/// How long a compositor may take to cover the session.
pub const COVER_WITHIN: Duration = Duration::from_secs(5);
/// How long to wait after one signal before sending a stronger one.
pub const SIGNAL_WITHIN: Duration = Duration::from_secs(3);
/// How long copying the saved state may hold up a replacement.
pub const KEEP_WITHIN: Duration = Duration::from_secs(10);
/// An app that ended this shortly before its compositor wasn't closed by the owner.
const TOGETHER: Duration = Duration::from_secs(1);

/// One run of one part. A number is never used twice, so a late event can't be mistaken for a new one.
pub type Instance = u64;
/// Somebody who waits for an answer.
pub type Ticket = u64;

/// What happened.
#[derive(Debug, Clone)]
pub enum Event {
    /// The process asked for in [`Effect::Start`] runs.
    Spawned {
        instance: Instance,
        pid: u32,
    },
    /// Its ready line has arrived, or its name is on the bus.
    Ready {
        instance: Instance,
        x11: Option<String>,
    },
    /// The app proxy knows [`Signal::Retire`].
    CanRetire {
        instance: Instance,
    },
    /// It says why it is about to give up.
    GivesUp {
        instance: Instance,
        text: String,
    },
    Exited {
        instance: Instance,
        exit: Exit,
    },
    LockState {
        instance: Instance,
        state: LockState,
    },
    /// The compositor says that the lock screen with this process doesn't answer.
    LockScreenStuck {
        pid: u32,
    },
    Ask {
        ticket: Ticket,
        request: Request,
    },
    /// logind lets the computer restart, shut down or sleep, or says why not.
    MayLeave {
        ticket: Ticket,
        how: How,
        answer: Result<(), Refusal>,
    },
    /// logind asks to lock, or the compositor's lock state is wanted for another reason. Nobody waits for an answer.
    LockNow,
    /// The computer is about to sleep, and waits for [`Effect::SleepMayGo`].
    SleepComing,
    /// The saved state is where it belongs.
    StateKept,
    /// The session has to end now: a signal, or the computer shuts down.
    EndNow,
    /// The time that [`Machine::next_deadline`] named has come.
    Tick,
}

/// How a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    Signal(i32),
    /// It couldn't be started in the first place. The reason came with [`Event::GivesUp`].
    NeverRan,
}

impl Exit {
    /// Ended on purpose: by itself, or because somebody asked it to.
    fn on_purpose(self) -> bool {
        const SIGHUP: i32 = 1;
        const SIGINT: i32 = 2;
        const SIGTERM: i32 = 15;
        matches!(
            self,
            Exit::Code(0) | Exit::Signal(SIGHUP | SIGINT | SIGTERM)
        )
    }
}

impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Exit::Code(code) => write!(f, "It ended with code {code}."),
            Exit::Signal(signal) => write!(f, "It was ended by signal {signal}."),
            Exit::NeverRan => f.write_str("It couldn't be started."),
        }
    }
}

/// What somebody asks for over the bus.
#[derive(Debug, Clone)]
pub enum Request {
    Restart {
        part: String,
    },
    Replace {
        plan: Arc<Plan>,
    },
    Open {
        app: String,
        files: Vec<String>,
        token: String,
    },
    /// End the app with this process at once, and don't start it again.
    End {
        pid: u32,
    },
    Lock,
    Leave {
        how: How,
        /// Even if another program asks to wait.
        anyway: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    SignOut,
    Restart,
    ShutDown,
    Sleep,
}

/// Why something wasn't done, with a sentence for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: Code,
    pub text: String,
}

/// The codes of `doma_bus::Error` that the session manager uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    NotFound,
    Refused,
    Busy,
    Unavailable,
    Failed,
}

impl Refusal {
    pub fn new(code: Code, text: impl Into<String>) -> Self {
        Refusal {
            code,
            text: text.into(),
        }
    }
}

/// What a request is answered with. `Pid` only for `Open`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Done,
    Pid(u32),
}

/// What to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Start this part, and report [`Event::Spawned`] or an exit.
    Start(Start),
    Signal {
        instance: Instance,
        signal: Signal,
    },
    /// End an app that isn't a part of this session, at once.
    End {
        pid: u32,
    },
    /// Tell the compositor to cover the session.
    Cover {
        instance: Instance,
    },
    /// Tell the compositor which process is the lock screen.
    LockScreen {
        compositor: Instance,
        pid: u32,
    },
    /// The app runs already: hand it the files.
    Show {
        app: String,
        pid: u32,
        files: Vec<String>,
        token: String,
        ticket: Ticket,
    },
    /// Not one of Doma's own apps: find it and start it.
    Launch {
        app: String,
        files: Vec<String>,
        token: String,
        ticket: Ticket,
    },
    Answer {
        ticket: Ticket,
        answer: Result<Answer, Refusal>,
    },
    /// Ask logind whether the computer may do that now. Report [`Event::MayLeave`].
    AskToLeave {
        ticket: Ticket,
        how: How,
        anyway: bool,
    },
    /// The session is covered. Let the computer sleep, and answer.
    Sleep {
        ticket: Ticket,
    },
    /// The computer needn't wait for the session any longer.
    SleepMayGo,
    /// Copy the saved state away before another build touches it, or bring the compositor's back. Report [`Event::StateKept`].
    KeepState {
        going_back: bool,
    },
    /// A compositor is ready.
    CompositorUp {
        x11: Option<String>,
    },
    /// Everything has started for the first time: now the owner's own startup entries.
    Startup,
    PartChanged(types::Part),
    LockedChanged(bool),
    /// Nobody touches the computer any more, or somebody does again.
    IdleChanged(bool),
    BuildChanged(PathBuf),
    /// Something the owner should know.
    Notice {
        title: String,
        text: String,
    },
    /// The parts are stopping. Third-party apps should, too.
    Ending {
        /// Somebody wants to go, and it isn't only a program or a mistake that ends the session.
        asked: bool,
    },
    /// Nothing runs any more. Do this and exit.
    Finished {
        how: How,
        error: Option<String>,
    },
}

/// Everything needed to start one process.
#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    pub instance: Instance,
    pub part: Arc<Part>,
    pub plan: Arc<Plan>,
    /// For the compositor: the session is locked.
    pub locked: bool,
    /// Put its saved state aside first. It may be what the part trips over.
    pub without_state: bool,
    pub files: Vec<String>,
    pub token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Save and exit.
    Terminate,
    Kill,
    /// Only for an app proxy: take no new apps, and exit once those that are there have gone.
    Retire,
}

/// What a machine knows between two builds, when nothing runs but the app proxy. Another session manager goes on from here, so
/// everything has a meaning if it is missing. See [`crate::successor`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Between {
    pub to: PathBuf,
    pub from: PathBuf,
    pub previous: Option<PathBuf>,
    pub ticket: Option<Ticket>,
    /// Why the build that ran before had to go. `None` on the way there.
    pub back: Option<String>,
    pub parts: Vec<Kept>,
    pub retired: Vec<Running>,
    pub left_out: Vec<String>,
    pub locked: bool,
    pub careful: bool,
    pub anyway: bool,
    pub started_up: bool,
    pub next_instance: Instance,
}

impl Default for Between {
    fn default() -> Self {
        Between {
            to: PathBuf::new(),
            from: PathBuf::new(),
            previous: None,
            ticket: None,
            back: None,
            parts: Vec::new(),
            retired: Vec::new(),
            left_out: Vec::new(),
            // Covered once too often is better than open once.
            locked: true,
            careful: true,
            anyway: false,
            // The owner's startup entries don't run twice.
            started_up: true,
            next_instance: 1,
        }
    }
}

/// What stays of one part.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Kept {
    pub name: String,
    pub open: bool,
    pub restarts: u32,
    pub failures: u32,
    pub files: Vec<String>,
    pub token: String,
    pub restarting: Vec<Ticket>,
    pub opening: Vec<Ticket>,
    /// It still runs. Only the app proxy does.
    pub runs: Option<Running>,
    pub file: PathBuf,
    pub can_retire: bool,
}

/// A process that goes on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Running {
    pub instance: Instance,
    pub pid: u32,
}

/// See the [module documentation](self).
#[derive(Debug)]
pub struct Machine {
    plan: Arc<Plan>,
    /// Ran well before the current one. Comes back if the current one keeps failing.
    previous: Option<Arc<Plan>>,
    trial: Option<Trial>,
    slots: Vec<Slot>,
    /// App proxies of earlier builds. Each stays until the last of its apps is closed.
    retired: Vec<Running>,
    phase: Phase,
    lock: Lock,
    /// Apps that were open and that the current build doesn't have. They open again in one that does.
    left_out: Vec<String>,
    /// Refuse whatever would close the windows of third-party apps.
    careful: bool,
    next_instance: Instance,
    /// The last one who wanted to leave said: even if a program asks to wait.
    anyway: bool,
    started_up: bool,
    effects: Vec<Effect>,
    reported: Vec<types::Part>,
    reported_locked: bool,
    reported_idle: bool,
}

/// A new build is up, but hasn't been for long.
#[derive(Debug)]
struct Trial {
    from: Arc<Plan>,
    until: Instant,
}

#[derive(Debug)]
struct Slot {
    part: Arc<Part>,
    state: State,
    /// In a row, without having been steady in between.
    failures: u32,
    failed_at: Option<Instant>,
    restarts: u32,
    /// Apps only: the owner has it open.
    open: bool,
    closed_at: Option<Instant>,
    /// Somebody asked for a restart. Not wanted until it is down.
    bounce: bool,
    without_state: bool,
    /// The program that runs. For the app proxy, it can be from an earlier build.
    file: PathBuf,
    can_retire: bool,
    files: Vec<String>,
    token: String,
    /// What it said before it gave up.
    last_words: Option<String>,
    restarting: Vec<Ticket>,
    opening: Vec<Ticket>,
}

impl Slot {
    fn new(part: Arc<Part>) -> Self {
        Slot {
            part,
            state: State::Off,
            failures: 0,
            failed_at: None,
            restarts: 0,
            open: false,
            closed_at: None,
            bounce: false,
            without_state: false,
            file: PathBuf::new(),
            can_retire: false,
            files: Vec::new(),
            token: String::new(),
            last_words: None,
            restarting: Vec::new(),
            opening: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    Off,
    /// Failed a moment ago, and starts again after a pause.
    Pause {
        until: Instant,
    },
    Starting {
        run: Run,
        deadline: Instant,
        /// The compositor's ready line has arrived, but not yet that it is covered.
        half: bool,
        x11: Option<String>,
    },
    Up {
        run: Run,
        since: Instant,
    },
    Stopping {
        run: Run,
        deadline: Instant,
        stage: Stage,
        /// It is stopped because it did something wrong.
        blame: Option<String>,
    },
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    instance: Instance,
    pid: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Asked,
    Told,
    Killed,
}

impl State {
    fn run(&self) -> Option<Run> {
        match self {
            State::Starting { run, .. } | State::Up { run, .. } | State::Stopping { run, .. } => {
                Some(*run)
            }
            State::Off | State::Pause { .. } | State::Failed => None,
        }
    }
}

#[derive(Debug)]
enum Phase {
    /// All parts should run, one way or another.
    Running,
    /// On the way to another build: everything stops, except the app proxy, and that has to be ready.
    Down(Move),
    /// Everything has stopped, and the saved state is being copied.
    Keeping {
        change: Move,
        until: Instant,
    },
    /// The parts of the other build are starting.
    Up(Move),
    Leaving {
        how: How,
        error: Option<String>,
    },
    Over,
}

#[derive(Debug)]
struct Move {
    to: Arc<Plan>,
    from: Arc<Plan>,
    ticket: Option<Ticket>,
    /// Why the build we came from had to go. `None` on the way there.
    back: Option<String>,
}

#[derive(Debug, Default)]
struct Lock {
    /// The truth about the session. It outlives every compositor.
    locked: bool,
    /// This compositor has said that it is covered.
    covered: bool,
    /// Asked to cover, and no covered state has arrived since.
    asked: Option<Instant>,
    /// This compositor was started locked and hasn't said a state yet.
    unproven: bool,
    /// Nobody is there, and the picture covers the session. The first touch opens it again: it isn't locked.
    picture: bool,
    /// The owner has turned the password off, so sleeping is no reason to lock.
    sleeps_open: bool,
    waiting: Vec<Waiter>,
}

#[derive(Debug)]
enum Waiter {
    Caller(Ticket),
    Sleep { ticket: Ticket },
    Inhibitor,
}

impl Machine {
    /// Call [`Machine::handle`] with [`Event::Tick`] to begin. `careful` is for sessions in which people work: there, nothing
    /// is restarted or replaced that would take the windows of third-party apps along.
    pub fn new(plan: Arc<Plan>, careful: bool) -> Self {
        Machine {
            slots: plan.parts.iter().cloned().map(Slot::new).collect(),
            retired: Vec::new(),
            plan,
            previous: None,
            trial: None,
            phase: Phase::Running,
            lock: Lock::default(),
            left_out: Vec::new(),
            careful,
            next_instance: 1,
            anyway: false,
            started_up: false,
            effects: Vec::new(),
            reported: Vec::new(),
            reported_locked: false,
            reported_idle: false,
        }
    }

    /// Everything there is to know while the saved state is copied away, for another session manager. `None` at any other time,
    /// and while the app proxy isn't steady.
    pub fn between(&self) -> Option<Between> {
        let Phase::Keeping { change, .. } = &self.phase else {
            return None;
        };
        let mut parts = Vec::new();
        let mut left_out = self.left_out.clone();
        for slot in &self.slots {
            // A session manager from before an app got its present name looks for the earlier one among those left out.
            let earlier = names::earlier(&slot.part.name).filter(|earlier| {
                let there = |name: &str| change.to.parts.iter().any(|part| part.name == name);
                there(earlier) && !there(&slot.part.name)
            });
            if let Some(earlier) = earlier.filter(|_| slot.open) {
                left_out.push(earlier.into());
            }
            let runs = match slot.state {
                State::Off | State::Failed => None,
                State::Up {
                    run:
                        Run {
                            instance,
                            pid: Some(pid),
                        },
                    ..
                } => Some(Running { instance, pid }),
                _ => return None,
            };
            parts.push(Kept {
                name: slot.part.name.clone(),
                open: slot.open && earlier.is_none(),
                restarts: slot.restarts,
                failures: slot.failures,
                files: slot.files.clone(),
                token: slot.token.clone(),
                restarting: slot.restarting.clone(),
                opening: slot.opening.clone(),
                runs,
                file: slot.file.clone(),
                can_retire: slot.can_retire,
            });
        }
        Some(Between {
            to: change.to.build.clone(),
            from: change.from.build.clone(),
            previous: self.previous.as_ref().map(|plan| plan.build.clone()),
            ticket: change.ticket,
            back: change.back.clone(),
            parts,
            retired: self.retired.clone(),
            left_out,
            locked: self.lock.locked,
            careful: self.careful,
            anyway: self.anyway,
            started_up: self.started_up,
            next_instance: self.next_instance,
        })
    }

    /// Goes on where another machine was. The first [`Event::Tick`] starts the other build.
    pub fn go_on(notes: Between, now: Instant) -> Result<Self> {
        let load = |build: &PathBuf| Plan::load(build, Kind::Session).map(Arc::new);
        let (to, from) = (load(&notes.to)?, load(&notes.from)?);
        let previous = notes.previous.as_ref().and_then(|build| {
            load(build)
                .inspect_err(|e| tracing::warn!("there is no way back to an earlier build: {e:#}"))
                .ok()
        });
        if notes.locked && !to.has(Role::Lock) && from.has(Role::Lock) {
            bail!("The session is locked, and nothing could unlock it.");
        }
        let mut machine = Machine::new(from.clone(), notes.careful);
        for kept in notes.parts {
            let slot = machine.slots.iter_mut();
            let mut slot = slot.filter(|slot| slot.part.name == kept.name);
            let Some(slot) = slot.next() else {
                if kept.runs.is_some() {
                    bail!("\"{}\" is running, and nobody knows it.", kept.name);
                }
                continue;
            };
            slot.open = kept.open;
            slot.restarts = kept.restarts;
            slot.failures = kept.failures;
            slot.files = kept.files;
            slot.token = kept.token;
            slot.restarting = kept.restarting;
            slot.opening = kept.opening;
            slot.file = kept.file;
            slot.can_retire = kept.can_retire;
            if let Some(Running { instance, pid }) = kept.runs {
                let run = Run {
                    instance,
                    pid: Some(pid),
                };
                slot.state = State::Up { run, since: now };
            }
        }
        machine.previous = previous;
        machine.retired = notes.retired;
        machine.left_out = notes.left_out;
        machine.lock.locked = notes.locked;
        machine.anyway = notes.anyway;
        machine.started_up = notes.started_up;
        machine.next_instance = notes.next_instance;
        machine.phase = Phase::Keeping {
            change: Move {
                to,
                from,
                ticket: notes.ticket,
                back: notes.back,
            },
            until: now,
        };
        Ok(machine)
    }

    /// The build that is about to take over, while the saved state is copied away.
    pub fn next_build(&self) -> Option<&Arc<Plan>> {
        match &self.phase {
            Phase::Keeping { change, .. } => Some(&change.to),
            _ => None,
        }
    }

    /// Everybody whom the machine still owes an answer.
    pub fn tickets(&self) -> Vec<Ticket> {
        let change = match &self.phase {
            Phase::Down(change) | Phase::Keeping { change, .. } | Phase::Up(change) => {
                change.ticket
            }
            _ => None,
        };
        let slots = self.slots.iter();
        let slots = slots.flat_map(|slot| slot.restarting.iter().chain(&slot.opening).copied());
        let waiting = self.lock.waiting.iter().filter_map(|waiter| match waiter {
            Waiter::Caller(ticket) | Waiter::Sleep { ticket } => Some(*ticket),
            Waiter::Inhibitor => None,
        });
        change.into_iter().chain(slots).chain(waiting).collect()
    }

    /// Every process that runs, and the part it is.
    pub fn runs(&self) -> impl Iterator<Item = (Running, &Arc<Part>)> {
        let slots = self.slots.iter().filter_map(|slot| {
            let Run { instance, pid } = slot.state.run()?;
            Some((
                Running {
                    instance,
                    pid: pid?,
                },
                &slot.part,
            ))
        });
        let proxy = self.slots.iter().find(|slot| slot.part.role == Role::Proxy);
        let retired = proxy
            .into_iter()
            .flat_map(|slot| self.retired.iter().map(|run| (*run, &slot.part)));
        slots.chain(retired)
    }

    /// The parts as `Parts` on the bus lists them. Apps are there only while they are open.
    pub fn parts(&self) -> Vec<types::Part> {
        self.slots
            .iter()
            .filter(|slot| slot.part.role != Role::App || slot.open || slot.state.run().is_some())
            .map(|slot| types::Part {
                name: slot.part.name.clone(),
                pid: slot.state.run().and_then(|run| run.pid),
                state: match slot.state {
                    State::Starting { .. } | State::Pause { .. } => "starting",
                    State::Up { .. } | State::Stopping { .. } => "running",
                    State::Off => "stopped",
                    State::Failed => "failed",
                }
                .into(),
                restarts: slot.restarts,
            })
            .collect()
    }

    pub fn locked(&self) -> bool {
        self.lock.locked
    }

    /// Whether programs that ask to wait are ignored when the computer goes down or sleeps.
    pub fn anyway(&self) -> bool {
        self.anyway
    }

    pub fn plan(&self) -> &Arc<Plan> {
        &self.plan
    }

    /// When to call [`Machine::handle`] with [`Event::Tick`], if nothing else happens first. `None`: not at all.
    pub fn next_deadline(&self) -> Option<Instant> {
        let parts = self.slots.iter().filter_map(|slot| match slot.state {
            State::Pause { until } => Some(until),
            State::Starting { deadline, .. } | State::Stopping { deadline, .. } => Some(deadline),
            State::Off | State::Up { .. } | State::Failed => None,
        });
        let keeping = match &self.phase {
            Phase::Keeping { until, .. } => Some(*until),
            _ => None,
        };
        parts
            .chain(self.trial.as_ref().map(|trial| trial.until))
            .chain(keeping)
            .chain(self.lock.asked)
            .min()
    }

    /// Takes in what happened, and says what to do about it.
    pub fn handle(&mut self, event: Event, now: Instant) -> Vec<Effect> {
        if !matches!(self.phase, Phase::Over) {
            self.take_in(event, now);
            while self.settle(now) {}
        } else if let Event::Ask { ticket, .. } | Event::MayLeave { ticket, .. } = event {
            self.answer(ticket, Err(ending()));
        }
        self.report();
        std::mem::take(&mut self.effects)
    }

    fn take_in(&mut self, event: Event, now: Instant) {
        match event {
            Event::Tick => {}
            Event::Spawned { instance, pid } => self.spawned(instance, pid, now),
            Event::Ready { instance, x11 } => self.ready(instance, x11, now),
            Event::CanRetire { instance } => {
                if let Some(i) = self.find(instance) {
                    self.slots[i].can_retire = true;
                }
            }
            Event::GivesUp { instance, text } => {
                if let Some(i) = self.find(instance) {
                    self.slots[i].last_words = Some(text);
                }
            }
            Event::Exited { instance, exit } => self.exited(instance, exit, now),
            Event::LockState { instance, state } => self.lock_state(instance, state, now),
            Event::LockScreenStuck { pid } => {
                let is_it = |slot: &Slot| {
                    let run = slot.state.run();
                    slot.part.role == Role::Lock && run.is_some_and(|run| run.pid == Some(pid))
                };
                if let Some(i) = self.slots.iter().position(is_it) {
                    // It wouldn't hear anything else.
                    self.kill(i, Some("It didn't answer.".into()), now);
                }
            }
            Event::Ask { ticket, request } => self.ask(ticket, request, now),
            Event::MayLeave {
                ticket,
                how,
                answer,
            } => match answer {
                Ok(()) if how == How::Sleep => {
                    if self.locks_before_sleep() {
                        self.cover(Some(Waiter::Sleep { ticket }), now);
                    } else {
                        self.effects.push(Effect::Sleep { ticket });
                    }
                }
                Ok(()) => {
                    self.leave(how, true, None);
                    self.answer(ticket, Ok(Answer::Done));
                }
                Err(refusal) => self.answer(ticket, Err(refusal)),
            },
            Event::LockNow => {
                if self.can_lock() {
                    self.cover(None, now);
                }
            }
            Event::SleepComing => {
                if self.locks_before_sleep() {
                    self.cover(Some(Waiter::Inhibitor), now);
                } else {
                    self.effects.push(Effect::SleepMayGo);
                }
            }
            Event::StateKept => {
                if let Phase::Keeping { until, .. } = &mut self.phase {
                    *until = now;
                }
            }
            Event::EndNow => self.leave(How::SignOut, false, None),
        }
    }

    // ---- Requests ----

    fn ask(&mut self, ticket: Ticket, request: Request, now: Instant) {
        if let Phase::Leaving { how, .. } = &mut self.phase {
            match request {
                // Signing out can still become a shutdown, but not the other way round.
                Request::Leave {
                    how: How::SignOut, ..
                } => self.answer(ticket, Ok(Answer::Done)),
                Request::Leave {
                    how: more @ (How::Restart | How::ShutDown),
                    ..
                } => {
                    *how = more;
                    self.answer(ticket, Ok(Answer::Done));
                }
                _ => self.answer(ticket, Err(ending())),
            }
            return;
        }
        match request {
            Request::Restart { part } => {
                if let Err(refusal) = self.restart(&part, ticket) {
                    self.answer(ticket, Err(refusal));
                }
            }
            Request::Replace { plan } => {
                if let Err(refusal) = self.replace(plan, ticket) {
                    self.answer(ticket, Err(refusal));
                }
            }
            Request::Open { app, files, token } => self.open(app, files, token, ticket),
            Request::End { pid } => {
                self.end(pid, now);
                self.answer(ticket, Ok(Answer::Done));
            }
            Request::Lock => match self.may_lock() {
                Ok(()) => self.cover(Some(Waiter::Caller(ticket)), now),
                Err(refusal) => self.answer(ticket, Err(refusal)),
            },
            Request::Leave { how, anyway } => match how {
                How::SignOut => {
                    self.answer(ticket, Ok(Answer::Done));
                    self.leave(how, true, None);
                }
                // Asked first, because a refusal should change nothing.
                How::Restart | How::ShutDown | How::Sleep => {
                    self.anyway = anyway;
                    self.effects.push(Effect::AskToLeave {
                        ticket,
                        how,
                        anyway,
                    });
                }
            },
        }
    }

    /// One of Doma's own apps would come back if it was just killed, as after a crash. Its parts do come back.
    fn end(&mut self, pid: u32, now: Instant) {
        let is_it = |slot: &Slot| slot.state.run().is_some_and(|run| run.pid == Some(pid));
        let Some(i) = self.slots.iter().position(is_it) else {
            return self.effects.push(Effect::End { pid });
        };
        if self.slots[i].part.role == Role::App {
            self.slots[i].open = false;
        }
        self.kill(i, None, now);
    }

    fn restart(&mut self, name: &str, ticket: Ticket) -> Result<(), Refusal> {
        if !matches!(self.phase, Phase::Running) {
            return Err(replacing());
        }
        let Some(i) = self.slots.iter().position(|slot| slot.part.name == name) else {
            return Err(Refusal::new(
                Code::NotFound,
                format!("There is no part called \"{name}\"."),
            ));
        };
        let has_proxy = self.plan.has(Role::Proxy);
        let slot = &mut self.slots[i];
        match slot.part.role {
            Role::App if !slot.open => {
                return Err(Refusal::new(
                    Code::NotFound,
                    format!("\"{name}\" isn't open."),
                ));
            }
            Role::Lock if !self.lock.locked && !self.lock.picture => {
                return Err(Refusal::new(
                    Code::Refused,
                    "The lock screen only runs while the screen is locked.",
                ));
            }
            Role::Proxy if self.careful => return Err(would_close_windows()),
            Role::Compositor if self.careful && !has_proxy => return Err(would_close_windows()),
            _ => {}
        }
        slot.bounce = true;
        slot.failures = 0;
        slot.restarts += 1;
        slot.restarting.push(ticket);
        Ok(())
    }

    fn replace(&mut self, to: Arc<Plan>, ticket: Ticket) -> Result<(), Refusal> {
        if !matches!(self.phase, Phase::Running) {
            return Err(replacing());
        }
        if to.build == self.plan.build {
            // Nothing changed, nothing done.
            self.answer(ticket, Ok(Answer::Done));
            return Ok(());
        }
        if self.plan.only_apps_changed(&to) {
            // Keep open windows. start() takes the new program the next time
            // an app opens, also when History has just put an older one back.
            for (slot, part) in self.slots.iter_mut().zip(&to.parts) {
                slot.part = part.clone();
                // The profile service checks callers against its own build's bin directory.
                // It gives up its place after the switch, so expect its exit even if it beats our signal.
                if part.name == "profile-service" {
                    slot.bounce = true;
                    slot.failures = 0;
                    slot.restarts += 1;
                }
            }
            self.plan = to;
            self.effects
                .push(Effect::BuildChanged(self.plan.build.clone()));
            self.answer(ticket, Ok(Answer::Done));
            return Ok(());
        }
        if self.careful && !(self.plan.has(Role::Proxy) && to.has(Role::Proxy)) {
            return Err(would_close_windows());
        }
        if (self.lock.locked || self.lock.picture) && !to.has(Role::Lock) {
            return Err(Refusal::new(
                Code::Refused,
                "That version has no lock screen. Unlock the screen first.",
            ));
        }
        if let Some(trial) = self.trial.take() {
            self.previous = Some(trial.from);
        }
        self.phase = Phase::Down(Move {
            to,
            from: self.plan.clone(),
            ticket: Some(ticket),
            back: None,
        });
        Ok(())
    }

    fn open(&mut self, app: String, files: Vec<String>, token: String, ticket: Ticket) {
        let own = self
            .slots
            .iter_mut()
            .filter(|slot| slot.part.role == Role::App || slot.part.opens)
            .find(|slot| names::same(&slot.part.name, &app));
        let Some(slot) = own else {
            self.effects.push(Effect::Launch {
                app,
                files,
                token,
                ticket,
            });
            return;
        };
        if let State::Starting { run, .. } | State::Up { run, .. } = slot.state
            && let Some(pid) = run.pid
            && !slot.bounce
            && matches!(self.phase, Phase::Running | Phase::Up(_))
        {
            self.effects.push(Effect::Show {
                app: slot.part.name.clone(),
                pid,
                files,
                token,
                ticket,
            });
            return;
        }
        if slot.part.role != Role::App {
            // It starts by itself, or has failed too often.
            let text = format!("\"{app}\" isn't running at the moment.");
            self.answer(ticket, Err(Refusal::new(Code::Unavailable, text)));
            return;
        }
        if slot.state == State::Failed {
            slot.state = State::Off;
            slot.failures = 0;
        }
        slot.open = true;
        slot.files.extend(files);
        slot.token = token;
        slot.opening.push(ticket);
    }

    /// `asked`: somebody wants to go, and not only a program.
    fn leave(&mut self, how: How, asked: bool, error: Option<String>) {
        match std::mem::replace(&mut self.phase, Phase::Over) {
            Phase::Leaving {
                how: before,
                error: first,
            } => {
                // Whoever wanted a restart or a shutdown gets it.
                let how = if how == How::SignOut { before } else { how };
                self.phase = Phase::Leaving {
                    how,
                    error: first.or(error),
                };
                return;
            }
            Phase::Down(change) | Phase::Keeping { change, .. } | Phase::Up(change) => {
                if let Some(ticket) = change.ticket {
                    self.answer(ticket, Err(ending()));
                }
            }
            Phase::Running | Phase::Over => {}
        }
        self.phase = Phase::Leaving { how, error };
        self.trial = None;
        self.previous = None;
        for i in 0..self.slots.len() {
            let slot = &mut self.slots[i];
            let mut tickets = std::mem::take(&mut slot.restarting);
            tickets.append(&mut slot.opening);
            for ticket in tickets {
                self.answer(ticket, Err(ending()));
            }
        }
        for waiter in std::mem::take(&mut self.lock.waiting) {
            match waiter {
                Waiter::Caller(ticket) | Waiter::Sleep { ticket } => {
                    self.answer(ticket, Err(ending()));
                }
                Waiter::Inhibitor => self.effects.push(Effect::SleepMayGo),
            }
        }
        // Their apps are asked to end now, too.
        for run in std::mem::take(&mut self.retired) {
            self.effects.push(Effect::Signal {
                instance: run.instance,
                signal: Signal::Terminate,
            });
        }
        self.effects.push(Effect::Ending { asked });
    }

    // ---- The lock ----

    pub fn can_lock(&self) -> bool {
        // On the way to another build, that one has to be able to open the session again.
        let target = match &self.phase {
            Phase::Down(change) | Phase::Keeping { change, .. } | Phase::Up(change) => &change.to,
            Phase::Leaving { .. } | Phase::Over => return false,
            Phase::Running => &self.plan,
        };
        target.has(Role::Lock) && self.plan.has(Role::Lock)
    }

    /// Whether sleeping needs the password afterwards. `false` if the owner has turned it off. Whoever asks for the lock still gets
    /// it, and a session that is locked already stays locked.
    pub fn lock_with_sleep(&mut self, locks: bool) {
        self.lock.sleeps_open = !locks;
    }

    fn locks_before_sleep(&self) -> bool {
        self.can_lock() && (self.lock.locked || !self.lock.sleeps_open)
    }

    fn may_lock(&self) -> Result<(), Refusal> {
        if self.can_lock() {
            return Ok(());
        }
        Err(Refusal::new(
            Code::Unavailable,
            "This version has no lock screen, so nothing could unlock the screen again.",
        ))
    }

    fn cover(&mut self, waiter: Option<Waiter>, now: Instant) {
        self.lock.locked = true;
        self.lock.waiting.extend(waiter);
        match self.compositor().and_then(|slot| slot.state.run()) {
            // Without a compositor, there is nothing to see. The next one starts locked.
            None => self.covered(),
            Some(_) if self.lock.covered => self.covered(),
            // It was started locked, and is about to say so.
            Some(_) if self.lock.unproven => {}
            Some(run) => {
                if self.lock.asked.is_none() {
                    // One that is only starting can't answer before it is up.
                    let starting = self.compositor().and_then(|slot| match slot.state {
                        State::Starting { deadline, .. } => Some(deadline),
                        _ => None,
                    });
                    self.lock.asked = Some(starting.unwrap_or(now) + COVER_WITHIN);
                    self.effects.push(Effect::Cover {
                        instance: run.instance,
                    });
                }
            }
        }
    }

    /// Nobody can see the session any more.
    fn covered(&mut self) {
        for waiter in std::mem::take(&mut self.lock.waiting) {
            match waiter {
                Waiter::Caller(ticket) => self.answer(ticket, Ok(Answer::Done)),
                Waiter::Sleep { ticket } => self.effects.push(Effect::Sleep { ticket }),
                Waiter::Inhibitor => self.effects.push(Effect::SleepMayGo),
            }
        }
    }

    fn lock_state(&mut self, instance: Instance, state: LockState, now: Instant) {
        let Some(i) = self.find(instance) else { return };
        if self.slots[i].part.role != Role::Compositor {
            return;
        }
        if state == LockState::Picture && !self.lock.unproven {
            // If it was asked to lock meanwhile, that is still to come.
            self.lock.picture = true;
            return;
        }
        self.lock.picture = false;
        if state.is_covered() && state != LockState::Picture {
            self.lock.locked = true;
            self.lock.covered = true;
            self.lock.unproven = false;
            self.lock.asked = None;
            self.covered();
            if let State::Starting {
                half: true, x11, ..
            } = &mut self.slots[i].state
            {
                let x11 = x11.take();
                self.up(i, x11, now);
            }
        } else if self.lock.unproven {
            self.lock.unproven = false;
            self.kill(
                i,
                Some("It showed the session although the screen was locked.".into()),
                now,
            );
        } else if self.lock.asked.is_none() {
            self.lock.locked = false;
            self.lock.covered = false;
        }
        // Otherwise it was sent before the compositor read that it should cover.
    }

    // ---- What processes do ----

    fn spawned(&mut self, instance: Instance, pid: u32, now: Instant) {
        let Some(i) = self.find(instance) else { return };
        let slot = &mut self.slots[i];
        if let State::Starting { run, .. } | State::Up { run, .. } | State::Stopping { run, .. } =
            &mut slot.state
        {
            run.pid = Some(pid);
        }
        let started = slot.part.ready == ReadyWhen::Started;
        let starting = matches!(slot.state, State::Starting { .. });
        let is_lock = slot.part.role == Role::Lock;
        for ticket in std::mem::take(&mut slot.opening) {
            self.answer(ticket, Ok(Answer::Pid(pid)));
        }
        if started && starting {
            self.up(i, None, now);
        }
        if is_lock && let Some(compositor) = self.compositor().and_then(|slot| slot.state.run()) {
            self.effects.push(Effect::LockScreen {
                compositor: compositor.instance,
                pid,
            });
        }
    }

    fn ready(&mut self, instance: Instance, x11: Option<String>, now: Instant) {
        let Some(i) = self.find(instance) else { return };
        let is_compositor = self.slots[i].part.role == Role::Compositor;
        let State::Starting {
            half, x11: kept, ..
        } = &mut self.slots[i].state
        else {
            return;
        };
        if is_compositor && self.lock.unproven {
            *half = true;
            *kept = x11;
        } else {
            self.up(i, x11, now);
        }
    }

    fn up(&mut self, i: usize, x11: Option<String>, now: Instant) {
        let slot = &mut self.slots[i];
        let Some(run) = slot.state.run() else { return };
        slot.state = State::Up { run, since: now };
        slot.files.clear();
        slot.token.clear();
        slot.last_words = None;
        let is_compositor = slot.part.role == Role::Compositor;
        for ticket in std::mem::take(&mut slot.restarting) {
            self.answer(ticket, Ok(Answer::Done));
        }
        if is_compositor {
            self.effects.push(Effect::CompositorUp { x11 });
        }
    }

    fn exited(&mut self, instance: Instance, exit: Exit, now: Instant) {
        self.retired.retain(|run| run.instance != instance);
        let Some(i) = self.find(instance) else { return };
        let role = self.slots[i].part.role;
        let before = std::mem::replace(&mut self.slots[i].state, State::Off);
        let last_words = self.slots[i].last_words.take();

        if role == Role::Compositor {
            // Whatever it showed is gone with it. The next one doesn't know since when nobody has been there, so behind a picture
            // it starts locked. That asks for a password too early, and never too late. If the owner has turned it off, nobody
            // needs one.
            let was_picture = std::mem::take(&mut self.lock.picture);
            self.lock.locked |= was_picture && !self.lock.sleeps_open;
            self.lock.covered = false;
            self.lock.unproven = false;
            self.lock.asked = None;
            self.covered();
            self.pardon(now);
        }

        let why = match before {
            State::Stopping { blame: None, .. } => return,
            State::Stopping {
                blame: Some(why), ..
            } => why,
            _ if !self.wanted(i) => return,
            State::Starting { .. } => {
                last_words.unwrap_or_else(|| format!("{exit} It wasn't ready yet."))
            }
            State::Up { since, .. } => {
                if now.saturating_duration_since(since) >= STEADY {
                    self.slots[i].failures = 0;
                }
                if self.lost_its_compositor(i) {
                    // Not its fault, and not the owner's wish. It starts again once there is a compositor.
                    return;
                }
                if role == Role::App && exit.on_purpose() {
                    let slot = &mut self.slots[i];
                    slot.open = false;
                    slot.closed_at = Some(now);
                    slot.failures = 0;
                    return;
                }
                if role == Role::Greeter && exit.on_purpose() {
                    self.leave(How::SignOut, false, None);
                    return;
                }
                last_words.unwrap_or_else(|| exit.to_string())
            }
            State::Off | State::Pause { .. } | State::Failed => return,
        };
        self.failed(i, why, now);
    }

    fn lost_its_compositor(&self, i: usize) -> bool {
        let Some(compositor) = self.compositor() else {
            return false;
        };
        self.slots[i].part.after.contains(&compositor.part.name)
            && !matches!(compositor.state, State::Up { .. })
    }

    /// The compositor is gone. What ended a moment ago probably noticed that before the session manager did.
    fn pardon(&mut self, now: Instant) {
        let Some(name) = self.compositor().map(|slot| slot.part.name.clone()) else {
            return;
        };
        let together =
            |at: Option<Instant>| at.is_some_and(|at| now.saturating_duration_since(at) < TOGETHER);
        for slot in &mut self.slots {
            if !slot.part.after.contains(&name) {
                continue;
            }
            if together(slot.closed_at.take()) {
                slot.open = true;
            }
            if together(slot.failed_at.take()) && matches!(slot.state, State::Pause { .. }) {
                slot.failures = slot.failures.saturating_sub(1);
                slot.state = State::Off;
            }
        }
    }

    fn failed(&mut self, i: usize, why: String, now: Instant) {
        let on_the_way = matches!(&self.phase, Phase::Up(change) if change.back.is_none());
        let on_trial = on_the_way || self.trial.is_some();
        let slot = &mut self.slots[i];
        slot.failures += 1;
        slot.restarts += 1;
        slot.failed_at = Some(now);
        let (name, role, failures) = (slot.part.name.clone(), slot.part.role, slot.failures);
        tracing::warn!(part = name, failures, "stopped: {why}");

        match role {
            Role::Compositor => {
                if on_trial {
                    self.go_back(why);
                } else if failures < LIMIT {
                    let slot = &mut self.slots[i];
                    slot.without_state = failures == LIMIT - 1;
                    slot.state = pause(failures, now);
                } else if self.previous.is_some() {
                    self.go_back(why);
                } else {
                    self.give_up(format!("The desktop stopped {LIMIT} times in a row. {why}"));
                }
            }
            // These two never fail for good. Without the lock screen nobody gets back in, and without the proxy no app shows.
            Role::Lock | Role::Proxy => {
                slot.state = State::Pause {
                    until: now + patient_delay(failures),
                };
                if failures >= LIMIT && on_trial {
                    self.go_back(format!("\"{name}\" doesn't start. {why}"));
                }
            }
            Role::Greeter if failures >= LIMIT => {
                self.give_up(format!("The sign-in screen doesn't start. {why}"));
            }
            Role::Part | Role::App if failures >= LIMIT => {
                slot.state = State::Failed;
                slot.open = false;
                let required = slot.part.required;
                let mut tickets = std::mem::take(&mut slot.restarting);
                tickets.append(&mut slot.opening);
                for ticket in tickets {
                    let text = format!("\"{name}\" doesn't start. {why}");
                    self.answer(ticket, Err(Refusal::new(Code::Failed, text)));
                }
                if required && on_trial {
                    self.go_back(format!("\"{name}\" doesn't start. {why}"));
                } else {
                    self.effects.push(Effect::Notice {
                        title: format!("\"{name}\" stopped working"),
                        text: format!("It stopped {LIMIT} times in a row. {why}"),
                    });
                }
            }
            Role::Part | Role::App | Role::Greeter => slot.state = pause(failures, now),
        }
    }

    /// The build that runs now isn't good. Return to the one before.
    fn go_back(&mut self, why: String) {
        let (to, ticket, why) = match std::mem::replace(&mut self.phase, Phase::Running) {
            // The one we went back to doesn't run either. The first reason is the one that matters.
            Phase::Up(Move {
                ticket,
                back: Some(first),
                ..
            }) => (self.previous.take(), ticket, first),
            Phase::Up(change) => (Some(change.from), change.ticket, why),
            Phase::Running => (
                self.trial
                    .take()
                    .map(|trial| trial.from)
                    .or_else(|| self.previous.take()),
                None,
                why,
            ),
            other => {
                self.phase = other;
                return;
            }
        };
        self.trial = None;
        // Never the same one twice, or two bad builds could take turns forever.
        if self
            .previous
            .as_ref()
            .is_some_and(|p| to.as_ref().is_some_and(|to| p.build == to.build))
        {
            self.previous = None;
        }
        let refuse = |text: String| Refusal::new(Code::Failed, text);
        match to {
            Some(to) if !self.lock.locked || to.has(Role::Lock) => {
                self.phase = Phase::Down(Move {
                    to,
                    from: self.plan.clone(),
                    ticket,
                    back: Some(why),
                });
            }
            // Nothing could unlock the session there. The greeter can let the owner in again.
            Some(_) | None => {
                if let Some(ticket) = ticket {
                    self.answer(
                        ticket,
                        Err(refuse(format!(
                            "The new version of the desktop doesn't start. {why}"
                        ))),
                    );
                }
                self.give_up(format!("The desktop doesn't start. {why}"));
            }
        }
    }

    fn give_up(&mut self, why: String) {
        self.leave(How::SignOut, false, Some(why));
    }

    // ---- Towards what should be ----

    /// Whether part `i` should be running now.
    fn wanted(&self, i: usize) -> bool {
        let slot = &self.slots[i];
        let in_general = match slot.part.role {
            Role::App => slot.open,
            Role::Lock => self.lock.locked || self.lock.picture,
            Role::Part | Role::Compositor | Role::Proxy | Role::Greeter => true,
        };
        let now = match &self.phase {
            Phase::Running | Phase::Up(_) => true,
            // The app proxy goes along, because apps are connected to it. If it has stopped, the next build starts its own.
            Phase::Down(change) | Phase::Keeping { change, .. } => {
                slot.part.role == Role::Proxy
                    && change.to.has(Role::Proxy)
                    && matches!(slot.state, State::Starting { .. } | State::Up { .. })
            }
            Phase::Leaving { .. } | Phase::Over => false,
        };
        in_general && now && !slot.bounce
    }

    /// One round over everything. Returns whether anything changed.
    fn settle(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if self.lock.asked.is_some_and(|deadline| now >= deadline) {
            self.lock.asked = None;
            if let Some(i) = self
                .slots
                .iter()
                .position(|s| s.part.role == Role::Compositor)
            {
                self.kill(i, Some("It didn't cover the session in time.".into()), now);
            }
            changed = true;
        }
        for i in 0..self.slots.len() {
            // Going back or leaving can change the list on the way.
            if i < self.slots.len() {
                changed |= self.step(i, now);
            }
        }
        changed | self.advance(now)
    }

    /// Brings part `i` one step closer to what it should be.
    fn step(&mut self, i: usize, now: Instant) -> bool {
        let wanted = self.wanted(i);
        let bounce = self.slots[i].bounce;
        match self.slots[i].state.clone() {
            State::Off if bounce => {
                self.slots[i].bounce = false;
                true
            }
            State::Off if wanted && self.may_start(i) => {
                self.start(i, now);
                true
            }
            State::Pause { until } if !wanted || now >= until => {
                self.slots[i].state = State::Off;
                true
            }
            State::Failed if bounce => {
                self.slots[i].state = State::Off;
                true
            }
            State::Starting { run, .. } | State::Up { run, .. } if !wanted && self.may_stop(i) => {
                let within = self.slots[i].part.stop_within;
                self.slots[i].state = State::Stopping {
                    run,
                    deadline: now + within,
                    stage: Stage::Asked,
                    blame: None,
                };
                self.signal(run, Signal::Terminate);
                true
            }
            State::Starting { run, deadline, .. } if now >= deadline => {
                let within = self.slots[i].part.ready_within.as_secs_f64();
                self.slots[i].state = State::Stopping {
                    run,
                    deadline: now + SIGNAL_WITHIN,
                    stage: Stage::Told,
                    blame: Some(format!("It wasn't ready after {within} seconds.")),
                };
                self.signal(run, Signal::Terminate);
                true
            }
            State::Stopping {
                run,
                deadline,
                stage,
                blame,
            } if now >= deadline => {
                match stage {
                    Stage::Asked | Stage::Told => {
                        self.slots[i].state = State::Stopping {
                            run,
                            deadline: now + SIGNAL_WITHIN,
                            stage: Stage::Killed,
                            blame,
                        };
                        self.signal(run, Signal::Kill);
                    }
                    // The kernel can't end it, because it waits for a device. Nobody else should wait, too.
                    Stage::Killed => {
                        tracing::error!(part = self.slots[i].part.name, "can't be killed");
                        self.exited(run.instance, Exit::Signal(9), now);
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Whether everything that part `i` relies on is there.
    fn may_start(&self, i: usize) -> bool {
        self.slots[i].part.after.iter().all(|name| {
            let Some(j) = self.slots.iter().position(|slot| &slot.part.name == name) else {
                return true;
            };
            match self.slots[j].state {
                State::Up { .. } => true,
                // A part that has given up mustn't keep the others from running.
                State::Failed => true,
                _ => !self.wanted(j) && self.slots[j].part.role != Role::Compositor,
            }
        })
    }

    /// Whether nothing that has to stop as well still relies on part `i`.
    fn may_stop(&self, i: usize) -> bool {
        let name = &self.slots[i].part.name;
        // Services such as the profile service go last, because apps may still be saving through them.
        let last = self.is_service(i);
        !self.slots.iter().enumerate().any(|(j, other)| {
            j != i
                && other.state.run().is_some()
                && !self.wanted(j)
                && (other.part.after.contains(name) || (last && !self.is_service(j)))
        })
    }

    fn is_service(&self, i: usize) -> bool {
        let compositor = self.compositor().map(|slot| &slot.part.name);
        let part = &self.slots[i].part;
        part.role == Role::Part && !compositor.is_some_and(|name| part.after.contains(name))
    }

    fn start(&mut self, i: usize, now: Instant) {
        let instance = self.next_instance;
        self.next_instance += 1;
        let slot = &mut self.slots[i];
        let is_compositor = slot.part.role == Role::Compositor;
        slot.state = State::Starting {
            run: Run {
                instance,
                pid: None,
            },
            deadline: now + slot.part.ready_within,
            half: false,
            x11: None,
        };
        slot.last_words = None;
        slot.file = slot.part.file.clone();
        slot.can_retire = false;
        let start = Start {
            instance,
            part: slot.part.clone(),
            plan: self.plan.clone(),
            locked: is_compositor && self.lock.locked,
            without_state: std::mem::take(&mut slot.without_state),
            files: slot.files.clone(),
            token: slot.token.clone(),
        };
        if is_compositor {
            self.lock.unproven = self.lock.locked;
            self.lock.covered = false;
            self.lock.asked = None;
        }
        self.effects.push(Effect::Start(start));
    }

    fn kill(&mut self, i: usize, blame: Option<String>, now: Instant) {
        let (run, blame) = match &self.slots[i].state {
            State::Starting { run, .. } | State::Up { run, .. } => (*run, blame),
            // It was on its way out already, which isn't a failure.
            State::Stopping { run, blame, .. } => (*run, blame.clone()),
            State::Off | State::Pause { .. } | State::Failed => return,
        };
        self.slots[i].state = State::Stopping {
            run,
            deadline: now + SIGNAL_WITHIN,
            stage: Stage::Killed,
            blame,
        };
        self.signal(run, Signal::Kill);
    }

    fn signal(&mut self, run: Run, signal: Signal) {
        self.effects.push(Effect::Signal {
            instance: run.instance,
            signal,
        });
    }

    /// Moves on to the next phase when this one is done.
    fn advance(&mut self, now: Instant) -> bool {
        match &self.phase {
            Phase::Running => {
                if let Some(trial) = &self.trial
                    && now >= trial.until
                {
                    // It is good. The one before stays in reserve.
                    self.previous = self.trial.take().map(|trial| trial.from);
                    return true;
                }
                if !self.started_up && self.everything_started() {
                    self.started_up = true;
                    self.effects.push(Effect::Startup);
                    return true;
                }
                false
            }
            Phase::Down(change) => {
                let going_back = change.back.is_some();
                // An app proxy that is only starting can have apps before anybody has read that it is ready. Another session
                // manager couldn't go on from there: see `between`.
                let still = (0..self.slots.len()).any(|i| match &self.slots[i].state {
                    State::Starting { .. } => true,
                    state => state.run().is_some() && !self.wanted(i),
                });
                if still {
                    return false;
                }
                let Phase::Down(change) = std::mem::replace(&mut self.phase, Phase::Running) else {
                    return false;
                };
                self.phase = Phase::Keeping {
                    change,
                    until: now + KEEP_WITHIN,
                };
                self.effects.push(Effect::KeepState { going_back });
                true
            }
            Phase::Keeping { until, .. } if now >= *until => {
                let Phase::Keeping { change, .. } =
                    std::mem::replace(&mut self.phase, Phase::Running)
                else {
                    return false;
                };
                self.take_over(change.to.clone());
                self.phase = Phase::Up(change);
                true
            }
            Phase::Up(_) => {
                let ready = self.slots.iter().all(|slot| {
                    !slot.part.required
                        || slot.part.role == Role::App
                        || matches!(slot.state, State::Up { .. } | State::Failed)
                });
                if !ready {
                    return false;
                }
                let Phase::Up(change) = std::mem::replace(&mut self.phase, Phase::Running) else {
                    return false;
                };
                self.arrived(change, now);
                true
            }
            Phase::Leaving { how, error } => {
                if self.slots.iter().any(|slot| slot.state.run().is_some()) {
                    return false;
                }
                self.effects.push(Effect::Finished {
                    how: *how,
                    error: error.clone(),
                });
                self.phase = Phase::Over;
                true
            }
            Phase::Keeping { .. } | Phase::Over => false,
        }
    }

    fn everything_started(&self) -> bool {
        self.slots.iter().all(|slot| match slot.part.role {
            Role::Compositor => matches!(slot.state, State::Up { .. }),
            Role::Part | Role::Proxy => matches!(slot.state, State::Up { .. } | State::Failed),
            Role::Greeter | Role::Lock | Role::App => true,
        })
    }

    /// The parts of another build take the places of the ones that have stopped.
    fn take_over(&mut self, plan: Arc<Plan>) {
        let mut before = std::mem::take(&mut self.slots);
        for old in &mut before {
            // Whoever wanted a restart has got one.
            for ticket in std::mem::take(&mut old.restarting) {
                self.answer(ticket, Ok(Answer::Done));
            }
        }
        self.slots = plan.parts.iter().cloned().map(Slot::new).collect();
        for slot in &mut self.slots {
            let same = |old: &Slot| match slot.part.role {
                Role::Proxy => old.part.role == Role::Proxy,
                role => old.part.role == role && names::same(&old.part.name, &slot.part.name),
            };
            if slot.part.role == Role::App
                && let Some(at) = self
                    .left_out
                    .iter()
                    .position(|name| names::same(name, &slot.part.name))
            {
                self.left_out.swap_remove(at);
                slot.open = true;
            }
            let Some(old) = before.iter().position(same) else {
                continue;
            };
            let old = before.swap_remove(old);
            slot.restarts = old.restarts;
            slot.open |= old.open;
            slot.files = old.files;
            slot.token = old.token;
            slot.opening = old.opening;
            if slot.part.role == Role::Proxy {
                if let State::Up {
                    run:
                        Run {
                            instance,
                            pid: Some(pid),
                        },
                    ..
                } = old.state
                    && old.can_retire
                    && old.file != slot.part.file
                {
                    // Another program. It takes the apps that come from now on, and the old one keeps those that it has.
                    self.retired.push(Running { instance, pid });
                    self.effects.push(Effect::Signal {
                        instance,
                        signal: Signal::Retire,
                    });
                    continue;
                }
                // It never stopped. If it does, the new one takes its place.
                slot.state = old.state;
                slot.failures = old.failures;
                slot.file = old.file;
                slot.can_retire = old.can_retire;
            }
        }
        for old in before {
            if old.open && !self.left_out.contains(&old.part.name) {
                self.left_out.push(old.part.name.clone());
            }
            for ticket in old.opening {
                let text = format!("This version has no app called \"{}\".", old.part.name);
                self.answer(ticket, Err(Refusal::new(Code::NotFound, text)));
            }
        }
        self.plan = plan;
        self.effects
            .push(Effect::BuildChanged(self.plan.build.clone()));
    }

    /// The other build is up.
    fn arrived(&mut self, change: Move, now: Instant) {
        let Some(why) = change.back else {
            if let Some(ticket) = change.ticket {
                self.answer(ticket, Ok(Answer::Done));
            }
            self.trial = Some(Trial {
                from: change.from,
                until: now + TRIAL,
            });
            return;
        };
        let text = format!("The new version of the desktop doesn't start. {why}");
        if let Some(ticket) = change.ticket {
            self.answer(ticket, Err(Refusal::new(Code::Failed, text.clone())));
        }
        self.effects.push(Effect::Notice {
            title: "The previous desktop is back".into(),
            text,
        });
    }

    // ---- Small things ----

    fn find(&self, instance: Instance) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| slot.state.run().is_some_and(|run| run.instance == instance))
    }

    fn compositor(&self) -> Option<&Slot> {
        self.slots
            .iter()
            .find(|slot| slot.part.role == Role::Compositor)
    }

    /// Never offer the app a compositor that is starting or going away.
    pub(crate) fn running_compositor(&self) -> Option<Instance> {
        match (&self.phase, &self.compositor()?.state) {
            (Phase::Running, State::Up { run, .. }) => Some(run.instance),
            _ => None,
        }
    }

    fn answer(&mut self, ticket: Ticket, answer: Result<Answer, Refusal>) {
        self.effects.push(Effect::Answer { ticket, answer });
    }

    fn report(&mut self) {
        let mut parts = self.parts();
        for gone in &self.reported {
            // An app that was closed isn't on the list any more, but whoever watches wants to know.
            if gone.state != "stopped" && !parts.iter().any(|part| part.name == gone.name) {
                parts.push(types::Part {
                    pid: None,
                    state: "stopped".into(),
                    ..gone.clone()
                });
            }
        }
        for part in &parts {
            if !self.reported.contains(part) {
                self.effects.push(Effect::PartChanged(part.clone()));
            }
        }
        self.reported = parts;
        if self.reported_locked != self.lock.locked {
            self.reported_locked = self.lock.locked;
            self.effects.push(Effect::LockedChanged(self.lock.locked));
        }
        // Whoever only locks the screen may sit there, and that is the locked hint.
        if self.reported_idle != self.lock.picture {
            self.reported_idle = self.lock.picture;
            self.effects.push(Effect::IdleChanged(self.lock.picture));
        }
    }
}

fn pause(failures: u32, now: Instant) -> State {
    // At once, because most crashes are chance. Then a moment later, in case something else has to come up first.
    let delay = match failures {
        0 | 1 => Duration::ZERO,
        _ => Duration::from_secs(1),
    };
    State::Pause { until: now + delay }
}

/// For parts that are started again for as long as it takes: a quarter of a second, then twice as long each time, up to
/// half a minute.
fn patient_delay(failures: u32) -> Duration {
    Duration::from_millis(250 << failures.saturating_sub(1).min(7)).min(Duration::from_secs(30))
}

fn ending() -> Refusal {
    Refusal::new(Code::Busy, "The session is ending.")
}

fn replacing() -> Refusal {
    Refusal::new(
        Code::Busy,
        "The desktop is being replaced. Try again in a moment.",
    )
}

fn would_close_windows() -> Refusal {
    Refusal::new(
        Code::Refused,
        "This waits for your next sign-in, because it would close the windows of your apps now.",
    )
}

#[cfg(test)]
mod tests;
