//! Runs steps on a [`Screen`]. No sockets and no clock of its own, so tests drive it with made-up time.
//!
//! Every step is a small state machine that waits for the screen to say something and never asks on a timer. Only one
//! connection at a time uses the pointer and the keyboard. Reading and waiting goes on beside it.

use crate::keys::{Chord, Modifier};
use crate::matching::{Control, Miss, Place, Seen, View, area_of, expectation, unmet, wording};
use crate::picture::Picture;
use crate::programs::{Ended, OWN_APPS, Programs};
use crate::protocol::{
    Action, Button, Display, Failure, Node, Outcome, Rect, Reply, Request, Stats, Target, Until,
    VERSION,
};
use crate::screen::{Area, Code, Costs, Input, Refusal, Screen};
use crate::stats::{Measurement, Reading, add_frame_times};
use crate::strict::{LONGEST_WAIT, read_action};
use rustix::event::{EventfdFlags, eventfd};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// How long an app may take to answer input, or to describe what it shows.
pub const ANSWER: Duration = Duration::from_secs(5);
/// How long a program may take from its start to its first window.
pub const FIRST_WINDOW: Duration = Duration::from_secs(30);
/// How long a program whose last window is gone may take to end, so that a crash is seen as one.
const LAST_BREATH: Duration = Duration::from_millis(500);
/// What brings a control into view that is scrolled away.
const SHOW: &str = "scroll-into-view";
/// How often the pointer follows a control that moves away from it.
const TRIES: u32 = 3;

/// Who is at the other end of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// The person the screen belongs to. Only they can hand back what they took over.
    Owner,
    Agent,
}

/// Where the engine puts files. Without a folder, there are no pictures or logs.
#[derive(Debug, Clone, Default)]
pub struct Folders {
    /// Pictures from `capture` and of failures.
    pub pictures: Option<PathBuf>,
    /// What programs write, and `input.jsonl` with every input that was sent.
    pub logs: Option<PathBuf>,
}

pub(crate) struct Engine {
    connections: BTreeMap<u64, Connection>,
    /// The connection that is using the pointer and the keyboard.
    input: Option<u64>,
    taken: Option<Who>,
    paused: Option<Who>,
    /// Someone can connect as the owner, so agents can't undo what the owner did.
    pub owner_listens: bool,
    pub quit: bool,
    pub programs: Programs,
    /// The app a process belongs to, from the windows it had.
    apps: BTreeMap<u32, String>,
    /// How programs ended, the latest for each app.
    ended: BTreeMap<String, (Ended, Instant)>,
    folders: Folders,
    pictures: u64,
    saver: Saver,
    journal: Option<File>,
    began: Instant,
    /// The last frame that was seen, and when.
    last_frame: (u64, Instant),
    /// When something was last typed, clicked or moved here.
    last_input: Option<Instant>,
    /// A button or a key is down.
    pressed: bool,
}

struct Connection {
    who: Who,
    jobs: VecDeque<Job>,
}

struct Job {
    id: u64,
    steps: Vec<Action>,
    step: usize,
    results: Vec<Outcome>,
    phase: Phase,
    /// When the current step began.
    started: Instant,
    /// When the current phase began. Apps get their time to answer from here.
    since: Instant,
    /// What was there before the step.
    before: Option<View>,
    /// The owner took over while this was waiting. Its input is dropped for good.
    dropped: bool,
    /// The control was asked to come into view. Once is enough.
    shown: bool,
    deadline: Option<Instant>,
}

/// What the current step is waiting for.
// There is one of these for each request, and it is hardly ever moved.
#[allow(clippy::large_enum_variant)]
enum Phase {
    Begin,
    /// The pointer has arrived, and the app may react to that before anything is pressed.
    Arriving {
        aim: Aim,
        tries: u32,
    },
    /// The button is down and has moved a little, so that the app can start a drag.
    Dragging {
        from: Aim,
    },
    /// The pointer is over the place to drop at.
    Dropping {
        from: Aim,
        aim: Aim,
        tries: u32,
        /// How often it was moved a little there, for an app that says nothing about itself.
        nudges: u8,
    },
    /// Clicked, so that the text goes to the right place.
    Focusing {
        control: Control,
    },
    /// Everything has been sent, and the app has to answer.
    Reacting {
        control: Option<Control>,
        /// The app or the compositor may refuse it once it has looked at it.
        invoked: bool,
    },
    Waiting {
        until: Instant,
    },
    Quiet {
        until: Instant,
        frame: u64,
    },
    Opening {
        pid: u32,
        app: String,
        known: Vec<u64>,
        until: Instant,
    },
    Measuring {
        until: Instant,
        begun: Instant,
        start: Measurement,
        costs: Costs,
    },
    Saving {
        ticket: u64,
    },
    Failing {
        failure: Box<Failure>,
        ticket: u64,
    },
}

/// Where the pointer goes, and for what.
#[derive(Clone)]
struct Aim {
    /// `None` for a bare point of the screen.
    control: Option<Control>,
    point: (f64, f64),
}

enum Flow {
    /// Something moved on. Look again at once.
    Again,
    /// Until something happens on the screen, or until then.
    Wait(Option<Instant>),
    Done(Box<Outcome>),
    Fail(Box<Trouble>),
}

/// How long an app that says nothing has for each part of a drag. A person is slower than that.
const REST: Duration = Duration::from_millis(100);

/// How often the pointer moves a little over such an app before the drop.
const NUDGES: u8 = 4;

/// Leaves the pointer where it is for a moment.
fn rest(job: &Job, now: Instant) -> Step<()> {
    let until = job.since + REST;
    if now < until {
        return Err(Flow::Wait(Some(until)));
    }
    Ok(())
}

/// A failure on its way to becoming one.
#[derive(Debug)]
struct Trouble {
    code: Code,
    message: String,
    expected: Option<String>,
    actual: Option<String>,
    near: Vec<Node>,
    area: Option<Rect>,
}

impl Trouble {
    fn new(code: Code, message: impl Into<String>) -> Trouble {
        Trouble {
            code,
            message: message.into(),
            expected: None,
            actual: None,
            near: Vec::new(),
            area: None,
        }
    }

    fn about(mut self, control: &Control) -> Trouble {
        self.near = vec![control.node.clone()];
        self.area = Some(control.on_screen());
        self
    }
}

impl From<Trouble> for Flow {
    fn from(trouble: Trouble) -> Flow {
        Flow::Fail(Box::new(trouble))
    }
}

impl From<Refusal> for Flow {
    fn from(refusal: Refusal) -> Flow {
        Trouble::new(refusal.code, refusal.message).into()
    }
}

impl From<Miss> for Trouble {
    fn from(miss: Miss) -> Trouble {
        Trouble {
            near: miss.near,
            area: miss.area,
            ..Trouble::new(miss.code, miss.message)
        }
    }
}

/// What a condition comes to right now.
enum Verdict {
    Met(Option<Node>),
    /// Not yet, but it could still happen.
    Unmet(Trouble),
    /// Waiting won't help.
    Hopeless(Trouble),
}

type Step<T> = Result<T, Flow>;

impl Engine {
    pub fn new(folders: Folders, now: Instant) -> io::Result<Engine> {
        let journal = match &folders.logs {
            Some(logs) => Some(
                File::options()
                    .create(true)
                    .append(true)
                    .open(logs.join("input.jsonl"))?,
            ),
            None => None,
        };
        Ok(Engine {
            connections: BTreeMap::new(),
            input: None,
            taken: None,
            paused: None,
            owner_listens: false,
            quit: false,
            programs: Programs::new(folders.logs.clone())?,
            apps: BTreeMap::new(),
            ended: BTreeMap::new(),
            folders,
            pictures: 0,
            saver: Saver::new()?,
            journal,
            began: now,
            last_frame: (0, now),
            last_input: None,
            pressed: false,
        })
    }

    /// Readable when a picture has been written.
    pub fn saved(&self) -> &OwnedFd {
        &self.saver.wake
    }

    /// Makes the server's descriptor readable, for work that has been put off.
    pub fn wake(&self) {
        let _ = rustix::io::write(&*self.saver.wake, &1u64.to_ne_bytes());
    }

    pub fn connect(&mut self, connection: u64, who: Who) {
        let jobs = VecDeque::new();
        self.connections
            .insert(connection, Connection { who, jobs });
    }

