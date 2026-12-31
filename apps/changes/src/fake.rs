//! A profile service that isn't one: the data of the approved design, kept in memory.
//!
//! Tests of models ask it directly and decide when its answers arrive. For tests of whole windows, an example serves it
//! on a message bus. It does what the real service promises, so that a click has the right consequences, and nothing
//! else: there is no Git, no Nix and no file behind it.

use crate::service::{Ask, Call, Code, Failure, Heard, Reply, Signal, Ticket};
use doma_bus::types::{
    Incoming, IncomingFrom, Job, JobState, Pending, PendingState, Question, Reach, Repository,
    Status, Uncommitted, Version, Visit,
};
use doma_profile::{
    Activation, Difference, Fit, Git, Setup, Setups, Shortcut, Wallpaper, activation_of, app_title,
    differences, differences_everywhere,
};
use jiff::ZonedDateTime;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

/// A version and what it says.
#[derive(Debug, Clone)]
pub struct Made {
    pub version: Version,
    pub setups: Setups,
    /// Which system it was made with. Going from one to another needs a restart.
    pub system: u32,
    /// Not on the disk any more.
    pub gone: bool,
}

/// What a job does when it is done.
#[derive(Debug, Clone)]
enum Effect {
    Push,
    Look,
    Build,
    /// Gets an app of the set, or takes it out.
    App(String),
    Activate,
    Visit(String),
    EndVisit,
    Get(Vec<doma_bus::types::Answer>),
}

pub struct World {
    pub author: doma_bus::types::GitAuthor,
    pub computer: String,
    /// The newest first.
    pub versions: Vec<Made>,
    pub pushed: usize,
    /// The profile on the disk.
    pub work: Setups,
    /// Versions from another computer, the newest first, and whether a look has found them.
    pub remote: Vec<Made>,
    pub found: bool,
    pub questions: Vec<Question>,
    pub pending: Vec<Pending>,
    pub visiting: Option<String>,
    /// What the profile was before the visit.
    start: Option<Setups>,
    /// The system that runs, if it isn't the newest version's. Only a restart changes it.
    runs: Option<u32>,
    pub looked: Option<String>,
    pub notice: Option<String>,
    pub needs_recovery_key: bool,
    pub firefox: Vec<String>,
    pub at_risk: Vec<String>,
    pub open_to_strangers: bool,
    /// The next build or download fails like this.
    pub breaks: Option<(String, String)>,
    /// Calls that fail the next time, whatever they carry.
    pub refuse: Vec<(Call, Failure)>,
    /// What was sent to the session manager.
    pub session: Vec<Call>,
    /// Said, and not heard yet.
    pub signals: VecDeque<Signal>,
    pub jobs: BTreeMap<String, Job>,
    under_way: VecDeque<(String, Effect)>,
    last_job: u32,
    pub now: ZonedDateTime,
}

/// The moment that the design shows.
pub fn noon() -> ZonedDateTime {
    "2026-12-24T14:05:00+00:00[UTC]".parse().expect("a time")
}

/// This time of day, so many days before `now`.
fn before(now: &ZonedDateTime, days: i64, clock: &str) -> String {
    use jiff::ToSpan;
    let time = clock.parse().expect("a time of day");
    let day = now.date().saturating_sub(days.days());
    let then = day
        .to_datetime(time)
        .to_zoned_datetime(now.time_zone().clone())
        .expect("a time");
    then.timestamp().to_string()
}

fn shortcut(keys: &str, open: &str) -> Shortcut {
    Shortcut {
        keys: keys.into(),
        open: Some(open.into()),
        action: None,
        run: None,
    }
}

fn wallpaper(name: &str) -> Option<Wallpaper> {
    Some(Wallpaper {
        file: format!("assets/{name}.jpg"),
        fit: Fit::Fill,
    })
}

fn first_setup() -> Setup {
    let mut setup: Setup = serde_json::from_value(json!({
        "schema": 1, "name": "Animation studio", "build": "1.0",
        "services": { "printing": true },
        "keep": { "folders": ["~/Documents", "~/Projects"] },
    }))
    .expect("a setup");
    setup.appearance.wallpaper = wallpaper("default");
    setup.night_light.on = true;
    setup.software.apps = vec!["firefox".into()];
    setup.shortcuts = vec![
        shortcut("Super+Return", "terminal"),
        shortcut("Super+E", "explorer"),
    ];
    setup.git = Git {
        private: Some("git@example.org:ana/doma.git".into()),
    };
    setup
}

/// The same on both computers.
fn both(setup: Setup) -> Setups {
    let computers = ["desktop", "thinkpad"].map(|name| (name.to_owned(), setup.clone()));
    Setups {
        common: setup,
        computers: computers.into(),
    }
}

fn change(setups: &Setups, edit: impl Fn(&mut Setup)) -> Setups {
    let mut setups = setups.clone();
    edit(&mut setups.common);
    setups.computers.values_mut().for_each(edit);
    setups
}

fn made(id: u32, message: &str, computer: &str, time: &str, setups: Setups, system: u32) -> Made {
    Made {
        version: Version {
            id: format!("{id:08x}{}", "0".repeat(32)),
            message: message.into(),
            computer: computer.into(),
            time: time.into(),
            current: false,
            reach: Reach::RightAway,
            local: false,
        },
        setups,
        system,
        gone: false,
    }
}

