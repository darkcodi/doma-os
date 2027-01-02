//! From a change in the profile to the running system, as an app sees it: applying, building, activating. An app of the set
//! needs only the first of these, because the profile service gets it by itself.
//!
//! Software and Doma Update share this. It hears everything the services say, keeps what is about builds, and passes on the
//! rest as [`News`]. Answers can be late, come in any order, or never.

use crate::service::{Ask, Kind, Reply, State, Told, Trouble};
use doma_bus::types::{Applied, Job, JobState, Pending, PendingState};
use doma_profile::{Activation, app_title};
use std::collections::BTreeMap;

/// Where a change is between the profile and the running system.
#[derive(Debug, Clone, PartialEq)]
pub enum Going {
    /// Something is under way, such as "Building" or "Getting Blender ready".
    Working { text: String, percent: Option<u8> },
    /// In the profile, and nobody is building or getting it.
    Waiting,
    /// These changes take effect together once they are activated.
    Built {
        changes: Vec<String>,
        /// That it needs a restart, and why.
        restart: Option<String>,
    },
    Failed {
        text: String,
        /// The last lines of Nix.
        log: Option<String>,
    },
    /// Nothing more to do in this window.
    Note(String),
}

/// What is left for the app to deal with.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// The service can be asked, for the first time or again.
    Ready,
    /// It stopped. Its jobs ended with it.
    Gone,
    /// There is a new [`State`].
    State,
    /// The version on the visit is the current one now, so the change that was waiting for it can be made.
    Kept,
    /// The change wasn't made. [`Work::trouble`] says why.
    Refused,
    /// A job of another kind moved on.
    Job(Job),
    Answer {
        ask: Ask,
        reply: Result<Reply, Trouble>,
    },
}

/// The profile service, as far as anyone knows.
#[derive(Debug, Clone, PartialEq, Default)]
enum Service {
    /// Not heard from yet.
    #[default]
    Starting,
    Here,
    /// It is there, and there is no profile to change.
    NoProfile,
    Trouble(String),
}

struct Doing {
    /// The key of the setting it is about, or whatever tells it apart.
    about: String,
    text: String,
    percent: Option<u8>,
    /// It needs a build once it is in the profile.
    builds: bool,
    /// Over once a look at the state with this number is back.
    until: Option<u64>,
}

#[derive(Default)]
struct Activating {
    percent: Option<u8>,
    /// Over once a look at the state with this number is back.
    until: Option<u64>,
}

/// Looks at the state one at a time, and once more if something changed meanwhile.
#[derive(Default)]
struct Looks {
    running: bool,
    again: bool,
    sent: u64,
}

#[derive(Default)]
pub struct Work {
    service: Service,
    state: Option<State>,
    looks: Looks,
    doing: Option<Doing>,
    build: Option<Job>,
    /// The jobs that get apps of the set or take them out, by their IDs, until they end.
    apps: BTreeMap<String, Job>,
    /// A build was asked for, which also tries again what failed. Until a look with this number is back, the state says how
    /// that was before.
    asked: Option<u64>,
    /// A job getting an app from Flathub or a Debian repository.
    asking: Option<String>,
    activation: Option<Activating>,
    /// A change was taken back. If others are left once a look with this number is back, they need a build.
    rebuild: Option<u64>,
    /// Jobs that are over, because news of a job can overtake the answer that names it.
    ended: BTreeMap<String, Job>,
    /// What it is about, or `None` for everything, and what to say.
    trouble: Option<(Option<String>, String)>,
    asks: Vec<Ask>,
}

impl Work {
    pub fn ask(&mut self, ask: Ask) {
        self.asks.push(ask);
    }

    /// What has to be asked now.
    pub fn asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    pub fn state(&self) -> Option<&State> {
        self.state.as_ref()
    }

    /// Changes can be made: the service is there, has a profile and is done with the last change.
    pub fn is_free(&self) -> bool {
        self.service == Service::Here && self.doing.is_none()
    }

    /// The service is there, with or without a profile.
    pub fn is_there(&self) -> bool {
        matches!(self.service, Service::Here | Service::NoProfile)
    }