    /// The other end is gone. What it had started stops.
    pub fn disconnect(&mut self, connection: u64, screen: &mut dyn Screen) {
        self.connections.remove(&connection);
        if self.input == Some(connection) {
            self.input = None;
            self.let_go(screen, Instant::now());
        }
    }

    /// Nothing stays pressed after a step that stopped in the middle.
    fn let_go(&mut self, screen: &mut dyn Screen, now: Instant) {
        if self.pressed {
            // If even that is refused, there is nothing left to try.
            let _ = self.send(screen, now, &Input::LetGo);
        }
    }

    /// Requests of this connection that aren't answered yet.
    pub fn unanswered(&self, connection: u64) -> usize {
        self.connections
            .get(&connection)
            .map_or(0, |c| c.jobs.len())
    }

    /// Takes one line. An answer comes back at once if it can't be understood.
    pub fn submit(&mut self, connection: u64, line: &[u8], now: Instant) -> Option<Reply> {
        let (id, steps) = match read_request(line) {
            Ok(request) => request,
            Err(reply) => return Some(*reply),
        };
        let connection = self.connections.get_mut(&connection)?;
        connection.jobs.push_back(Job {
            id,
            steps,
            step: 0,
            results: Vec::new(),
            phase: Phase::Begin,
            started: now,
            since: now,
            before: None,
            dropped: false,
            shown: false,
            deadline: None,
        });
        None
    }

    /// When [`Engine::advance`] has to be called again, even if nothing happens.
    pub fn deadline(&self) -> Option<Instant> {
        self.connections
            .values()
            .filter_map(|c| c.jobs.front()?.deadline)
            .min()
    }

    /// Moves every request on as far as it goes.
    pub fn advance(&mut self, screen: &mut dyn Screen, now: Instant) -> Vec<(u64, Reply)> {
        if screen.frame() != self.last_frame.0 {
            self.last_frame = (screen.frame(), now);
        }
        for ended in self.programs.ended() {
            let app = self
                .apps
                .remove(&ended.pid)
                .unwrap_or_else(|| app_name(&ended.name));
            screen.ended(&ended);
            self.ended.insert(app, (ended, now));
        }
        self.saver.collect();
        let mut replies = Vec::new();
        let mut moved = true;
        while moved {
            moved = false;
            let all: Vec<u64> = self.connections.keys().copied().collect();
            for connection in all {
                let Some(front) = self.connections.get_mut(&connection) else {
                    continue;
                };
                let who = front.who;
                let Some(mut job) = front.jobs.pop_front() else {
                    continue;
                };
                let (reply, progress) = self.drive(&mut job, connection, who, screen, now);
                moved |= progress;
                match reply {
                    Some(reply) => replies.push((connection, reply)),
                    None => {
                        if let Some(back) = self.connections.get_mut(&connection) {
                            back.jobs.push_front(job);
                        }
                    }
                }
            }
        }
        replies
    }