impl Default for World {
    fn default() -> World {
        World::new()
    }
}

impl World {
    /// The six versions of the design, with nothing changed since.
    pub fn new() -> World {
        World::at(&noon())
    }

    /// The same, as long before this moment as in the design.
    pub fn at(now: &ZonedDateTime) -> World {
        let a = both(first_setup());
        let b = change(&a, |s| s.night_light.on = false);
        let c = change(&b, |s| {
            s.software.apps.clear();
            s.services.insert("printing".into(), false);
        });
        let e = change(&c, |s| {
            s.appearance.wallpaper = wallpaper("meadow");
            s.shortcuts.retain(|shortcut| shortcut.keys != "Super+E");
        });
        let f = change(&e, |s| s.shortcuts.clear());
        let versions = vec![
            made(
                6,
                "Warmer evenings",
                "desktop",
                &before(now, 0, "09:12"),
                a.clone(),
                3,
            ),
            made(
                5,
                "Firefox and printing",
                "desktop",
                &before(now, 3, "18:40"),
                b,
                3,
            ),
            made(
                4,
                "System update",
                "thinkpad",
                &before(now, 3, "08:05"),
                c.clone(),
                2,
            ),
            made(
                3,
                "Plain blue wallpaper",
                "desktop",
                &before(now, 12, "21:17"),
                c,
                1,
            ),
            made(
                2,
                "Terminal shortcut",
                "desktop",
                &before(now, 24, "15:33"),
                e,
                1,
            ),
            made(1, "Start fresh", "desktop", &before(now, 24, "14:02"), f, 1),
        ];
        World {
            author: doma_bus::types::GitAuthor {
                name: "Mira".into(),
                email: "mira@example.org".into(),
            },
            computer: "desktop".into(),
            pushed: versions.len(),
            versions,
            work: a,
            remote: Vec::new(),
            found: false,
            questions: Vec::new(),
            pending: Vec::new(),
            visiting: None,
            start: None,
            runs: None,
            looked: Some(before(now, 0, "13:45")),
            notice: None,
            needs_recovery_key: false,
            firefox: Vec::new(),
            at_risk: Vec::new(),
            open_to_strangers: false,
            breaks: None,
            refuse: Vec::new(),
            session: Vec::new(),
            signals: VecDeque::new(),
            jobs: BTreeMap::new(),
            under_way: VecDeque::new(),
            last_job: 0,
            now: now.clone(),
        }
    }

    /// The scene of the design: Steam is built, three changes aren't committed, and thinkpad has news. Blender was installed
    /// last, and is there already.
    pub fn studio() -> World {
        World::studio_at(&noon())
    }

    pub fn studio_at(now: &ZonedDateTime) -> World {
        let mut world = World::at(now);
        world.edit("desktop", |s| s.software.apps.push("blender".into()));
        world.edit_all(|s| {
            s.shortcuts.push(shortcut("Super+B", "blender"));
            s.appearance.wallpaper = wallpaper("harbor");
        });
        world.pending.push(steam());
        world.news();
        world.found = true;
        world
    }

    /// Two versions that thinkpad pushed yesterday.
    pub fn news(&mut self) {
        let base = self.versions[self.versions.len() - self.pushed]
            .setups
            .clone();
        let one = change(&base, |s| s.software.apps.push("thunderbird".into()));
        let two = change(&one, |s| {
            s.shortcuts.push(shortcut("Super+M", "thunderbird"));
            s.night_light.warmth = 2700;
        });
        self.remote = vec![
            made(
                8,
                "Shortcut for mail",
                "thinkpad",
                &before(&self.now, 1, "22:31"),
                two,
                3,
            ),
            made(
                7,
                "Thunderbird on both",
                "thinkpad",
                &before(&self.now, 1, "22:10"),
                one,
                3,
            ),
        ];
        self.questions = vec![Question {
            id: "night".into(),
            about: "Night light".into(),
            here: "Warm".into(),
            there: "Warmer".into(),
            from: "thinkpad".into(),
        }];
    }

    pub fn edit(&mut self, computer: &str, edit: impl Fn(&mut Setup)) {
        if let Some(setup) = self.work.computers.get_mut(computer) {
            edit(setup);
        }
        self.signals.push_back(Signal::Status);
    }

    pub fn edit_all(&mut self, edit: impl Fn(&mut Setup)) {
        self.work = change(&self.work, edit);
        self.signals.push_back(Signal::Status);
    }

    /// Puts one of the uncommitted changes on the list of what isn't active yet, or says another state of what is there. An
    /// app of the set that is on its way has a job.
    pub fn wait_for(&mut self, key: &str, state: PendingState) {
        let there = self
            .pending
            .iter()
            .map(|pending| pending.difference.clone());
        let mut all = there.chain(self.changes());
        let Some(difference) = all.find(|difference| difference.key == key) else {
            return;
        };
        self.pending.retain(|pending| pending.difference.key != key);
        let pending = Pending {
            difference,
            state,
            snapshot: (state == PendingState::Built).then(|| "sha256-studio".into()),
            error: None,
            log: None,
        };
        let app = pending.app_of_the_set().map(str::to_owned);
        self.pending.push(pending);
        if let Some(app) = app.filter(|_| state == PendingState::Building) {
            self.get(&app);
        }
    }