    /// Why nothing can be changed at all.
    pub fn service_trouble(&self) -> Option<&str> {
        match &self.service {
            Service::Starting | Service::Here => None,
            Service::NoProfile => Some(
                "There is no profile yet. Choose Start fresh or Get your setup back in the welcome window first.",
            ),
            Service::Trouble(text) => Some(text),
        }
    }

    pub fn try_service_again(&mut self) {
        self.service = Service::Starting;
        self.look();
    }

    /// What went wrong with this, or with everything.
    pub fn trouble(&self, about: &str) -> Option<&str> {
        let (what, text) = self.trouble.as_ref()?;
        what.as_ref()
            .is_none_or(|what| what == about)
            .then_some(text)
    }

    pub fn complain(&mut self, about: Option<String>, text: impl Into<String>) {
        self.trouble = Some((about, text.into()));
    }

    pub fn forget_trouble(&mut self) {
        self.trouble = None;
    }

    pub fn pending(&self, key: &str) -> Option<&Pending> {
        let mut pending = self.state.iter().flat_map(|state| &state.status.pending);
        pending.find(|pending| pending.difference.key == key)
    }

    /// The message of the version on a visit.
    pub fn visiting(&self) -> Option<&str> {
        Some(&self.state.as_ref()?.status.visiting.as_ref()?.message)
    }

    /// Asks for a change of the profile, and shows this text until it is made.
    pub fn begin(&mut self, about: &str, text: &str, ask: Ask, builds: bool) {
        self.trouble = None;
        self.doing = Some(Doing {
            about: about.into(),
            text: text.into(),
            percent: None,
            builds,
            until: None,
        });
        self.asks.push(ask);
    }

    /// The change with this key isn't committed yet, so it can be taken back without a trace.
    pub fn is_uncommitted(&self, key: &str) -> bool {
        let mut uncommitted = self
            .state
            .iter()
            .flat_map(|state| &state.status.uncommitted);
        uncommitted.any(|change| change.difference.key == key)
    }

    /// Takes a change back, through the way that is there: before it is committed by its ID, later by the opposite.
    pub fn undo(&mut self, key: &str, opposite: Ask) {
        if self.doing.is_some() {
            return;
        }
        let needs_build = self
            .pending(key)
            .is_none_or(|pending| pending.app_of_the_set().is_none());
        let mut uncommitted = self
            .state
            .iter()
            .flat_map(|state| &state.status.uncommitted);
        let change = uncommitted.find(|change| change.difference.key == key);
        let ask = change.map_or(opposite, |change| Ask::Undo(change.id.clone()));
        self.begin(key, "Taking the change back", ask, false);
        // The number comes with the answer. The system has nothing to do with an app of the set.
        self.rebuild = needs_build.then_some(u64::MAX);
    }

    /// Builds what is waiting, or tries again what failed.
    pub fn build(&mut self) {
        let is_free = self.build.as_ref().is_none_or(over);
        // An app can fail while a build goes on that has nothing to do with it, and the other way round.
        let one_waits = self.asked.is_none()
            && self.state.iter().any(|state| {
                let mut pending = state.status.pending.iter();
                pending.any(|one| rests(one.state))
            });
        if is_free || one_waits {
            self.trouble = None;
            self.start_build();
        }
    }

    fn start_build(&mut self) {
        // The number comes with the answer.
        self.asked = Some(u64::MAX);
        if self.build.as_ref().is_none_or(over) {
            // Shows at once. The service gives it a number later.
            self.build = Some(Job {
                id: String::new(),
                kind: "build".into(),
                about: None,
                state: JobState::Running,
                text: String::new(),
                percent: None,
                error: None,
                code: None,
                result: None,
            });
        }
        self.asks.push(Ask::Build);
    }

    /// Activates everything that was built together with this change.
    pub fn activate(&mut self, key: &str) {
        let is_built = |pending: &&Pending| {
            pending.state == PendingState::Built || pending.comes_with_activate()
        };
        let pending = self.pending(key).filter(is_built);
        let snapshot = pending.and_then(|pending| pending.snapshot.clone());
        if let Some(snapshot) = snapshot
            && self.activation.is_none()
            && self.doing.is_none()
        {
            self.trouble = None;
            self.activation = Some(Activating::default());
            self.asks.push(Ask::Activate(snapshot));
        }
    }