    /// Runs one request until it has to wait. Returns its answer, and whether anything moved.
    fn drive(
        &mut self,
        job: &mut Job,
        connection: u64,
        who: Who,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> (Option<Reply>, bool) {
        let mut moved = false;
        loop {
            if let Phase::Failing { ticket, .. } = &job.phase {
                let ticket = *ticket;
                // Without a picture the failure is still worth having.
                let Some(saved) = self.saver.take(ticket) else {
                    job.deadline = None;
                    return (None, moved);
                };
                if let Phase::Failing { mut failure, .. } =
                    std::mem::replace(&mut job.phase, Phase::Begin)
                {
                    failure.picture = saved.ok();
                    return (Some(answer(job, Some(*failure))), true);
                }
            }
            let Some(action) = job.steps.get(job.step).cloned() else {
                return (Some(answer(job, None)), true);
            };
            match self.step(job, &action, connection, who, screen, now) {
                Flow::Again => moved = true,
                Flow::Wait(until) => {
                    job.deadline = until;
                    return (None, moved);
                }
                Flow::Done(mut outcome) => {
                    let ms = now.saturating_duration_since(self.began).as_millis();
                    outcome.ms = u64::try_from(ms).ok();
                    moved = true;
                    self.free_input(connection);
                    job.results.push(*outcome);
                    job.step += 1;
                    job.phase = Phase::Begin;
                    job.before = None;
                    job.shown = false;
                    (job.started, job.since) = (now, now);
                }
                Flow::Fail(trouble) => {
                    moved = true;
                    if self.input == Some(connection) {
                        self.let_go(screen, now);
                        self.free_input(connection);
                    }
                    let ticket = self.picture_of(&trouble, screen);
                    let failure = Box::new(Failure {
                        step: job.step,
                        code: trouble.code.as_str().into(),
                        message: trouble.message,
                        expected: trouble.expected,
                        actual: trouble.actual,
                        near: trouble.near,
                        picture: None,
                    });
                    match ticket {
                        Some(ticket) => job.phase = Phase::Failing { failure, ticket },
                        None => return (Some(answer(job, Some(*failure))), true),
                    }
                }
            }
        }
    }

    fn free_input(&mut self, connection: u64) {
        if self.input == Some(connection) {
            self.input = None;
        }
    }

    fn step(
        &mut self,
        job: &mut Job,
        action: &Action,
        connection: u64,
        who: Who,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Flow {
        if action.acts()
            && let Err(refused) = self.may_act(job, who)
        {
            return refused;
        }
        if action.acts() && matches!(job.phase, Phase::Begin) {
            // A program can take long to open its first window. Others may use the pointer in the meantime.
            if !matches!(action, Action::Run { .. }) {
                if self.input.is_some_and(|other| other != connection) {
                    return Flow::Wait(None);
                }
                self.input = Some(connection);
            }
            if job.before.is_none() {
                job.before = Some(self.view(screen));
            }
        }
        self.act(job, action, who, screen, now)
            .unwrap_or_else(|flow| flow)
    }

    fn may_act(&self, job: &Job, who: Who) -> Step<()> {
        let refused = match self.taken {
            Some(_) if self.owner_listens && who == Owner => false,
            Some(_) => true,
            None => job.dropped,
        };
        // What has begun is finished, so that a pause never leaves a button pressed.
        if self.paused.is_some() && matches!(job.phase, Phase::Begin) {
            return Err(Trouble::new(
                Code::Refused,
                "This screen is paused. Reading it works, and input does again once it is resumed.",
            )
            .into());
        }
        if refused {
            return Err(Trouble::new(
                Code::Refused,
                "The owner has taken over this screen. Input is refused until they hand it back, and what was waiting is dropped.",
            )
            .into());
        }
        Ok(())
    }

    fn act(
        &mut self,
        job: &mut Job,
        action: &Action,
        who: Who,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        match action {
            Action::Click { target, .. }
            | Action::Open { target }
            | Action::Hover { target }
            | Action::Scroll { target, .. } => self.point_and_act(job, action, target, screen, now),
            Action::Drag { from, to, held } => self.drag(job, from, to, held, screen, now),
            Action::Type { text, target } => {
                self.type_text(job, text, target.as_ref(), screen, now)
            }
            Action::Press { keys } => {
                if let Phase::Begin = job.phase {
                    self.answered(job, screen, now)?;
                    let chord: Chord = keys.parse().map_err(Refusal::refused)?;
                    self.send(screen, now, &Input::Keys { chord })?;
                    return Ok(react(job, None, now));
                }
                self.reacted(job, screen, now)
            }
            Action::Invoke {
                target,
                action,
                value,
            } => self.invoke(job, target, action, value.as_deref(), screen, now),
            Action::ReloadLook => {
                if let Phase::Begin = job.phase {
                    screen.reload_look()?;
                    // Whoever reads the look file may find a mistake in it, a moment later.
                    let next = react(job, None, now);
                    if let Phase::Reacting { invoked, .. } = &mut job.phase {
                        *invoked = true;
                    }
                    return Ok(next);
                }
                self.reacted(job, screen, now)
            }
            Action::SetDisplays { displays } => {
                if let Phase::Begin = job.phase {
                    screen.set_displays(displays)?;
                    return Ok(react(job, None, now));
                }
                self.reacted(job, screen, now)
            }
            Action::LeaveAlone { minutes } => {
                if let Phase::Begin = job.phase {
                    screen.leave_alone(*minutes)?;
                    return Ok(react(job, None, now));
                }
                self.reacted(job, screen, now)
            }
            Action::Run {
                command,
                wait_ready,
            } => self.run(job, command, *wait_ready, screen, now),
            Action::Wait {
                target,
                until,
                timeout_ms,
            } => self.wait(job, target, until, *timeout_ms, screen, now),
            Action::Check { target, until } => self.check(job, target, until, screen, now),
            Action::Settle {
                quiet_ms,
                timeout_ms,
            } => self.settle(job, *quiet_ms, *timeout_ms, screen, now),
            Action::Tree { window } => self.tree(job, window.as_deref(), screen, now),
            Action::Windows => Ok(done(Outcome {
                windows: Some(screen.windows()),
                ..at_frame(screen)
            })),
            Action::Capture {
                window,
                region,
                out,
            } => self.capture(job, window.as_deref(), *region, out.as_deref(), screen, now),
            Action::Stats { for_ms } => Ok(self.stats(job, *for_ms, screen, now)),
            Action::TakeOver => {
                self.taken = Some(who);
                for other in self.connections.values_mut() {
                    if other.who == Agent || !self.owner_listens {
                        other.jobs.iter_mut().for_each(|j| j.dropped = true);
                    }
                }
                screen.taken_over(true);
                Ok(done(at_frame(screen)))
            }
            Action::HandBack => {
                if self.taken.is_some_and(|by| self.belongs_to_owner(by, who)) {
                    return Err(Trouble::new(
                        Code::Refused,
                        "The owner has taken over this screen. Only they can hand it back.",
                    )
                    .into());
                }
                self.taken = None;
                screen.taken_over(false);
                Ok(done(at_frame(screen)))
            }
            Action::Pause => {
                if self.paused.is_none() {
                    self.paused = Some(who);
                    screen.paused(true);
                }
                Ok(done(at_frame(screen)))
            }
            Action::Resume => {
                if let Some(by) = self.paused {
                    if self.belongs_to_owner(by, who) {
                        return Err(Trouble::new(
                            Code::Refused,
                            "The owner has paused this screen. Only they can resume it.",
                        )
                        .into());
                    }
                    self.paused = None;
                    screen.paused(false);
                }
                Ok(done(at_frame(screen)))
            }
            Action::Quit => {
                if job.step + 1 != job.steps.len() {
                    return Err(Trouble::new(
                        Code::Refused,
                        "Nothing can follow \"quit\". Make it the last step.",
                    )
                    .into());
                }
                self.quit = true;
                Ok(done(at_frame(screen)))
            }
        }
    }

    fn belongs_to_owner(&self, by: Who, who: Who) -> bool {
        self.owner_listens && by == Owner && who == Agent
    }

    /// Everything on the screen now. Also learns which process belongs to which app.
    fn view(&mut self, screen: &dyn Screen) -> View {
        let view = View::of(screen);
        for seen in &view.windows {
            if let Some(pid) = seen.window.pid
                && self.apps.get(&pid) != Some(&seen.window.app)
            {
                self.apps.insert(pid, seen.window.app.clone());
            }
        }
        if self.apps.len() > 1000 {
            self.apps
                .retain(|pid, _| view.windows.iter().any(|w| w.window.pid == Some(*pid)));
        }
        view
    }

    fn send(
        &mut self,
        screen: &mut dyn Screen,
        now: Instant,
        input: &Input,
    ) -> Result<(), Refusal> {
        #[derive(Serialize)]
        #[serde(rename_all = "kebab-case")]
        struct Entry<'a> {
            frame: u64,
            /// Milliseconds since the screen last drew.
            quiet_ms: u64,
            #[serde(flatten)]
            input: &'a Input,
        }
        if let Some(journal) = &mut self.journal {
            let quiet = now.saturating_duration_since(self.last_frame.1);
            let entry = Entry {
                frame: screen.frame(),
                quiet_ms: u64::try_from(quiet.as_millis()).unwrap_or(u64::MAX),
                input,
            };
            // A full disk must not stop a test. The journal is only there to be read later.
            if let Ok(mut line) = serde_json::to_vec(&entry) {
                line.push(b'\n');
                let _ = journal.write_all(&line);
            }
        }
        self.last_input = Some(now);
        match input {
            Input::Press { .. } | Input::Hold { .. } => self.pressed = true,
            Input::LetGo => self.pressed = false,
            _ => {}
        }
        screen.input(input)
    }

    /// Waits until every program has answered, within its time.
    fn answered(&self, job: &Job, screen: &dyn Screen, now: Instant) -> Step<()> {
        let limit = job.since + ANSWER;
        if !screen.answered() && now < limit {
            return Err(Flow::Wait(Some(limit)));
        }
        Ok(())
    }

    /// Finds a control in what its app shows now, giving the app time to describe that.
    fn look(
        &mut self,
        job: &Job,
        target: &Target,
        screen: &dyn Screen,
        now: Instant,
    ) -> Step<(View, Control)> {
        self.answered(job, screen, now)?;
        let limit = job.since + ANSWER;
        let view = self.view(screen);
        let found = locate(&view, target, screen);
        let outdated = match &found {
            Ok(control) => view.window(control.window.id).filter(|w| w.outdated),
            Err(_) => view
                .scope(target)
                .ok()
                .and_then(|scope| scope.into_iter().find(|w| w.outdated)),
        };
        if let Some(seen) = outdated {
            if now < limit {
                return Err(Flow::Wait(Some(limit)));
            }
            let window = &seen.window;
            return Err(Trouble {
                area: Some(window.bounds.union(&window.title_bar)),
                ..Trouble::new(
                    Code::Stale,
                    format!(
                        "{} #{} hasn't said what it shows now, {} seconds after it was asked. What is known about its controls is out of date.",
                        window.app,
                        window.id,
                        ANSWER.as_secs()
                    ),
                )
            }
            .into());
        }
        match found {
            Ok(control) => Ok((view, control)),
            Err(miss) => Err(self.or_crashed(miss, target, &view).into()),
        }
    }

    /// A control can't be there if its app has crashed. That is the better answer.
    fn or_crashed(&self, miss: Miss, target: &Target, view: &View) -> Trouble {
        // Without a window, only the target itself can still say which app it is about.
        let app = miss
            .app
            .clone()
            .or_else(|| target.window.clone())
            .or_else(|| Some(target.id.as_ref()?.split('.').next()?.to_owned()));
        let mut trouble = Trouble::from(miss);
        if trouble.code == Code::NotFound
            && let Some(ended) = app.and_then(|app| self.crash_of(&app, view))
        {
            trouble.code = Code::Crashed;
            trouble.message = ended.describe();
        }
        trouble
    }

    /// How an app ended, if that was a crash and nobody has started it again.
    fn crash_of(&self, app: &str, view: &View) -> Option<&Ended> {
        let (ended, _) = self.ended.get(app)?;
        let back = view.windows.iter().any(|w| w.window.app == app);
        (ended.crashed() && !back).then_some(ended)
    }

    /// Where to put the pointer to reach a control, if a person could.
    fn aim(
        &mut self,
        job: &mut Job,
        target: &Target,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Aim> {
        if let Some(point) = bare_point(target) {
            self.answered(job, screen, now)?;
            if !on_a_display(screen, point) {
                return Err(Trouble::new(
                    Code::NotFound,
                    format!("No display shows the point {}, {}.", point.0, point.1),
                )
                .into());
            }
            // The desktop itself is a fine place to click, too.
            let control = match screen.window_at(point.0, point.1) {
                Some(_) => Some(self.look(job, target, screen, now)?.1),
                None => None,
            };
            return Ok(Aim { control, point });
        }
        let (view, control) = self.look(job, target, screen, now)?;
        if control.node.disabled {
            return Err(Trouble::new(
                Code::Disabled,
                format!("{} is switched off.", capital(&control.title())),
            )
            .about(&control)
            .into());
        }
        let out_of_sight = view.window(control.window.id).is_some_and(|seen| {
            control.window.visible && seen.visible_part(&control.place).is_empty()
        });
        if out_of_sight && !job.shown && control.node.actions.iter().any(|a| a == SHOW) {
            screen.invoke(&control, SHOW, None)?;
            job.shown = true;
            job.since = now;
            return Err(Flow::Again);
        }
        let point = self.reach(&view, &control, target.at, screen)?;
        Ok(Aim {
            control: Some(control),
            point,
        })
    }

    /// The point of a control to click, as close to its middle as nothing covers it.
    fn reach(
        &self,
        view: &View,
        control: &Control,
        at: Option<(f64, f64)>,
        screen: &dyn Screen,
    ) -> Step<(f64, f64)> {
        let covered = |message: String| -> Flow {
            Trouble::new(Code::Covered, message).about(control).into()
        };
        let Some(seen) = view.window(control.window.id) else {
            return Err(covered(format!("{} is gone.", capital(&control.title()))));
        };
        if !control.window.visible {
            return Err(covered(format!(
                "{} can't be reached, because its window is minimized or the screen is locked.",
                capital(&control.title())
            )));
        }
        let part = seen
            .visible_part(&control.place)
            .moved(control.window.bounds.x, control.window.bounds.y);
        if part.is_empty() {
            return Err(covered(format!(
                "{} is out of sight in its window. Scroll to it first.",
                capital(&control.title())
            )));
        }
        let points = match at {
            Some(point) => vec![point],
            None => points(&part),
        };
        let mut above = None;
        for point in &points {
            match cover(view, seen, control, *point, screen) {
                None => return Ok(*point),
                Some(what) => above = above.or(Some(what)),
            }
        }
        // A window without a free spot can still be clicked, on whatever is in its middle.
        let whole_window = matches!(&control.place, Place::Window)
            || matches!(&control.place, Place::Tree(path) if path.is_empty());
        if whole_window
            && let Some(point) = points
                .iter()
                .find(|p| screen.window_at(p.0, p.1) == Some(control.window.id))
        {
            return Ok(*point);
        }
        let (what, node) = above.unwrap_or_else(|| ("something".into(), None));
        let mut trouble = Trouble::new(
            Code::Covered,
            format!("{} is covered by {what}.", capital(&control.title())),
        )
        .about(control);
        trouble.near.extend(node);
        Err(trouble.into())
    }

    fn point_and_act(
        &mut self,
        job: &mut Job,
        action: &Action,
        target: &Target,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        match &job.phase {
            Phase::Begin => {
                let aim = self.aim(job, target, screen, now)?;
                self.go_to(job, aim, 0, screen, now)
            }
            Phase::Arriving { .. } => {
                let Some(aim) = self.arrived(job, target, screen, now)? else {
                    return Ok(Flow::Again);
                };
                match action {
                    Action::Click {
                        button,
                        count,
                        held,
                        ..
                    } => self.click(*button, count.unwrap_or(1), held, screen, now)?,
                    Action::Open { .. } => self.click(Button::Left, 2, &[], screen, now)?,
                    Action::Scroll { dx, dy, .. } => {
                        self.send(screen, now, &Input::Scroll { dx: *dx, dy: *dy })?;
                    }
                    // Being there is all that hovering is.
                    _ => {}
                }
                Ok(react(job, aim.control, now))
            }
            _ => self.reacted(job, screen, now),
        }
    }

    fn go_to(
        &mut self,
        job: &mut Job,
        aim: Aim,
        tries: u32,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        let (x, y) = aim.point;
        self.send(screen, now, &Input::Move { x, y })?;
        job.phase = Phase::Arriving { aim, tries };
        job.since = now;
        Ok(Flow::Again)
    }

    /// Looks again once the app has seen the pointer. `None`: the control moved, and the pointer has followed it.
    fn arrived(
        &mut self,
        job: &mut Job,
        target: &Target,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Option<Aim>> {
        let Phase::Arriving { aim, tries } = &job.phase else {
            return Ok(None);
        };
        let (aim, tries) = (aim.clone(), *tries);
        self.answered(job, screen, now)?;
        let Some(control) = &aim.control else {
            return Ok(Some(aim));
        };
        // What the caller saw is what it was before our own pointer changed it.
        let target = Target {
            seen: None,
            ..target.clone()
        };
        let still = match self.aim(job, &target, screen, now) {
            Ok(aim) => aim,
            Err(Flow::Fail(trouble)) if trouble.code == Code::NotFound => {
                return Err(Trouble::new(
                    Code::Stale,
                    format!(
                        "{} was gone when the pointer reached it.",
                        capital(&control.title())
                    ),
                )
                .about(control)
                .into());
            }
            Err(other) => return Err(other),
        };
        if bare_point(&target).is_some() {
            return Ok(Some(still));
        }
        let under_pointer = still.control.as_ref().is_some_and(|control| {
            let view = self.view(screen);
            view.window(control.window.id).is_some_and(|seen| {
                let part = seen
                    .visible_part(&control.place)
                    .moved(control.window.bounds.x, control.window.bounds.y);
                part.contains(aim.point.0, aim.point.1)
                    && (still.point == aim.point
                        || cover(&view, seen, control, aim.point, screen).is_none())
            })
        });
        if under_pointer {
            return Ok(Some(Aim {
                point: aim.point,
                ..still
            }));
        }
        if tries + 1 >= TRIES {
            return Err(Trouble::new(
                Code::Stale,
                format!(
                    "{} keeps moving away from the pointer.",
                    capital(&control.title())
                ),
            )
            .about(control)
            .into());
        }
        self.go_to(job, still, tries + 1, screen, now)?;
        Ok(None)
    }

    fn click(
        &mut self,
        button: Button,
        count: u32,
        held: &[String],
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<()> {
        let keys = Modifier::list(held).map_err(Refusal::refused)?;
        let holding = !keys.is_empty();
        if holding {
            self.send(screen, now, &Input::Hold { keys })?;
        }
        for _ in 0..count {
            self.send(screen, now, &Input::Press { button })?;
            self.send(screen, now, &Input::Release { button })?;
        }
        if holding {
            self.send(screen, now, &Input::LetGo)?;
        }
        self.pressed = false;
        Ok(())
    }

    fn drag(
        &mut self,
        job: &mut Job,
        from: &Target,
        to: &Target,
        held: &[String],
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        let button = Button::Left;
        match &job.phase {
            Phase::Begin => {
                // Both ends have to be there before anything is picked up.
                self.look_for_drop(job, to, screen, now)?;
                let aim = self.aim(job, from, screen, now)?;
                self.go_to(job, aim, 0, screen, now)
            }
            Phase::Arriving { .. } => {
                let Some(aim) = self.arrived(job, from, screen, now)? else {
                    return Ok(Flow::Again);
                };
                let keys = Modifier::list(held).map_err(Refusal::refused)?;
                // This may have to wait for the app, and then all of this begins again. So nothing is pressed before it.
                let end = self.look_for_drop(job, to, screen, now)?;
                if !keys.is_empty() {
                    self.send(screen, now, &Input::Hold { keys })?;
                }
                self.send(screen, now, &Input::Press { button })?;
                // Apps take it for a click until the pointer has moved a little.
                let (dx, dy) = (end.0 - aim.point.0, end.1 - aim.point.1);
                let far = dx.hypot(dy).max(1.0);
                let near = (12.0 / far).min(1.0);
                self.send(
                    screen,
                    now,
                    &Input::Move {
                        x: aim.point.0 + dx * near,
                        y: aim.point.1 + dy * near,
                    },
                )?;
                job.phase = Phase::Dragging { from: aim };
                job.since = now;
                Ok(Flow::Again)
            }
            Phase::Dragging { from: start } => {
                let start = start.clone();
                self.answered(job, screen, now)?;
                let end = bare_point(to).unwrap_or(start.point);
                if self.is_silent(start.point, screen) || self.is_silent(end, screen) {
                    rest(job, now)?;
                }
                self.carry_to(job, start, to, 0, screen, now)
            }
            Phase::Dropping {
                from: start,
                aim,
                tries,
                nudges,
            } => {
                let (start, aim, tries, nudges) = (start.clone(), aim.clone(), *tries, *nudges);
                self.answered(job, screen, now)?;
                if self.is_silent(start.point, screen) || self.is_silent(aim.point, screen) {
                    rest(job, now)?;
                    if nudges < NUDGES {
                        // An app looks at what is offered when the pointer moves, and once more before it says yes. No
                        // hand is perfectly still, so each of these moves is one that it gets from a person as well.
                        let (x, y) = aim.point;
                        let x = x + f64::from(nudges % 2 == 0);
                        self.send(screen, now, &Input::Move { x, y })?;
                        job.phase = Phase::Dropping {
                            from: start,
                            aim,
                            tries,
                            nudges: nudges + 1,
                        };
                        job.since = now;
                        return Ok(Flow::Again);
                    }
                }
                let again = self.drop_point(job, &start, to, screen, now)?;
                let still = again
                    .control
                    .as_ref()
                    .is_none_or(|control| control.on_screen().contains(aim.point.0, aim.point.1));
                if !still {
                    if tries + 1 >= TRIES {
                        return Err(Trouble::new(
                            Code::Stale,
                            format!(
                                "{} keeps moving away from the pointer.",
                                capital(&wording(to))
                            ),
                        )
                        .into());
                    }
                    return self.carry_to(job, start, to, tries + 1, screen, now);
                }
                self.send(screen, now, &Input::Release { button })?;
                if !held.is_empty() {
                    self.send(screen, now, &Input::LetGo)?;
                }
                self.pressed = false;
                Ok(react(job, again.control, now))
            }
            _ => self.reacted(job, screen, now),
        }
    }

    fn carry_to(
        &mut self,
        job: &mut Job,
        from: Aim,
        to: &Target,
        tries: u32,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        let aim = self.drop_point(job, &from, to, screen, now)?;
        let (x, y) = aim.point;
        self.send(screen, now, &Input::Move { x, y })?;
        job.phase = Phase::Dropping {
            from,
            aim,
            tries,
            nudges: 0,
        };
        job.since = now;
        Ok(Flow::Again)
    }

    /// Whether the window at this place belongs to an app that doesn't answer, so that nobody hears when it has caught up.
    fn is_silent(&mut self, point: (f64, f64), screen: &dyn Screen) -> bool {
        let Some(id) = screen.window_at(point.0, point.1) else {
            return false;
        };
        let view = self.view(screen);
        view.window(id).is_some_and(|seen| !seen.window.has_tree)
    }

    fn look_for_drop(
        &mut self,
        job: &Job,
        to: &Target,
        screen: &dyn Screen,
        now: Instant,
    ) -> Step<(f64, f64)> {
        match bare_point(to) {
            Some(point) => Ok(point),
            None => {
                let (_, control) = self.look(job, to, screen, now)?;
                Ok(to.at.unwrap_or_else(|| control.on_screen().center()))
            }
        }
    }

    /// Like [`Engine::aim`], but what is being dragged may be in the way: it is under the pointer.
    fn drop_point(
        &mut self,
        job: &mut Job,
        from: &Aim,
        to: &Target,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Aim> {
        match self.aim(job, to, screen, now) {
            Err(Flow::Fail(trouble)) if trouble.code == Code::Covered => {
                let (_, control) = self.look(job, to, screen, now)?;
                let point = to.at.unwrap_or_else(|| control.on_screen().center());
                let carried = from
                    .control
                    .as_ref()
                    .is_some_and(|c| screen.window_at(point.0, point.1) == Some(c.window.id));
                if carried && on_a_display(screen, point) {
                    return Ok(Aim {
                        control: Some(control),
                        point,
                    });
                }
                Err(Flow::Fail(trouble))
            }
            other => other,
        }
    }

    fn type_text(
        &mut self,
        job: &mut Job,
        text: &str,
        target: Option<&Target>,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        match &job.phase {
            Phase::Begin => match target {
                Some(target) => {
                    let aim = self.aim(job, target, screen, now)?;
                    if aim
                        .control
                        .as_ref()
                        .is_some_and(|c| c.node.focused && c.window.active)
                    {
                        return self.enter(job, text, aim.control, screen, now);
                    }
                    self.go_to(job, aim, 0, screen, now)
                }
                None => {
                    self.answered(job, screen, now)?;
                    if !screen.windows().iter().any(|w| w.active) {
                        return Err(Trouble::new(
                            Code::Refused,
                            "No window has the keyboard, so the text would go nowhere. Name a control to type into.",
                        )
                        .into());
                    }
                    self.enter(job, text, None, screen, now)
                }
            },
            Phase::Arriving { .. } => {
                let Some(target) = target else {
                    return Ok(Flow::Again);
                };
                let Some(aim) = self.arrived(job, target, screen, now)? else {
                    return Ok(Flow::Again);
                };
                self.click(Button::Left, 1, &[], screen, now)?;
                match aim.control {
                    Some(control) => {
                        job.phase = Phase::Focusing { control };
                        job.since = now;
                        Ok(Flow::Again)
                    }
                    None => self.enter(job, text, None, screen, now),
                }
            }
            Phase::Focusing { control } => {
                let control = control.clone();
                self.answered(job, screen, now)?;
                let view = self.view(screen);
                let described = view
                    .window(control.window.id)
                    .is_some_and(|w| w.tree.is_some());
                let focused = view
                    .window(control.window.id)
                    .is_some_and(|w| has_focus(w, &control));
                if described && !focused {
                    return Err(Trouble::new(
                        Code::Refused,
                        format!("{} doesn't take text.", capital(&control.title())),
                    )
                    .about(&control)
                    .into());
                }
                self.enter(job, text, Some(control), screen, now)
            }
            _ => self.reacted(job, screen, now),
        }
    }

    fn enter(
        &mut self,
        job: &mut Job,
        text: &str,
        control: Option<Control>,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        let text = text.to_owned();
        self.send(screen, now, &Input::Text { text })?;
        Ok(react(job, control, now))
    }

    fn invoke(
        &mut self,
        job: &mut Job,
        target: &Target,
        action: &str,
        value: Option<&str>,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        let Phase::Begin = job.phase else {
            return self.reacted(job, screen, now);
        };
        let (_, control) = self.look(job, target, screen, now)?;
        if control.node.disabled {
            return Err(Trouble::new(
                Code::Disabled,
                format!("{} is switched off.", capital(&control.title())),
            )
            .about(&control)
            .into());
        }
        if !control.node.actions.iter().any(|a| a == action) {
            let has = if control.node.actions.is_empty() {
                "It has none.".to_owned()
            } else {
                format!("It has {}.", crate::error::listed(&control.node.actions))
            };
            return Err(Trouble::new(
                Code::Unsupported,
                format!(
                    "{} has no action \"{action}\". {has}",
                    capital(&control.title())
                ),
            )
            .about(&control)
            .into());
        }
        screen.invoke(&control, action, value)?;
        job.phase = Phase::Reacting {
            control: Some(control),
            invoked: true,
        };
        job.since = now;
        Ok(Flow::Again)
    }

    /// The end of every step that acts: the app has answered, and this is what changed.
    fn reacted(&mut self, job: &Job, screen: &mut dyn Screen, now: Instant) -> Step<Flow> {
        let Phase::Reacting { control, invoked } = &job.phase else {
            return Ok(Flow::Again);
        };
        let limit = job.since + ANSWER;
        let app = control.as_ref().map(|c| c.window.clone()).or_else(|| {
            job.before
                .as_ref()?
                .windows
                .iter()
                .find(|w| w.window.active)
                .map(|w| w.window.clone())
        });
        if let Some(window) = &app
            && let Some((ended, when)) = self.ended.get(&window.app)
            && *when >= job.started
            && ended.crashed()
        {
            return Err(Trouble::new(Code::Crashed, ended.describe()).into());
        }
        if !screen.answered() {
            if now < limit {
                return Ok(Flow::Wait(Some(limit)));
            }
            let who = app.map_or("The screen".into(), |w| format!("{} #{}", w.app, w.id));
            let mut trouble = Trouble::new(
                Code::Timeout,
                format!(
                    "{who} got the input and hasn't answered for {} seconds.",
                    ANSWER.as_secs()
                ),
            );
            if let Some(control) = control {
                trouble = trouble.about(control);
            }
            return Err(trouble.into());
        }
        if *invoked && let Some(refusal) = screen.refusal() {
            return Err(refusal.into());
        }
        // A program that lost its last window is ending or has crashed. Its end arrives a moment after the window went.
        if let Some(pid) = app.as_ref().and_then(|w| w.pid)
            && self.programs.running().any(|(running, _)| running == pid)
            && !screen.windows().iter().any(|w| w.pid == Some(pid))
            && now < job.since + LAST_BREATH
        {
            return Ok(Flow::Wait(Some(job.since + LAST_BREATH)));
        }
        let view = self.view(screen);
        // As it was when the step reached it. What became of it is in `changed`.
        let node = control.as_ref().map(|c| c.node.clone());
        let changed = job
            .before
            .as_ref()
            .map(|before| view.changed_since(before))
            .unwrap_or_default();
        Ok(done(Outcome {
            changed,
            node,
            ..at_frame(screen)
        }))
    }

    fn run(
        &mut self,
        job: &mut Job,
        command: &[String],
        wait_ready: bool,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        if let Phase::Begin = job.phase {
            let known = screen.windows().iter().map(|w| w.id).collect();
            let pid = self.programs.start(command, &screen.environment())?;
            let app = command.first().map(|c| app_name(c)).unwrap_or_default();
            self.ended.remove(&app);
            screen.started(pid, command);
            if !wait_ready {
                return Ok(done(Outcome {
                    pid: Some(pid),
                    ..at_frame(screen)
                }));
            }
            job.phase = Phase::Opening {
                pid,
                app,
                known,
                until: now + FIRST_WINDOW,
            };
            job.since = now;
            return Ok(Flow::Again);
        }
        let Phase::Opening {
            pid,
            app,
            known,
            until,
        } = &job.phase
        else {
            return Ok(Flow::Again);
        };
        let view = self.view(screen);
        let ended = self.ended.values().find(|(ended, _)| ended.pid == *pid);
        let handed_over = ended.is_some_and(|(ended, _)| !ended.crashed());
        let ready = view.windows.iter().find(|seen| {
            let window = &seen.window;
            // An app that was already running may bring its old window to the front instead.
            let mine = if known.contains(&window.id) {
                handed_over && window.app == *app && window.active
            } else {
                window.app == *app || window.pid.is_some_and(|w| descends_from(w, *pid))
            };
            let described = match &seen.tree {
                Some(_) => !seen.outdated,
                None => !window.has_tree && !OWN_APPS.contains(&app.as_str()),
            };
            mine && window.visible && !window.bounds.is_empty() && described
        });
        if let Some(seen) = ready
            && screen.answered()
        {
            let node = seen.itself().node;
            let changed = job
                .before
                .as_ref()
                .map(|before| view.changed_since(before))
                .unwrap_or_default();
            return Ok(done(Outcome {
                pid: Some(*pid),
                node: Some(node),
                windows: Some(screen.windows()),
                changed,
                ..at_frame(screen)
            }));
        }
        if let Some((ended, _)) = ended
            && ended.crashed()
        {
            return Err(Trouble {
                expected: Some("a window".into()),
                ..Trouble::new(Code::Crashed, ended.describe())
            }
            .into());
        }
        if now >= *until {
            return Err(Trouble {
                expected: Some("a window that is ready".into()),
                actual: Some("none".into()),
                ..Trouble::new(
                    Code::Timeout,
                    format!(
                        "{app} is running and has no window that is ready after {} seconds.",
                        FIRST_WINDOW.as_secs()
                    ),
                )
            }
            .into());
        }
        Ok(Flow::Wait(Some(*until)))
    }

    /// What a condition comes to, in what the apps show now.
    fn judge(&mut self, target: &Target, until: &Until, screen: &dyn Screen) -> Verdict {
        let view = self.view(screen);
        let expected = expectation(until);
        let unmet_because = |code, message: String, actual: String| Trouble {
            expected: Some(expected.clone()),
            actual: Some(actual),
            ..Trouble::new(code, message)
        };
        let outdated = view
            .scope(target)
            .is_ok_and(|scope| scope.iter().any(|w| w.outdated));
        match locate(&view, target, screen) {
            Ok(control) => {
                let Some(seen) = view.window(control.window.id) else {
                    return Verdict::Met(None);
                };
                let title = capital(&control.title());
                if seen.outdated {
                    return Verdict::Unmet(
                        unmet_because(
                            Code::Stale,
                            format!("{} hasn't said what it shows now.", control.window.app),
                            "out of date".into(),
                        )
                        .about(&control),
                    );
                }
                let visible =
                    control.window.visible && !seen.visible_part(&control.place).is_empty();
                match unmet(until, &control.node, visible) {
                    None => Verdict::Met((!until.gone).then_some(control.node)),
                    Some(unmet) => Verdict::Unmet(
                        unmet_because(
                            Code::NotTrue,
                            match visible {
                                _ if until.gone => format!("{title} is still there."),
                                false => format!("{title} is there, and out of sight."),
                                true => format!(
                                    "{title} should have {}, and has {}.",
                                    unmet.expected, unmet.actual
                                ),
                            },
                            unmet.actual,
                        )
                        .about(&control),
                    ),
                }
            }
            Err(miss) if until.gone && target.seen.is_none() => match miss.code {
                Code::NotFound | Code::Stale if !outdated => {
                    // It went with its app, and not because it was meant to.
                    let trouble = self.or_crashed(miss, target, &view);
                    if trouble.code == Code::Crashed {
                        return Verdict::Hopeless(trouble);
                    }
                    Verdict::Met(None)
                }
                _ => {
                    let actual = "still there".into();
                    let near = miss.near;
                    Verdict::Unmet(Trouble {
                        near,
                        area: miss.area,
                        ..unmet_because(
                            Code::NotTrue,
                            format!("{} is still there.", capital(&wording(target))),
                            actual,
                        )
                    })
                }
            },
            Err(miss) => {
                let mut trouble = self.or_crashed(miss, target, &view);
                trouble.expected = Some(expected.clone());
                match trouble.code {
                    Code::NotFound => {
                        trouble.actual = Some("not there".into());
                        Verdict::Unmet(trouble)
                    }
                    _ => Verdict::Hopeless(trouble),
                }
            }
        }
    }

    fn wait(
        &mut self,
        job: &mut Job,
        target: &Target,
        until: &Until,
        timeout_ms: u64,
        screen: &dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        let Phase::Waiting { until: limit } = job.phase else {
            job.phase = Phase::Waiting {
                until: now + limited(timeout_ms),
            };
            return Ok(Flow::Again);
        };
        match self.judge(target, until, screen) {
            Verdict::Met(node) => Ok(done(Outcome {
                node,
                ..at_frame(screen)
            })),
            Verdict::Hopeless(trouble) => Err(trouble.into()),
            Verdict::Unmet(_) if now < limit => Ok(Flow::Wait(Some(limit))),
            Verdict::Unmet(trouble) => Err(Trouble {
                message: format!("{} Waited {}.", trouble.message, seconds(timeout_ms)),
                code: Code::Timeout,
                ..trouble
            }
            .into()),
        }
    }

    fn check(
        &mut self,
        job: &Job,
        target: &Target,
        until: &Until,
        screen: &dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        self.answered(job, screen, now)?;
        match self.judge(target, until, screen) {
            Verdict::Met(node) => Ok(done(Outcome {
                node,
                ..at_frame(screen)
            })),
            // The answer to what came before may still be on its way.
            Verdict::Unmet(trouble) if trouble.code == Code::Stale && now < job.since + ANSWER => {
                Ok(Flow::Wait(Some(job.since + ANSWER)))
            }
            Verdict::Hopeless(trouble) | Verdict::Unmet(trouble) => Err(trouble.into()),
        }
    }

    fn settle(
        &mut self,
        job: &mut Job,
        quiet_ms: u64,
        timeout_ms: u64,
        screen: &dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        let Phase::Quiet { until, frame } = job.phase else {
            job.phase = Phase::Quiet {
                until: now + limited(timeout_ms),
                frame: screen.frame(),
            };
            return Ok(Flow::Again);
        };
        // What was just typed or clicked may still change something, or nothing at all. Either way, the pause begins after it.
        let last = self
            .last_input
            .map_or(self.last_frame.1, |input| input.max(self.last_frame.1));
        let quiet = last + limited(quiet_ms);
        if now >= quiet && screen.answered() {
            return Ok(done(at_frame(screen)));
        }
        if now >= until {
            let frames = screen.frame().saturating_sub(frame);
            return Err(Trouble {
                expected: Some(format!("no frame for {}", seconds(quiet_ms))),
                actual: Some(format!("{frames} frames in {}", seconds(timeout_ms))),
                ..Trouble::new(
                    Code::Timeout,
                    format!(
                        "The screen was never quiet for {}. It drew {frames} frames in {}.",
                        seconds(quiet_ms),
                        seconds(timeout_ms)
                    ),
                )
            }
            .into());
        }
        // Quiet but not answered: the answer itself wakes us.
        Ok(Flow::Wait(Some(if now < quiet {
            quiet.min(until)
        } else {
            until
        })))
    }

    fn tree(
        &mut self,
        job: &Job,
        window: Option<&str>,
        screen: &dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        let limit = job.since + ANSWER;
        let paused = self.paused.is_some();
        if !screen.answered() && now < limit && !paused {
            return Ok(Flow::Wait(Some(limit)));
        }
        let view = self.view(screen);
        let tree = match window {
            Some(name) => {
                let seen = match view.named(name) {
                    Ok(seen) => seen,
                    Err(miss) => {
                        return Err(self.or_crashed(miss, &window_target(name), &view).into());
                    }
                };
                if seen.outdated {
                    if now < limit && !paused {
                        return Ok(Flow::Wait(Some(limit)));
                    }
                    return Err(Trouble {
                        near: vec![seen.itself().node],
                        area: Some(seen.window.bounds),
                        ..Trouble::new(
                            Code::Stale,
                            format!(
                                "{name} hasn't said what it shows now. What is known about its controls is out of date."
                            ),
                        )
                    }
                    .into());
                }
                if seen.tree.is_none() {
                    return Err(Refusal::unsupported(format!(
                        "{name} doesn't describe its controls. Use pictures and points of the screen."
                    ))
                    .into());
                }
                seen.whole()
            }
            None => {
                if view.windows.iter().any(|w| w.outdated) && now < limit && !paused {
                    return Ok(Flow::Wait(Some(limit)));
                }
                let mut whole = view.whole(&screen.displays());
                // One app that hangs must not hide the others.
                for (node, seen) in whole.children.iter_mut().zip(&view.windows) {
                    if seen.outdated {
                        node.value = Some("out of date".into());
                    }
                }
                whole
            }
        };
        Ok(done(Outcome {
            tree: Some(tree),
            ..at_frame(screen)
        }))
    }

    fn capture(
        &mut self,
        job: &mut Job,
        window: Option<&str>,
        region: Option<Rect>,
        out: Option<&str>,
        screen: &mut dyn Screen,
        now: Instant,
    ) -> Step<Flow> {
        if let Phase::Saving { ticket } = job.phase {
            return match self.saver.take(ticket) {
                None => Ok(Flow::Wait(None)),
                Some(Ok(path)) => Ok(done(Outcome {
                    picture: Some(path),
                    ..at_frame(screen)
                })),
                Some(Err(message)) => Err(Trouble::new(Code::Refused, message).into()),
            };
        }
        if self.paused.is_none() {
            self.answered(job, screen, now)?;
        }
        let area = match window {
            None => match region {
                None => Area::Screen,
                Some(region) => {
                    let whole = self.view(screen).whole(&screen.displays()).bounds;
                    if region.intersection(&whole).is_empty() {
                        return Err(Trouble::new(
                            Code::Refused,
                            "The region is outside the screen.",
                        )
                        .into());
                    }
                    Area::Region(region.intersection(&whole))
                }
            },
            Some(name) => {
                let view = self.view(screen);
                let id = match view.named(name) {
                    Ok(seen) => seen.window.id,
                    Err(miss) => {
                        return Err(self.or_crashed(miss, &window_target(name), &view).into());
                    }
                };
                region.map_or(Area::Window(id), |region| Area::WindowRegion(id, region))
            }
        };
        let path = self.picture_path(out)?;
        let picture = screen.picture(area)?;
        job.phase = Phase::Saving {
            ticket: self.saver.save(picture, path),
        };
        Ok(Flow::Again)
    }

    /// Pictures go into one folder. `out` is a name in it, so that no request can write anywhere else.
    fn picture_path(&mut self, out: Option<&str>) -> Step<PathBuf> {
        let Some(folder) = &self.folders.pictures else {
            return Err(Refusal::unsupported("This screen has no folder for pictures.").into());
        };
        match out {
            None => {
                self.pictures += 1;
                Ok(folder.join(format!("{:04}.png", self.pictures)))
            }
            Some(out) => {
                let mut parts = Path::new(out).components();
                match (parts.next(), parts.next()) {
                    (Some(std::path::Component::Normal(name)), None) => Ok(folder.join(name)),
                    _ => Err(Refusal::refused(format!(
                        "A screen writes pictures only into its own folder, so \"out\" is a plain name and not \"{out}\". The doma command copies them anywhere."
                    ))
                    .into()),
                }
            }
        }
    }

    /// A picture of the place where something went wrong, if there can be one.
    fn picture_of(&mut self, trouble: &Trouble, screen: &mut dyn Screen) -> Option<u64> {
        let folder = self.folders.pictures.clone()?;
        let displays = screen.displays();
        let whole = displays.iter().map(area_of).reduce(|a, b| a.union(&b))?;
        let area = trouble
            .area
            .map(|area| area.grown(48.0).intersection(&whole))
            .filter(|area| !area.is_empty())
            .map_or(Area::Screen, Area::Region);
        let picture = screen.picture(area).ok()?;
        self.pictures += 1;
        let path = folder.join(format!("{:04}-failure.png", self.pictures));
        Some(self.saver.save(picture, path))
    }

    fn stats(&mut self, job: &mut Job, for_ms: u64, screen: &dyn Screen, now: Instant) -> Flow {
        let Phase::Measuring {
            until,
            begun,
            start,
            costs,
        } = &job.phase
        else {
            let costs = screen.costs();
            let until = now + limited(for_ms);
            let start = Measurement::start(costs.programs.iter().map(|p| p.pid));
            // Last, so that the first frame doesn't pay for what we have just read.
            screen.time_frames(until);
            job.phase = Phase::Measuring {
                until,
                begun: now,
                start,
                costs,
            };
            return Flow::Again;
        };
        if now < *until {
            return Flow::Wait(Some(*until));
        }
        let after = screen.costs();
        // And first at the end, for the same reason as in `Measurement::start`.
        let own = std::process::id();
        let mut ours = start.end(own);
        let programs = after
            .programs
            .iter()
            .filter_map(|program| {
                let mut stats = match program.pid == own {
                    true => ours.take()?,
                    false => start.end(program.pid)?,
                };
                let before = costs.programs.iter().find(|p| p.pid == program.pid);
                stats.frames = program
                    .frames
                    .saturating_sub(before.map_or(0, |before| before.frames));
                if !program.name.is_empty() {
                    stats.name.clone_from(&program.name);
                }
                // Somebody else may have begun to measure before us.
                let times = program.times.iter().filter(|time| time.at >= *begun);
                add_frame_times(&mut stats, times);
                Some(stats)
            })
            .collect();
        done(Outcome {
            stats: Some(Stats {
                seconds: now.saturating_duration_since(*begun).as_secs_f64(),
                frames: after.frames.saturating_sub(costs.frames),
                damaged_pixels: after.damaged_pixels.saturating_sub(costs.damaged_pixels),
                programs,
            }),
            ..at_frame(screen)
        })
    }
}

use Who::{Agent, Owner};

/// Finds a control, also by nothing but a point of the screen.
fn locate(view: &View, target: &Target, screen: &dyn Screen) -> Result<Control, Miss> {
    let Some((x, y)) = bare_point(target) else {
        return view.find(target);
    };
    let Some(seen) = screen.window_at(x, y).and_then(|id| view.window(id)) else {
        return Err(Miss {
            code: Code::NotFound,
            message: format!("There is no window at {x}, {y}."),
            near: Vec::new(),
            area: None,
            app: None,
        });
    };
    let window = &seen.window;
    if let Some(since) = target.seen
        && seen.drawn_at > since
    {
        return Err(Miss {
            code: Code::Stale,
            message: format!(
                "{} #{} \"{}\" has drawn again since frame {since}, in frame {}. Look at it once more.",
                window.app, window.id, window.title, seen.drawn_at
            ),
            near: Vec::new(),
            area: Some(window.bounds.union(&window.title_bar)),
            app: Some(window.app.clone()),
        });
    }
    let hit = seen.hit(x - window.bounds.x, y - window.bounds.y);
    Ok(hit.map_or_else(
        || seen.itself(),
        |(place, node)| Control {
            window: window.clone(),
            place,
            node: node.alone(),
        },
    ))
}

fn window_target(name: &str) -> Target {
    Target {
        window: Some(name.into()),
        ..Target::default()
    }
}

/// The point, if that is all a target says.
fn bare_point(target: &Target) -> Option<(f64, f64)> {
    let nothing_else = target.window.is_none()
        && target.id.is_none()
        && target.role.is_none()
        && target.name.is_none();
    target.at.filter(|_| nothing_else)
}

fn on_a_display(screen: &dyn Screen, (x, y): (f64, f64)) -> bool {
    screen
        .displays()
        .iter()
        .any(|d: &Display| area_of(d).contains(x, y))
}

/// What a click at this point would reach instead of the control.
fn cover(
    view: &View,
    seen: &Seen,
    control: &Control,
    (x, y): (f64, f64),
    screen: &dyn Screen,
) -> Option<(String, Option<Node>)> {
    if !on_a_display(screen, (x, y)) {
        return Some(("the edge of the screen".into(), None));
    }
    match screen.window_at(x, y) {
        Some(id) if id == control.window.id => {}
        Some(id) => {
            let other = view.window(id).map(Seen::itself);
            let what = other.as_ref().map_or("another window".into(), |o| {
                format!("{} #{} \"{}\"", o.window.app, o.window.id, o.window.title)
            });
            return Some((what, other.map(|o| o.node)));
        }
        None => return Some(("something else".into(), None)),
    }
    let (place, node) = seen.hit(x - control.window.bounds.x, y - control.window.bounds.y)?;
    let direct = match (&control.place, &place) {
        // Inside the control, a button of its own would take the click.
        (Place::Tree(wanted), Place::Tree(hit)) => {
            wanted.starts_with(hit)
                || (hit.starts_with(wanted) && !node.actions.iter().any(|a| a == "click"))
        }
        (Place::Window, _) => !node.actions.iter().any(|a| a == "click"),
        (wanted, hit) => wanted == hit,
    };
    (!direct).then(|| (node.title(), Some(node.alone())))
}

/// Points to try, the middle first, then outwards.
fn points(area: &Rect) -> Vec<(f64, f64)> {
    const STEPS: i32 = 9;
    let (cx, cy) = area.center();
    let mut points = vec![(cx, cy)];
    for row in 0..STEPS {
        for column in 0..STEPS {
            let at = |n: i32| (f64::from(n) + 0.5) / f64::from(STEPS);
            points.push((
                area.x + area.width * at(column),
                area.y + area.height * at(row),
            ));
        }
    }
    let far =
        |p: &(f64, f64)| ((p.0 - cx) / area.width).powi(2) + ((p.1 - cy) / area.height).powi(2);
    points[1..].sort_by(|a, b| far(a).total_cmp(&far(b)));
    points
}

/// Whether the control, or something in it, has the keyboard.
fn has_focus(seen: &Seen, control: &Control) -> bool {
    let (Place::Tree(path), Some(root)) = (&control.place, &seen.tree) else {
        return seen.window.active;
    };
    let found = if control.node.id.is_empty() {
        root.at(path)
    } else {
        root.by_id(&control.node.id)
    };
    let mut focused = false;
    if let Some(node) = found {
        node.walk(&mut |_, inner| focused |= inner.focused);
    }
    focused
}

fn descends_from(pid: u32, ancestor: u32) -> bool {
    let mut current = pid;
    for _ in 0..64 {
        if current == ancestor {
            return true;
        }
        match Reading::parent_of(current) {
            Some(parent) if parent > 1 => current = parent,
            _ => return false,
        }
    }
    false
}

/// `explorer` for `/nix/store/…/bin/doma-explorer`.
pub(crate) fn app_name(command: &str) -> String {
    let name = command.rsplit('/').next().unwrap_or(command);
    match name.strip_prefix("doma-") {
        Some(own) if OWN_APPS.contains(&own) => own.into(),
        _ => name.into(),
    }
}

fn react(job: &mut Job, control: Option<Control>, now: Instant) -> Flow {
    job.phase = Phase::Reacting {
        control,
        invoked: false,
    };
    job.since = now;
    Flow::Again
}

fn done(outcome: Outcome) -> Flow {
    Flow::Done(Box::new(outcome))
}

fn at_frame(screen: &(impl Screen + ?Sized)) -> Outcome {
    Outcome {
        frame: screen.frame(),
        ..Outcome::default()
    }
}

fn limited(ms: u64) -> Duration {
    Duration::from_millis(ms).min(LONGEST_WAIT)
}

/// `10 s`, `0.5 s`.
fn seconds(ms: u64) -> String {
    format!("{} s", ms as f64 / 1000.0)
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        // The name of an app keeps its small letter.
        Some(first) if !text.contains('#') || text.contains(" in ") => {
            first.to_uppercase().chain(chars).collect()
        }
        _ => text.into(),
    }
}

fn answer(job: &mut Job, failure: Option<Failure>) -> Reply {
    Reply {
        version: VERSION,
        id: job.id,
        ok: failure.is_none(),
        results: std::mem::take(&mut job.results),
        failure,
    }
}

/// The answer to something that isn't a request.
pub(crate) fn refused(message: String) -> Reply {
    *refuse(0, 0, Code::Refused, message)
}

fn refuse(id: u64, step: usize, code: Code, message: String) -> Box<Reply> {
    Box::new(Reply {
        version: VERSION,
        id,
        ok: false,
        results: Vec::new(),
        failure: Some(Failure {
            step,
            code: code.as_str().into(),
            message,
            expected: None,
            actual: None,
            near: Vec::new(),
            picture: None,
        }),
    })
}

/// Reads a request strictly. The error is the reply that says what is wrong with it.
fn read_request(line: &[u8]) -> Result<(u64, Vec<Action>), Box<Reply>> {
    let value: Value = serde_json::from_slice(line).map_err(|e| {
        refuse(
            0,
            0,
            Code::Refused,
            format!("This isn't JSON on one line: {e}."),
        )
    })?;
    let id = value.get("id").and_then(Value::as_u64).unwrap_or(0);
    let version = value.get("version").and_then(Value::as_u64);
    if version != Some(u64::from(VERSION)) {
        let asked = version.map_or("doesn't say which one you use".into(), |v| {
            format!("you asked for {v}")
        });
        return Err(refuse(
            id,
            0,
            Code::Unsupported,
            format!(
                "This screen speaks version {VERSION} of the protocol, and {asked}. Use the doma command from the same build."
            ),
        ));
    }
    let Some(steps) = value.get("steps").and_then(Value::as_array) else {
        return Err(refuse(
            id,
            0,
            Code::Refused,
            "A request has a list of \"steps\".".into(),
        ));
    };
    let steps = steps
        .iter()
        .enumerate()
        .map(|(i, step)| read_action(step).map_err(|e| refuse(id, i, Code::Refused, e)))
        .collect::<Result<_, _>>()?;
    // Everything else about the request is what the type says.
    let known = Request {
        version: VERSION,
        id,
        steps: Vec::new(),
    };
    if let (Some(given), Ok(Value::Object(known))) =
        (value.as_object(), serde_json::to_value(&known))
        && let Some(key) = given.keys().find(|key| !known.contains_key(*key))
    {
        return Err(refuse(
            id,
            0,
            Code::Refused,
            format!("Unknown key \"{key}\" in the request."),
        ));
    }
    Ok((id, steps))
}

/// Writes pictures on threads of their own, because a large one would hold up several frames.
struct Saver {
    wake: Arc<OwnedFd>,
    results: (Sender<Saved>, Receiver<Saved>),
    done: BTreeMap<u64, Result<String, String>>,
    count: u64,
}

type Saved = (u64, Result<String, String>);

impl Saver {
    fn new() -> io::Result<Saver> {
        Ok(Saver {
            wake: Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?),
            results: channel(),
            done: BTreeMap::new(),
            count: 0,
        })
    }

    fn save(&mut self, picture: Picture, path: PathBuf) -> u64 {
        self.count += 1;
        let ticket = self.count;
        let (results, wake) = (self.results.0.clone(), Arc::clone(&self.wake));
        let work = move || {
            let result = picture
                .save(&path)
                .map(|()| path.to_string_lossy().into_owned())
                .map_err(|e| e.to_string());
            // If nobody listens any more, the screen is gone.
            let _ = results.send((ticket, result));
            let _ = rustix::io::write(&*wake, &1u64.to_ne_bytes());
        };
        if let Err(error) = std::thread::Builder::new()
            .name("picture".into())
            .spawn(work)
        {
            let message = format!("Can't start a thread to write a picture: {error}.");
            self.done.insert(ticket, Err(message));
        }
        ticket
    }

    fn collect(&mut self) {
        let _ = rustix::io::read(&*self.wake, &mut [0u8; 8]);
        self.done.extend(self.results.1.try_iter());
        // Whoever asked for some of them may have left. There are far fewer connections than this.
        while self.done.len() > 256 {
            self.done.pop_first();
        }
    }

    fn take(&mut self, ticket: u64) -> Option<Result<String, String>> {
        self.done.remove(&ticket)
    }
}