    /// Begins the job for an app of the set, which is on the list already.
    fn get(&mut self, app: &str) {
        let removed = |pending: &&Pending| pending.difference.text.contains(" removed");
        let mut pending = self.pending.iter();
        let pending = pending.find(|pending| pending.app_of_the_set() == Some(app));
        let text = match pending.filter(removed) {
            Some(_) => format!("Taking {} out", app_title(app)),
            None => format!("Getting {} ready", app_title(app)),
        };
        let effect = Effect::App(app.into());
        self.begin("apps", Some(app.into()), &text, effect);
    }

    fn give_up(&mut self, app: &str) {
        let mut jobs = self.jobs.values();
        let job = jobs.find(|job| job.about.as_deref() == Some(app) && is_running(job));
        if let Some(id) = job.map(|job| job.id.clone()) {
            self.cancel(&id);
        }
    }

    fn cancel(&mut self, id: &str) {
        self.under_way.retain(|(job, _)| job != id);
        let Some(job) = self.jobs.get_mut(id) else {
            return;
        };
        job.state = JobState::Cancelled;
        self.signals.push_back(Signal::Job(Box::new(job.clone())));
        let app = job.about.clone();
        let mut pending = self.pending.iter_mut();
        let pending = pending.find(|p| app.is_some() && p.app_of_the_set() == app.as_deref());
        if let Some(pending) = pending {
            pending.state = PendingState::Waiting;
        }
        self.signals.push_back(Signal::Status);
    }

    /// What needs the system. All of it is built together.
    fn of_the_system(&mut self) -> impl Iterator<Item = &mut Pending> {
        let pending = self.pending.iter_mut();
        pending.filter(|pending| pending.app_of_the_set().is_none())
    }

    fn head(&self) -> &Made {
        &self.versions[0]
    }

    fn here(&self) -> Setup {
        self.work
            .computers
            .get(&self.computer)
            .unwrap_or(&self.work.common)
            .clone()
    }