    /// Asks how things are. Returns the number of a look that sees everything that has happened up to now.
    pub fn look(&mut self) -> u64 {
        let looks = &mut self.looks;
        if looks.running {
            // The one that is under way may have looked before this happened.
            looks.again = true;
            return looks.sent + 1;
        }
        looks.running = true;
        looks.sent += 1;
        self.asks.push(Ask::State);
        looks.sent
    }

    pub fn told(&mut self, told: Told) -> Option<News> {
        match told {
            Told::Ready => {
                self.look();
                Some(News::Ready)
            }
            Told::Gone(trouble) => {
                self.gone(trouble);
                Some(News::Gone)
            }
            Told::Changed => {
                self.look();
                None
            }
            Told::JobChanged(job) => self.job(*job),
            Told::Answer { ask, reply } => self.answered(ask, reply),
        }
    }

    /// The answers a service owes never come once it is gone.
    fn gone(&mut self, trouble: Trouble) {
        self.service = Service::Trouble(trouble.text.clone());
        self.looks.running = false;
        self.looks.again = false;
        self.build = None;
        self.apps.clear();
        self.asked = None;
        self.activation = None;
        self.asking = None;
        self.rebuild = None;
        self.ended.clear();
        if let Some(doing) = self.doing.take() {
            self.trouble = Some((Some(doing.about), trouble.text));
        }
    }

    fn answered(&mut self, ask: Ask, reply: Result<Reply, Trouble>) -> Option<News> {
        match (ask, reply) {
            // A list can be ready before the start request returns its job ID.
            (ask @ Ask::ReadDebian(_), Ok(Reply::Job(mut job))) => {
                if let Some(ended) = self.ended.get(&job.id) {
                    *job = ended.clone();
                }
                return Some(News::Answer {
                    ask,
                    reply: Ok(Reply::Job(job)),
                });
            }
            (Ask::State, reply) => return self.looked(reply),
            (Ask::Apply(_) | Ask::Undo(_), Ok(reply)) => {
                self.settle();
                // The service gets an app of the set by itself.
                let nothing = |applied: &Applied| {
                    !applied.changed || applied.activation < Activation::Rebuild
                };
                let to_build = !matches!(&reply, Reply::Applied(applied) if nothing(applied));
                let builds = self
                    .doing
                    .as_mut()
                    .is_some_and(|doing| std::mem::take(&mut doing.builds));
                if builds && to_build {
                    self.start_build();
                }
            }
            (Ask::KeepVersion, Ok(_)) => {
                self.look();
                self.doing = None;
                return Some(News::Kept);
            }
            (Ask::InstallFromFlathub(_) | Ask::InstallFromDebian(_), Ok(Reply::Job(job))) => {
                self.asking = Some(job.id.clone());
                return self.job(*job);
            }
            (Ask::RemoveDownload(_), Ok(_)) => self.settle(),
            (
                Ask::InstallFromFlathub(_) | Ask::InstallFromDebian(_) | Ask::RemoveDownload(_),
                Err(trouble),
            ) => {
                self.refused(trouble);
                return Some(News::Refused);
            }
            (Ask::Apply(_) | Ask::Undo(_) | Ask::KeepVersion, Err(trouble)) => {
                self.refused(trouble);
                return Some(News::Refused);
            }
            (Ask::Build, Err(trouble)) => {
                (self.build, self.asked) = (None, None);
                self.trouble = Some((None, trouble.text));
                self.look();
            }
            (Ask::Activate(_), Err(trouble)) => {
                self.activation = None;
                self.trouble = Some((None, trouble.text));
                self.look();
            }
            (Ask::Build, Ok(Reply::Job(job))) => {
                self.asked = Some(self.look());
                return self.job(*job);
            }
            (Ask::Activate(_), Ok(Reply::Job(job))) => return self.job(*job),
            (ask, reply) => return Some(News::Answer { ask, reply }),
        }
        None
    }

    /// The change that was begun can't be made.
    pub fn refused(&mut self, trouble: Trouble) {
        self.rebuild = None;
        let about = self.doing.take().map(|doing| doing.about);
        self.trouble = Some((about, trouble.text));
        self.look();
    }

    /// What was begun was stopped before anything had changed.
    pub fn stopped(&mut self) {
        self.rebuild = None;
        self.doing = None;
        self.look();
    }

    /// What was begun is done, and shows with the next look.
    pub fn settle(&mut self) {
        let until = Some(self.look());
        if let Some(doing) = &mut self.doing {
            doing.until = until;
        }
        if self.rebuild.is_some() {
            self.rebuild = until;
        }
    }

    /// Like [`settle`](Work::settle), and what was begun needs a build now.
    pub fn settle_and_build(&mut self) {
        self.settle();
        self.start_build();
    }

    fn looked(&mut self, reply: Result<Reply, Trouble>) -> Option<News> {
        // The service went away and came back meanwhile. This is from before.
        if reply.is_err() && !self.looks.running {
            return None;
        }
        self.looks.running = false;
        let number = self.looks.sent;
        let seen = |until: Option<u64>| until.is_some_and(|until| until <= number);
        match reply {
            Ok(Reply::State(state)) => {
                self.service = Service::Here;
                if self.doing.as_ref().is_some_and(|doing| seen(doing.until)) {
                    self.doing = None;
                }
                if self.activation.as_ref().is_some_and(|a| seen(a.until)) {
                    self.activation = None;
                }
                if seen(self.asked) {
                    self.asked = None;
                }
                if seen(self.rebuild) {
                    self.rebuild = None;
                    let mut left = state.status.pending.iter();
                    // An app of the set that waits has a reason, and this has nothing to do with it.
                    if left.any(|pending| {
                        pending.state == PendingState::Waiting && pending.app_of_the_set().is_none()
                    }) {
                        self.start_build();
                    }
                }
                self.state = Some(*state);
            }
            Ok(_) => {}
            Err(trouble) => {
                self.service = match trouble.kind {
                    Kind::NotFound => Service::NoProfile,
                    _ => Service::Trouble(trouble.text),
                };
                self.doing = None;
            }
        }
        if std::mem::take(&mut self.looks.again) {
            self.look();
        }
        Some(News::State)
    }

    fn job(&mut self, job: Job) -> Option<News> {
        // An answer that was on its way when the job ended still says that it is running.
        let job = match self.ended.get(&job.id) {
            Some(ended) => ended.clone(),
            None => {
                if over(&job) {
                    self.ended.insert(job.id.clone(), job.clone());
                }
                job
            }
        };
        match job.kind.as_str() {
            "build" => {
                let newer = self
                    .build
                    .as_ref()
                    .is_none_or(|build| place(&build.id) <= place(&job.id));
                if newer {
                    if over(&job) {
                        self.look();
                    }
                    self.build = Some(job);
                }
            }
            "apps" if self.asking.as_ref() == Some(&job.id) => {
                let Some(doing) = &mut self.doing else {
                    self.asking = None;
                    return None;
                };
                if !over(&job) {
                    doing.text = job.text;
                    doing.percent = job.percent;
                    return None;
                }
                self.asking = None;
                match job.error {
                    Some(error) => self.refused(Trouble::new(Kind::Refused, error)),
                    None => self.settle(),
                }
            }
            "apps" if over(&job) => {
                self.apps.remove(&job.id);
                self.look();
            }
            "apps" => {
                self.apps.insert(job.id.clone(), job);
            }
            "activate" => {
                let until = over(&job).then(|| self.look());
                // One that began in another window counts too.
                if until.is_none() || self.activation.is_some() {
                    self.activation = Some(Activating {
                        percent: job.percent,
                        until,
                    });
                    if let Some(error) = job.error {
                        self.trouble = Some((None, error));
                    }
                }
            }
            _ => return Some(News::Job(job)),
        }
        None
    }