    fn setup_of<'m>(&self, made: &'m Made) -> &'m Setup {
        made.setups
            .computers
            .get(&self.computer)
            .unwrap_or(&made.setups.common)
    }

    fn shows(&self) -> &Made {
        let visited = self.visiting.as_ref();
        visited
            .and_then(|id| self.find(id))
            .unwrap_or_else(|| self.head())
    }

    pub fn find(&self, id: &str) -> Option<&Made> {
        self.versions.iter().find(|made| made.version.id == id)
    }

    fn changes(&self) -> Vec<Difference> {
        differences_everywhere(&self.shows().setups, &self.work, &app_title)
    }

    fn running(&self) -> u32 {
        self.runs.unwrap_or(self.head().system)
    }

    fn shown(&self, made: &Made) -> Version {
        let here = self.shows();
        let mut version = made.version.clone();
        version.current = version.id == here.version.id;
        version.reach = match () {
            _ if version.current => Reach::RightAway,
            _ if made.gone => Reach::Build,
            _ if made.system != self.running() => Reach::Restart,
            _ => Reach::RightAway,
        };
        version
    }

    pub fn status(&self) -> Status {
        let times = ["13:31", "13:33", "13:34"].into_iter().cycle();
        let changes = self.changes().into_iter().zip(times);
        let changes = changes.map(|(difference, time)| Uncommitted {
            id: format!("id-{}", crate::words::slug(&difference.key)),
            difference,
            files: vec!["doma.toml".into()],
            when: Some(before(&self.now, 0, time)),
        });
        let unpushed = &self.versions[..self.versions.len() - self.pushed];
        let unpushed = unpushed.iter().filter(|made| !made.version.local);
        let news = self.found && !self.remote.is_empty();
        let mut pending = self.pending.clone();
        if self.shows().system != self.running() {
            pending.push(Pending {
                difference: Difference {
                    key: "lock".into(),
                    text: "Earlier system".into(),
                    activation: Activation::Reboot,
                    sensitive: false,
                    computers: Vec::new(),
                },
                state: PendingState::NeedsRestart,
                snapshot: None,
                error: None,
                log: None,
            });
        }
        Status {
            incoming: match news {
                true => vec![IncomingFrom {
                    computer: "thinkpad".into(),
                    versions: self.remote.len() as u32,
                }],
                false => Vec::new(),
            },
            newest: news.then(|| self.remote[0].version.time.clone()),
            looked: self.looked.clone(),
            restart: self
                .pending
                .iter()
                .any(|p| {
                    p.state == PendingState::Built && p.difference.activation == Activation::Reboot
                })
                .then(|| "It needs a restart, because the kernel is new.".into()),
            pending,
            uncommitted: changes.collect(),
            unpushed: unpushed.map(|made| made.version.message.clone()).collect(),
            visiting: self.visiting.as_ref().map(|_| self.shown(self.shows())),
            computer: Some(self.computer.clone()),
            computers: self.work.computers.keys().cloned().collect(),
            notice: self.notice.clone(),
            needs_recovery_key: self.needs_recovery_key,
            firefox: self.firefox.clone(),
        }
    }

    fn start(&mut self, kind: &str, text: &str, effect: Effect) -> Result<Reply, Failure> {
        Ok(Reply::Started(self.begin(kind, None, text, effect)))
    }

    fn begin(&mut self, kind: &str, about: Option<String>, text: &str, effect: Effect) -> String {
        self.last_job += 1;
        let id = format!("job-{}", self.last_job);
        let job = Job {
            id: id.clone(),
            kind: kind.into(),
            about,
            state: JobState::Running,
            text: text.into(),
            percent: Some(0),
            error: None,
            code: None,
            result: None,
        };
        self.jobs.insert(id.clone(), job.clone());
        self.under_way.push_back((id.clone(), effect));
        self.signals.push_back(Signal::Job(Box::new(job)));
        id
    }

    /// Answers a call, as the real service would.
    pub fn answer(&mut self, call: &Call) -> Result<Reply, Failure> {
        let same = |(refused, _): &(Call, Failure)| {
            std::mem::discriminant(refused) == std::mem::discriminant(call)
        };
        if let Some(at) = self.refuse.iter().position(same) {
            return Err(self.refuse.remove(at).1);
        }
        let missing = || Failure::new(Code::NotFound, "There is no such version.");
        let visiting = || {
            Failure::new(
                Code::Refused,
                "You are looking at an earlier version. Return first.",
            )
        };
        match call {
            Call::Status => Ok(Reply::Status(Box::new(self.status()))),
            Call::Setup => Ok(Reply::Setup(Box::new(self.here()))),
            Call::Versions => Ok(Reply::Versions(
                self.versions.iter().map(|made| self.shown(made)).collect(),
            )),
            Call::Compare(id) => {
                let made = self.find(id).ok_or_else(missing)?;
                let (here, there) = (self.here(), self.setup_of(made));
                let mut differences = differences(&here, there);
                differences.retain(|d| !d.key.starts_with("keep.") && !d.key.starts_with("git."));
                let older = made.system < self.shows().system;
                if made.system != self.shows().system {
                    differences.push(Difference {
                        key: "lock".into(),
                        text: match older {
                            true => "Earlier versions of the system and your apps",
                            false => "Newer versions of the system and your apps",
                        }
                        .into(),
                        activation: Activation::Rebuild,
                        sensitive: false,
                        computers: Vec::new(),
                    });
                }
                let stays = |app: &&String| older && here.software.apps.contains(app);
                Ok(Reply::Visit(Box::new(Visit {
                    version: self.shown(made),
                    differences,
                    older_apps: there.software.apps.iter().filter(stays).cloned().collect(),
                    leaves_doma_keys: !there.security.doma_keys,
                    restart: (made.system != self.running())
                        .then(|| "It needs a restart, because the kernel is different.".into()),
                })))
            }
            Call::ChangesIn(id) => {
                let at = self
                    .versions
                    .iter()
                    .position(|made| made.version.id == *id)
                    .ok_or_else(missing)?;
                let made = &self.versions[at];
                Ok(Reply::Differences(match self.versions.get(at + 1) {
                    Some(before) => {
                        differences_everywhere(&before.setups, &made.setups, &app_title)
                    }
                    None => Vec::new(),
                }))
            }
            Call::DiffOf(id) => {
                let at = self
                    .versions
                    .iter()
                    .position(|made| made.version.id == *id)
                    .ok_or_else(missing)?;
                let old = self.versions.get(at + 1).map(|made| &made.setups);
                Ok(Reply::Text(diff(old, &self.versions[at].setups)))
            }
            Call::Diff(ids) => {
                let old = &self.shows().setups;
                let new = self.with(ids);
                Ok(Reply::Text(diff(Some(old), &new)))
            }
            Call::SetAuthor(author) => {
                self.author = author.clone();
                Ok(Reply::Nothing)
            }
            Call::Commit { message, changes } => {
                if self.author.missing() {
                    return Ok(Reply::MissingAuthor(self.author.clone()));
                }
                if self.visiting.is_some() {
                    return Err(visiting());
                }
                let setups = self.with(changes);
                let id = 100 + self.versions.len() as u32;
                let mut new = made(
                    id,
                    message,
                    &self.computer,
                    &self.now.timestamp().to_string(),
                    setups,
                    2,
                );
                new.system = self.head().system;
                let id = new.version.id.clone();
                self.versions.insert(0, new);
                self.signals.push_back(Signal::Status);
                Ok(Reply::Text(id))
            }
            Call::Undo(id) => {
                let key = match self
                    .status()
                    .uncommitted
                    .into_iter()
                    .find(|change| change.id == *id)
                {
                    Some(change) => change.difference.key,
                    None => {
                        return Err(Failure::new(
                            Code::NotFound,
                            "This change is committed already.",
                        ));
                    }
                };
                let old = self.shows().setups.clone();
                carry_all(&old, &mut self.work, &key);
                let known = self.pending.len();
                self.pending.retain(|pending| pending.difference.key != key);
                if let Some(app) = key.strip_prefix("software.apps.").map(str::to_owned) {
                    self.give_up(&app);
                    // One that is there already goes again: out of the set at once, and out of the system with a build.
                    let is_there = self.pending.len() == known;
                    let of_the_set = activation_of(&key) == Some(Activation::Live);
                    if is_there {
                        self.pending.push(Pending {
                            difference: Difference {
                                text: format!("{} removed", app_title(&app)),
                                activation: activation_of(&key).unwrap_or(Activation::Rebuild),
                                key,
                                sensitive: false,
                                computers: Vec::new(),
                            },
                            state: match of_the_set {
                                true => PendingState::Building,
                                false => PendingState::Waiting,
                            },
                            snapshot: None,
                            error: None,
                            log: None,
                        });
                    }
                    if is_there && of_the_set {
                        self.get(&app);
                    }
                }
                self.signals.push_back(Signal::Status);
                Ok(Reply::Nothing)
            }
            Call::Push => self.start("push", "Pushing", Effect::Push),
            Call::Look => self.start("look", "Looking", Effect::Look),
            Call::Build => {
                let mut apps = Vec::new();
                for pending in &mut self.pending {
                    let app = pending.app_of_the_set();
                    let app = app.filter(|_| pending.state != PendingState::Building);
                    apps.extend(app.map(str::to_owned));
                    (pending.state, pending.error, pending.log) =
                        (PendingState::Building, None, None);
                }
                // They are first, so the build ends when all of it is there.
                for app in apps {
                    self.get(&app);
                }
                self.signals.push_back(Signal::Status);
                self.start("build", "Building", Effect::Build)
            }
            Call::Activate(_) => self.start("activate", "Activating", Effect::Activate),
            Call::Visit(id) => {
                self.find(id).ok_or_else(missing)?;
                self.start("visit", "Going there", Effect::Visit(id.clone()))
            }
            Call::EndVisit => match self.visiting {
                Some(_) => self.start("visit", "Going back", Effect::EndVisit),
                None => Err(Failure::new(
                    Code::Refused,
                    "You aren't looking at another version.",
                )),
            },
            Call::KeepVersion => {
                let Some(visited) = self.visiting.take().and_then(|id| self.find(&id).cloned())
                else {
                    return Err(Failure::new(
                        Code::Refused,
                        "You aren't looking at another version.",
                    ));
                };
                self.start = None;
                let message = format!("Back to \"{}\"", visited.version.message);
                let id = 100 + self.versions.len() as u32;
                let time = self.now.timestamp().to_string();
                let new = made(
                    id,
                    &message,
                    &self.computer,
                    &time,
                    visited.setups,
                    visited.system,
                );
                let id = new.version.id.clone();
                self.versions.insert(0, new);
                self.signals.push_back(Signal::Status);
                Ok(Reply::Text(id))
            }
            Call::Incoming => Ok(Reply::Incoming(Box::new(self.incoming()))),
            Call::GetChanges(answers) => {
                if self.visiting.is_some() {
                    return Err(visiting());
                }
                let answered = |question: &Question| {
                    answers.iter().any(|answer| answer.question == question.id)
                };
                if !self.questions.iter().all(answered) {
                    return Err(Failure::new(
                        Code::NeedsAnswer,
                        "Both computers changed the same setting.",
                    ));
                }
                self.start(
                    "get-changes",
                    "Getting the changes",
                    Effect::Get(answers.clone()),
                )
            }
            Call::CheckRepository(_) => Ok(Reply::Repository(Repository {
                reachable: true,
                open_to_strangers: self.open_to_strangers,
                unsure: false,
                error: None,
            })),
            Call::Job(id) => match self.jobs.get(id) {
                Some(job) => Ok(Reply::Job(Box::new(job.clone()))),
                None => Err(Failure::new(Code::NotFound, "There is no such job.")),
            },
            Call::Cancel(id) => {
                self.cancel(id);
                Ok(Reply::Nothing)
            }
            Call::AtRisk => Ok(Reply::Paths(self.at_risk.clone())),
            Call::Restart { .. } | Call::OpenApp(..) => {
                if matches!(call, Call::Restart { .. }) {
                    self.runs = Some(self.shows().system);
                }
                self.session.push(call.clone());
                Ok(Reply::Nothing)
            }
        }
    }

    fn incoming(&self) -> Incoming {
        if !self.found || self.remote.is_empty() || self.visiting.is_some() {
            return Incoming {
                versions: Vec::new(),
                differences: Vec::new(),
                questions: Vec::new(),
            };
        }
        let mut work = self.work.clone();
        self.take(&mut work, &[]);
        Incoming {
            versions: self
                .remote
                .iter()
                .map(|made| made.version.clone())
                .collect(),
            differences: differences_everywhere(&self.work, &work, &app_title),
            questions: self.questions.clone(),
        }
    }

    /// Puts what thinkpad pushed into a profile.
    fn take(&self, setups: &mut Setups, answers: &[doma_bus::types::Answer]) {
        let Some(newest) = self.remote.first() else {
            return;
        };
        for difference in differences_everywhere(&self.head().setups, &newest.setups, &app_title) {
            let asked = difference.key.starts_with("night-light") && !self.questions.is_empty();
            let theirs = answers.iter().any(|answer| answer.keep == "there");
            if !asked || theirs {
                carry_all(&newest.setups, setups, &difference.key);
            }
        }
    }

    /// The last version with these changes, or with all.
    fn with(&self, ids: &[String]) -> Setups {
        if ids.is_empty() {
            return self.work.clone();
        }
        let mut setups = self.shows().setups.clone();
        for change in self.status().uncommitted {
            if ids.contains(&change.id) {
                carry_all(&self.work, &mut setups, &change.difference.key);
            }
        }
        setups
    }

    pub fn is_idle(&self) -> bool {
        self.under_way.is_empty()
    }

    /// Moves the first job on: half of it, then the rest.
    pub fn step(&mut self) -> bool {
        let Some((id, effect)) = self.under_way.front().cloned() else {
            return false;
        };
        let halfway = self.jobs.get(&id).is_some_and(|job| job.percent == Some(0));
        if halfway {
            if let Some(job) = self.jobs.get_mut(&id) {
                job.percent = Some(50);
                self.signals.push_back(Signal::Job(Box::new(job.clone())));
            }
            return true;
        }
        self.under_way.pop_front();
        let (mut result, mut failure) = (json!({}), None);
        match effect {
            Effect::Push if !self.remote.is_empty() => {
                self.found = true;
                let text =
                    "Another computer pushed something first. Get the changes, then push again.";
                failure = Some(("needs-changes", text.to_owned()));
            }
            Effect::Push => {
                result = json!({ "versions": self.versions.len() - self.pushed });
                self.pushed = self.versions.len();
            }
            Effect::Look => {
                self.found = !self.remote.is_empty();
                self.looked = Some(self.now.timestamp().to_string());
                result = json!({ "versions": self.remote.len() });
            }
            Effect::App(app) => match self.breaks.take() {
                Some((error, log)) => {
                    let mut pending = self.pending.iter_mut();
                    if let Some(pending) = pending.find(|p| p.app_of_the_set() == Some(&app)) {
                        pending.state = PendingState::Failed;
                        (pending.error, pending.log) = (Some(error.clone()), Some(log));
                    }
                    failure = Some(("failed", error));
                }
                None => self
                    .pending
                    .retain(|pending| pending.app_of_the_set() != Some(&app)),
            },
            Effect::Build => match self.breaks.take() {
                Some((error, log)) => {
                    for pending in self.of_the_system() {
                        (pending.state, pending.snapshot) = (PendingState::Failed, None);
                        (pending.error, pending.log) = (Some(error.clone()), Some(log.clone()));
                    }
                    failure = Some(("build-failed", error));
                }
                None => {
                    for pending in self.of_the_system() {
                        pending.state = PendingState::Built;
                        pending.snapshot = Some("sha256-studio".into());
                    }
                }
            },
            Effect::Activate => {
                let restart = self
                    .pending
                    .iter()
                    .any(|p| p.difference.activation == Activation::Reboot);
                for pending in self.of_the_system() {
                    pending.state = PendingState::NeedsRestart;
                }
                if !restart {
                    self.pending
                        .retain(|pending| pending.app_of_the_set().is_some());
                }
                result = json!({ "generation": 13, "needs-restart": restart });
            }
            Effect::Visit(id) => {
                let restart = self
                    .find(&id)
                    .is_some_and(|made| made.system != self.running());
                self.go(&id);
                result = json!({ "generation": 12, "needs-restart": restart });
            }
            Effect::EndVisit => {
                let restart = self.running() != self.head().system;
                self.visiting = None;
                if let Some(start) = self.start.take() {
                    self.work = start;
                }
                self.versions.retain(|made| !made.version.local);
                self.pushed = self.pushed.min(self.versions.len());
                result = json!({ "generation": 13, "needs-restart": restart });
            }
            Effect::Get(answers) => {
                let mut work = self.work.clone();
                self.take(&mut work, &answers);
                self.work = work;
                let at = self.versions.len() - self.pushed;
                let mut remote = std::mem::take(&mut self.remote);
                if at > 0 {
                    let mut head = self.versions[0].setups.clone();
                    carry_new(&remote, &mut head);
                    self.versions[0].setups = head;
                }
                self.pushed += remote.len();
                self.versions.splice(at..at, remote.drain(..));
                self.questions.clear();
                self.wait_for_apps();
            }
        }
        if let Some(job) = self.jobs.get_mut(&id) {
            job.percent = Some(100);
            job.state = JobState::Done;
            job.result = Some(result);
            if let Some((code, text)) = failure {
                (job.state, job.result) = (JobState::Failed, None);
                (job.code, job.error) = (Some(code.into()), Some(text));
            }
            self.signals.push_back(Signal::Job(Box::new(job.clone())));
        }
        self.signals.push_back(Signal::Status);
        true
    }

    fn go(&mut self, id: &str) {
        let Some(there) = self.find(id).cloned() else {
            return;
        };
        if self.start.is_none() {
            self.start = Some(self.work.clone());
            if !self.changes().is_empty() {
                let text = "Changes you hadn't committed";
                let time = self.now.timestamp().to_string();
                let mut saved = made(
                    99,
                    text,
                    &self.computer,
                    &time,
                    self.work.clone(),
                    self.head().system,
                );
                saved.version.local = true;
                self.versions.insert(0, saved);
            }
        }
        self.visiting = Some(id.into());
        self.work = there.setups;
    }

    /// What thinkpad installed comes by itself.
    fn wait_for_apps(&mut self) {
        let news = Pending {
            difference: Difference {
                key: "software.apps.thunderbird".into(),
                text: "Thunderbird installed".into(),
                activation: Activation::Live,
                sensitive: false,
                computers: Vec::new(),
            },
            state: PendingState::Building,
            snapshot: None,
            error: None,
            log: None,
        };
        self.pending.push(news);
        self.get("thunderbird");
    }
}

/// An app of the last version that needs a part of the system.
fn steam() -> Pending {
    Pending {
        difference: Difference {
            key: "software.apps.steam".into(),
            text: "Steam installed".into(),
            activation: Activation::Rebuild,
            sensitive: false,
            computers: Vec::new(),
        },
        state: PendingState::Built,
        snapshot: Some("sha256-studio".into()),
        error: None,
        log: None,
    }
}

fn is_running(job: &Job) -> bool {
    job.state == JobState::Running
}

fn carry_new(remote: &[Made], setups: &mut Setups) {
    for app in remote
        .first()
        .iter()
        .flat_map(|made| &made.setups.common.software.apps)
    {
        let key = format!("software.apps.{app}");
        carry_all(&remote[0].setups, setups, &key);
    }
}

fn carry_all(from: &Setups, to: &mut Setups, key: &str) {
    carry(&from.common, &mut to.common, key);
    for (name, setup) in &mut to.computers {
        if let Some(from) = from.computers.get(name) {
            carry(from, setup, key);
        }
    }
}

/// Gives one setting the value that it has in another setup.
fn carry(from: &Setup, to: &mut Setup, key: &str) {
    if let Some(app) = key.strip_prefix("software.apps.") {
        to.software.apps.retain(|there| there != app);
        to.software.apps.extend(
            from.software
                .apps
                .iter()
                .filter(|there| *there == app)
                .cloned(),
        );
    } else if let Some(keys) = key.strip_prefix("shortcut.") {
        to.shortcuts.retain(|there| there.keys != keys);
        to.shortcuts.extend(
            from.shortcuts
                .iter()
                .filter(|there| there.keys == keys)
                .cloned(),
        );
    } else if let Some(name) = key.strip_prefix("services.") {
        to.services.remove(name);
        to.services
            .extend(from.services.get(name).map(|on| (name.to_owned(), *on)));
    } else if key == "appearance.wallpaper" {
        to.appearance = from.appearance.clone();
    } else if key.starts_with("night-light.") {
        to.night_light = from.night_light.clone();
    } else if key.starts_with("system.") {
        to.system = from.system.clone();
    } else if key.starts_with("keep.") {
        to.keep = from.keep.clone();
    }
}