    /// What is going on with the setting with this key.
    pub fn going(&self, key: &str) -> Option<Going> {
        if let Some(doing) = self.doing.as_ref().filter(|doing| doing.about == key) {
            return Some(Going::Working {
                text: doing.text.clone(),
                percent: doing.percent,
            });
        }
        let pending = self.pending(key)?;
        let state = self.state_of(pending);
        if let Some(app) = pending.app_of_the_set()
            && state == PendingState::Building
        {
            let job = self.job_about(app);
            let text = job.map(|job| job.text.trim());
            return Some(Going::Working {
                text: text.filter(|text| !text.is_empty()).map_or_else(
                    || match self.is_wanted(app) {
                        true => format!("Getting {} ready", app_title(app)),
                        false => format!("Taking {} out", app_title(app)),
                    },
                    str::to_owned,
                ),
                percent: job.and_then(|job| job.percent),
            });
        }
        // What was built meanwhile, or not yet, waits for the next one.
        let is_built = state == PendingState::Built
            || state == PendingState::Waiting && pending.comes_with_activate();
        if let Some(activation) = &self.activation
            && is_built
        {
            return Some(Going::Working {
                text: "Activating".into(),
                percent: activation.percent,
            });
        }
        // An app of the set has nothing to do with it.
        let build = self.build.as_ref();
        let build = build.filter(|_| pending.app_of_the_set().is_none());
        let running = build.filter(|job| !over(job));
        let building = |percent| Going::Working {
            // Doma Update can continue a build with Finish after the update job has ended.
            text: running
                .filter(|job| {
                    key == "lock"
                        && (job.text.starts_with("Downloading")
                            || job.text.starts_with("Compiling Doma"))
                })
                .map_or_else(|| "Building".into(), |job| job.text.clone()),
            percent,
        };
        Some(match state {
            PendingState::Building => building(running.and_then(|job| job.percent)),
            // The status can be a moment behind the click. Without one, a job of this kind says nothing about the system: it
            // can go on for long and only wait for an app.
            PendingState::Waiting | PendingState::Failed
                if running.is_some() && self.asked.is_some() =>
            {
                building(None)
            }
            _ if is_built => Going::Built {
                changes: self.together(pending),
                restart: self
                    .state
                    .as_ref()
                    .and_then(|state| state.status.restart.clone()),
            },
            PendingState::Waiting | PendingState::Built => Going::Waiting,
            PendingState::Failed => Going::Failed {
                text: pending
                    .error
                    .clone()
                    .or_else(|| build.and_then(|job| job.error.clone()))
                    .unwrap_or_else(|| {
                        "The build failed. Nothing on this computer has changed.".into()
                    }),
                log: pending.log.clone(),
            },
            PendingState::NeedsRestart => {
                Going::Note("Ready. The next restart finishes it.".into())
            }
            PendingState::NeedsSignIn => {
                Going::Note("Ready. It is there the next time you sign in.".into())
            }
        })
    }

    /// Where a change stands. The status can be a moment behind the click that asks for an app of the set once more.
    pub fn state_of(&self, pending: &Pending) -> PendingState {
        let again = self.asked.is_some() && pending.app_of_the_set().is_some();
        match pending.state {
            state if again && rests(state) => PendingState::Building,
            state => state,
        }
    }

    /// The job that works on this app of the set, the newest if there are several. One that is about several apps says nothing
    /// about this one.
    fn job_about(&self, app: &str) -> Option<&Job> {
        let jobs = self.apps.values();
        let jobs = jobs.filter(|job| job.about.as_deref() == Some(app));
        jobs.max_by_key(|job| place(&job.id))
    }

    /// The profile has it on this computer.
    fn is_wanted(&self, app: &str) -> bool {
        let mut apps = self.state.iter().flat_map(|state| {
            let software = &state.setup.software;
            let all = software.apps.iter().chain(software.flathub.keys());
            all.chain(software.files.keys())
        });
        apps.any(|name| name == app)
    }

    /// Everything that was built from the same snapshot, because it is activated together.
    fn together(&self, pending: &Pending) -> Vec<String> {
        let all = self.state.iter().flat_map(|state| &state.status.pending);
        all.filter(|other| other.snapshot == pending.snapshot)
            .map(|other| other.difference.text.clone())
            .collect()
    }
}

/// Nobody works on it, and somebody can ask for it once more.
fn rests(state: PendingState) -> bool {
    matches!(state, PendingState::Waiting | PendingState::Failed)
}

/// A job that won't change any more.
pub fn over(job: &Job) -> bool {
    matches!(
        job.state,
        JobState::Done | JobState::Failed | JobState::Cancelled
    )
}

/// Jobs are numbered in the order in which they start.
fn place(id: &str) -> Option<u64> {
    id.rsplit('-').next()?.parse().ok()
}