/// The profile as TOML, only as far as the design shows it.
fn toml(setup: &Setup) -> Vec<String> {
    let mut lines = vec![
        "schema = 1".into(),
        format!("name = \"{}\"", setup.name),
        format!("build = \"{}\"", setup.build),
        String::new(),
        "[appearance]".into(),
    ];
    if let Some(wallpaper) = &setup.appearance.wallpaper {
        lines.push(format!(
            "wallpaper = {{ file = \"{}\", fit = \"fill\" }}",
            wallpaper.file
        ));
    }
    lines.extend([
        String::new(),
        "[night-light]".into(),
        format!("on = {}", setup.night_light.on),
    ]);
    if setup.night_light.warmth != 3400 {
        lines.push(format!("warmth = {}", setup.night_light.warmth));
    }
    lines.extend([String::new(), "[software]".into(), "apps = [".into()]);
    lines.extend(
        setup
            .software
            .apps
            .iter()
            .map(|app| format!("  \"{app}\",")),
    );
    lines.extend(["]".into(), String::new(), "[services]".into()]);
    lines.extend(
        setup
            .services
            .iter()
            .map(|(name, on)| format!("{name} = {on}")),
    );
    lines.extend([String::new(), "[keep]".into(), "folders = [".into()]);
    lines.extend(
        setup
            .keep
            .folders
            .iter()
            .map(|folder| format!("  \"{folder}\",")),
    );
    lines.push("]".into());
    for shortcut in &setup.shortcuts {
        lines.extend([
            String::new(),
            "[[shortcut]]".into(),
            format!("keys = \"{}\"", shortcut.keys),
        ]);
        lines.extend(shortcut.open.iter().map(|app| format!("open = \"{app}\"")));
    }
    lines
}

/// Both files as a unified diff, with everything around a change in one part.
fn diff(old: Option<&Setups>, new: &Setups) -> String {
    let own = |setups: &Setups| -> Vec<String> {
        let common = &setups.common.software.apps;
        let desktop = setups
            .computers
            .get("desktop")
            .map(|setup| &setup.software.apps);
        let only: Vec<&String> = desktop
            .into_iter()
            .flatten()
            .filter(|app| !common.contains(app))
            .collect();
        if only.is_empty() {
            return Vec::new();
        }
        let mut lines = vec!["[software]".to_owned(), "apps = [".into()];
        lines.extend(only.iter().map(|app| format!("  \"{app}\",")));
        lines.push("]".into());
        lines
    };
    let empty = Vec::new;
    let files = [
        (
            "doma.toml",
            old.map_or_else(empty, |old| toml(&old.common)),
            toml(&new.common),
        ),
        (
            "hosts/desktop/doma.toml",
            old.map_or_else(empty, own),
            own(new),
        ),
    ];
    files
        .iter()
        .map(|(name, old, new)| diff_of(name, old, new))
        .collect()
}

fn diff_of(name: &str, old: &[String], new: &[String]) -> String {
    if old == new {
        return String::new();
    }
    // The longest common part of what follows each pair of lines.
    let mut longest = vec![vec![0_u32; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            longest[i][j] = match old[i] == new[j] {
                true => longest[i + 1][j + 1] + 1,
                false => longest[i + 1][j].max(longest[i][j + 1]),
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines: Vec<(char, &str)> = Vec::new();
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            lines.push((' ', &old[i]));
            (i, j) = (i + 1, j + 1);
        } else if i < old.len() && (j >= new.len() || longest[i + 1][j] >= longest[i][j + 1]) {
            lines.push(('-', &old[i]));
            i += 1;
        } else {
            lines.push(('+', &new[j]));
            j += 1;
        }
    }
    let near = |at: usize| {
        let around = &lines[at.saturating_sub(3)..(at + 4).min(lines.len())];
        around.iter().any(|(side, _)| *side != ' ')
    };
    let mut text = format!("diff --git a/{name} b/{name}\n");
    if old.is_empty() {
        text += "new file mode 100644\n--- /dev/null\n";
    } else {
        text += &format!("index 0000000..1111111 100644\n--- a/{name}\n");
    }
    text += &format!("+++ b/{name}\n");
    let mut at = 0;
    while at < lines.len() {
        if !near(at) {
            at += 1;
            continue;
        }
        let end = (at..lines.len())
            .find(|at| !near(*at))
            .unwrap_or(lines.len());
        let part = &lines[at..end];
        let count = |other: char| part.iter().filter(|(side, _)| *side != other).count();
        let before = |other: char| {
            lines[..at]
                .iter()
                .filter(|(side, _)| *side != other)
                .count()
                + 1
        };
        let (old, new) = (count('+'), count('-'));
        text += &format!("@@ -{},{old} +{},{new} @@\n", before('+'), before('-'));
        for (side, line) in part {
            text += &format!("{side}{line}\n");
        }
        at = end;
    }
    text
}

/// A model that a [`Bench`] can drive.
pub trait Model {
    fn hear(&mut self, heard: Heard, now: &ZonedDateTime) -> Vec<Ask>;
}

/// Carries messages between a model and the world, in the order that a test wants.
pub struct Bench {
    pub world: World,
    /// Calls that wait for an answer.
    pub held: Vec<(Ticket, Call)>,
    /// Every call so far.
    pub calls: Vec<Call>,
    pub ticks: Vec<Duration>,
}

impl Bench {
    pub fn new(world: World) -> Bench {
        Bench {
            world,
            held: Vec::new(),
            calls: Vec::new(),
            ticks: Vec::new(),
        }
    }

    /// Takes what a model wants, without doing it yet.
    pub fn take(&mut self, asks: Vec<Ask>) {
        for ask in asks {
            match ask {
                Ask::Call(ticket, call) => {
                    self.calls.push(call.clone());
                    self.held.push((ticket, call));
                }
                Ask::Tick(after) => self.ticks.push(after),
            }
        }
    }

    /// Answers one call that waits.
    pub fn answer(&mut self, at: usize, model: &mut impl Model) {
        let (ticket, call) = self.held.remove(at);
        let answer = self.world.answer(&call);
        self.reply(ticket, answer, model);
    }

    pub fn reply(
        &mut self,
        ticket: Ticket,
        answer: Result<Reply, Failure>,
        model: &mut impl Model,
    ) {
        let asks = model.hear(Heard::Answer(ticket, answer), &self.world.now);
        self.take(asks);
    }

    pub fn say(&mut self, signal: Signal, model: &mut impl Model) {
        let asks = model.hear(Heard::Signal(signal), &self.world.now);
        self.take(asks);
    }

    /// Answers and says everything, until nobody waits any more. Jobs stay where they are.
    pub fn quiet(&mut self, model: &mut impl Model) {
        for _ in 0..1000 {
            if let Some(signal) = self.world.signals.pop_front() {
                self.say(signal, model);
            } else if !self.held.is_empty() {
                self.answer(0, model);
            } else {
                return;
            }
        }
        panic!(
            "the model never stops asking: {:?}",
            &self.calls[self.calls.len() - 20..]
        );
    }

    /// Lets all jobs end, too.
    pub fn finish(&mut self, model: &mut impl Model) {
        self.quiet(model);
        while self.world.step() {
            self.quiet(model);
        }
    }

    /// What the model did and what comes of it, to the end.
    pub fn run(&mut self, asks: Vec<Ask>, model: &mut impl Model) {
        self.take(asks);
        self.finish(model);
    }
}
