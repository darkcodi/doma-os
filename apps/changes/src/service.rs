//! What an app asks of Doma's services, and what comes back, as plain data.
//!
//! A model never waits. It hands out [`Ask`]s and goes on. Whatever comes back, late, in any order or never, arrives as
//! [`Heard`]. Tests answer in place of the services, and [`crate::link`] talks to the real ones.

use doma_bus::types::{Answer, Incoming, Job, JobState, Repository, Status, Version, Visit};
use doma_profile::{Difference, Setup};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// Tells answers apart. Never used twice.
pub type Ticket = u64;

/// A request to the profile service or the session manager.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Status,
    Setup,
    Versions,
    Compare(String),
    ChangesIn(String),
    DiffOf(String),
    Diff(Vec<String>),
    SetAuthor(doma_bus::types::GitAuthor),
    Commit {
        message: String,
        changes: Vec<String>,
    },
    Push,
    Look,
    Incoming,
    GetChanges(Vec<Answer>),
    CheckRepository(String),
    Build,
    Activate(String),
    Undo(String),
    Visit(String),
    EndVisit,
    KeepVersion,
    Job(String),
    Cancel(String),
    /// Temporary folders with new files in them.
    AtRisk,
    /// Asks the session manager to restart the computer, or to do it whoever wants to wait.
    Restart {
        anyway: bool,
    },
    /// Asks the session manager for an app, with what it should show.
    OpenApp(&'static str, Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    MissingAuthor(doma_bus::types::GitAuthor),
    Nothing,
    /// A diff, or the ID of a version.
    Text(String),
    Paths(Vec<String>),
    /// The work goes on as a job with this ID.
    Started(String),
    Job(Box<Job>),
    /// A job that [`Reply::Started`] announced is done, with its result.
    Finished(Option<Value>),
    Status(Box<Status>),
    Setup(Box<Setup>),
    Versions(Vec<Version>),
    Visit(Box<Visit>),
    Differences(Vec<Difference>),
    Incoming(Box<Incoming>),
    Repository(Repository),
}

/// Why something didn't work. `text` is a sentence for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: Code,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    NotFound,
    Refused,
    Denied,
    Busy,
    Timeout,
    NeedsAnswer,
    NeedsChanges,
    Changed,
    InvalidProfile,
    NewerSchema,
    BuildFailed,
    /// Nobody is there to answer.
    Unavailable,
    Cancelled,
    Failed,
}

impl Failure {
    pub fn new(code: Code, text: impl Into<String>) -> Failure {
        Failure {
            code,
            text: text.into(),
        }
    }

    pub fn unavailable() -> Failure {
        Failure::new(
            Code::Unavailable,
            "Doma can't reach your profile right now.",
        )
    }
}

/// What the service says by itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    Status,
    /// Settings that need no build have changed.
    Setup,
    Job(Box<Job>),
    /// The service stopped. Nothing it was asked will be answered.
    Gone,
    /// It is there, for the first time or again.
    Here,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    Answer(Ticket, Result<Reply, Failure>),
    Signal(Signal),
}

/// What a model wants done.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Call(Ticket, Call),
    /// Come back with a tick after this time, once.
    Tick(Duration),
}

/// The model's side of the conversation: what was asked, what still runs, and what all jobs are doing.
#[derive(Debug, Default)]
pub struct Service {
    last: Ticket,
    waiting: BTreeMap<Ticket, Call>,
    /// Calls that turned into jobs.
    running: Vec<(Call, String)>,
    /// Every job heard of, whoever started it. A job that ended stays, because a late message could say it still runs.
    jobs: BTreeMap<String, Job>,
}

/// How many jobs that ended are remembered.
const REMEMBERED: usize = 50;

impl Service {
    #[must_use]
    pub fn call(&mut self, call: Call) -> Ask {
        self.last += 1;
        self.waiting.insert(self.last, call.clone());
        Ask::Call(self.last, call)
    }

    /// Whether a call like this has been asked and isn't done yet, its job included.
    pub fn busy(&self, like: impl Fn(&Call) -> bool) -> bool {
        self.waiting.values().any(&like) || self.running.iter().any(|(call, _)| like(call))
    }

    /// The job that a call turned into, as far as anything is known about it.
    pub fn job_of(&self, like: impl Fn(&Call) -> bool) -> Option<&Job> {
        let (_, id) = self.running.iter().find(|(call, _)| like(call))?;
        self.jobs.get(id)
    }

    /// The ID of that job.
    pub fn id_of(&self, like: impl Fn(&Call) -> bool) -> Option<&str> {
        let (_, id) = self.running.iter().find(|(call, _)| like(call))?;
        Some(id)
    }

    /// A job of this kind that hasn't ended, whoever started it. The newest one.
    pub fn under_way(&self, kind: &str) -> Option<&Job> {
        let jobs = self
            .jobs
            .values()
            .filter(|job| job.kind == kind && !ended(job));
        jobs.max_by_key(|job| number(&job.id))
    }

    /// The job that gets this app of the set or takes it out. The newest one.
    pub fn about_app(&self, app: &str) -> Option<&Job> {
        let jobs = self
            .jobs
            .values()
            .filter(|job| job.kind == "apps" && !ended(job));
        let jobs = jobs.filter(|job| job.about.as_deref() == Some(app));
        jobs.max_by_key(|job| number(&job.id))
    }

    /// Whether a call like this has no answer yet. With one, its job may go on for long.
    pub fn asking(&self, like: impl Fn(&Call) -> bool) -> bool {
        self.waiting.values().any(like)
    }

    /// Takes in what was heard. Returns the calls that are done now, with how they went. A call that turned into a job
    /// is done when the job is.
    pub fn hear(
        &mut self,
        heard: Heard,
        asks: &mut Vec<Ask>,
    ) -> Vec<(Call, Result<Reply, Failure>)> {
        match heard {
            Heard::Answer(ticket, answer) => {
                // An answer nobody waits for any more, such as one from before the service stopped.
                let Some(call) = self.waiting.remove(&ticket) else {
                    return Vec::new();
                };
                match (call, answer) {
                    (Call::Job(id), Ok(Reply::Job(job))) if job.id == id => self.moved(*job),
                    // Too old to be remembered. It ended, and nobody can say how.
                    (Call::Job(id), Err(failure)) => self.ended(&id, Err(failure)),
                    (Call::Job(_), Ok(_)) => Vec::new(),
                    (call, Ok(Reply::Started(id))) => {
                        self.running.push((call, id.clone()));
                        if let Some(job) = self.jobs.get(&id).filter(|job| ended(job)).cloned() {
                            return self.ended(&id, outcome(job));
                        }
                        // Its first signals may have been missed.
                        asks.push(self.call(Call::Job(id)));
                        Vec::new()
                    }
                    (call, answer) => vec![(call, answer)],
                }
            }
            Heard::Signal(Signal::Job(job)) => self.moved(*job),
            Heard::Signal(Signal::Gone) => {
                self.jobs.clear();
                let waiting = std::mem::take(&mut self.waiting).into_values();
                let running = std::mem::take(&mut self.running)
                    .into_iter()
                    .map(|(call, _)| call);
                waiting
                    .filter(|call| !matches!(call, Call::Job(_)))
                    .chain(running)
                    .map(|call| (call, Err(Failure::unavailable())))
                    .collect()
            }
            Heard::Signal(_) => Vec::new(),
        }
    }

    fn moved(&mut self, job: Job) -> Vec<(Call, Result<Reply, Failure>)> {
        if self.jobs.get(&job.id).is_some_and(ended) {
            return Vec::new();
        }
        let id = job.id.clone();
        self.jobs.insert(id.clone(), job.clone());
        if !ended(&job) {
            return Vec::new();
        }
        let mut old: Vec<String> = self
            .jobs
            .values()
            .filter(|job| ended(job))
            .map(|job| job.id.clone())
            .collect();
        old.sort_by_key(|id| std::cmp::Reverse(number(id)));
        for id in old.into_iter().skip(REMEMBERED) {
            self.jobs.remove(&id);
        }
        self.ended(&id, outcome(job))
    }

    fn ended(
        &mut self,
        id: &str,
        how: Result<Reply, Failure>,
    ) -> Vec<(Call, Result<Reply, Failure>)> {
        let (done, running) = std::mem::take(&mut self.running)
            .into_iter()
            .partition(|(_, job)| job == id);
        self.running = running;
        let done: Vec<(Call, String)> = done;
        done.into_iter()
            .map(|(call, _)| (call, how.clone()))
            .collect()
    }
}

fn ended(job: &Job) -> bool {
    matches!(
        job.state,
        JobState::Done | JobState::Failed | JobState::Cancelled
    )
}

/// `job-12` is newer than `job-9`.
fn number(id: &str) -> u64 {
    let digits = id.rsplit('-').next().unwrap_or_default();
    digits.parse().unwrap_or_default()
}

fn outcome(job: Job) -> Result<Reply, Failure> {
    let text = |job: &Job| match &job.error {
        Some(error) => error.clone(),
        None => job.text.clone(),
    };
    match job.state {
        JobState::Failed => {
            let code = match job.code.as_deref() {
                // Then nothing was built, and only this says why.
                Some("keeps-changing") | None => Code::Failed,
                // Whatever it was, the status has it at each change that the build was for.
                Some(_) if job.kind == "build" => Code::BuildFailed,
                Some(name) => code_named(name),
            };
            Err(Failure::new(code, text(&job)))
        }
        JobState::Cancelled => Err(Failure::new(Code::Cancelled, text(&job))),
        _ => Ok(Reply::Finished(job.result)),
    }
}

/// The codes of docs and jobs, such as `needs-changes`. `unavailable` isn't [`Code::Unavailable`] here: whoever says it
/// is there, and misses somebody else.
pub fn code_named(name: &str) -> Code {
    match name {
        "not-found" => Code::NotFound,
        "refused" | "on-a-visit" => Code::Refused,
        "denied" => Code::Denied,
        "busy" => Code::Busy,
        "timeout" => Code::Timeout,
        "needs-answer" => Code::NeedsAnswer,
        "needs-changes" => Code::NeedsChanges,
        "changed" => Code::Changed,
        "profile-has-problems" | "invalid-profile" => Code::InvalidProfile,
        "newer-schema" => Code::NewerSchema,
        "build-failed" => Code::BuildFailed,
        _ => Code::Failed,
    }
}

/// `needs-restart` in the result of a job that changes the system.
pub fn needs_restart(result: Option<&Value>) -> bool {
    result
        .and_then(|result| result.get("needs-restart"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, state: JobState) -> Job {
        Job {
            id: id.into(),
            kind: "push".into(),
            about: None,
            state,
            text: "Pushing".into(),
            percent: None,
            error: (state == JobState::Failed).then(|| "The repository is newer.".into()),
            code: (state == JobState::Failed).then(|| "needs-changes".into()),
            result: None,
        }
    }

    fn ask(service: &mut Service, call: Call) -> Ticket {
        match service.call(call) {
            Ask::Call(ticket, _) => ticket,
            Ask::Tick(_) => unreachable!(),
        }
    }

    fn answer(service: &mut Service, ticket: Ticket, reply: Reply) -> (Vec<Ask>, usize) {
        let mut asks = Vec::new();
        let done = service.hear(Heard::Answer(ticket, Ok(reply)), &mut asks);
        (asks, done.len())
    }

    #[test]
    fn a_call_with_a_job_is_done_when_the_job_is() {
        let mut service = Service::default();
        let push = ask(&mut service, Call::Push);
        assert!(service.busy(|call| *call == Call::Push));
        let (asks, done) = answer(&mut service, push, Reply::Started("job-1".into()));
        assert_eq!((asks.len(), done), (1, 0), "asks once how the job is doing");
        assert!(service.busy(|call| *call == Call::Push));

        let mut asks = Vec::new();
        let done = service.hear(
            Heard::Signal(Signal::Job(job("job-1", JobState::Failed).into())),
            &mut asks,
        );
        assert!(matches!(&done[..], [(Call::Push, Err(f))] if f.code == Code::NeedsChanges));
        assert!(!service.busy(|call| *call == Call::Push));
    }

    #[test]
    fn a_job_that_ends_before_its_id_arrives_isnt_missed() {
        let mut service = Service::default();
        let push = ask(&mut service, Call::Push);
        let mut asks = Vec::new();
        assert!(
            service
                .hear(
                    Heard::Signal(Signal::Job(job("job-1", JobState::Done).into())),
                    &mut asks
                )
                .is_empty()
        );
        let (asks, done) = answer(&mut service, push, Reply::Started("job-1".into()));
        assert_eq!((asks.len(), done), (0, 1));
    }

    #[test]
    fn an_old_state_never_brings_a_job_back() {
        let mut service = Service::default();
        let push = ask(&mut service, Call::Push);
        let (asks, _) = answer(&mut service, push, Reply::Started("job-1".into()));
        let Some(Ask::Call(late, Call::Job(_))) = asks.first() else {
            panic!("{asks:?}");
        };
        service.hear(
            Heard::Signal(Signal::Job(job("job-1", JobState::Done).into())),
            &mut Vec::new(),
        );
        assert_eq!(
            answer(
                &mut service,
                *late,
                Reply::Job(job("job-1", JobState::Running).into())
            )
            .1,
            0
        );
        assert!(service.under_way("push").is_none());
    }

    #[test]
    fn everything_ends_when_the_service_stops() {
        let mut service = Service::default();
        let push = ask(&mut service, Call::Push);
        answer(&mut service, push, Reply::Started("job-1".into()));
        let status = ask(&mut service, Call::Status);
        let done = service.hear(Heard::Signal(Signal::Gone), &mut Vec::new());
        assert_eq!(done.len(), 2);
        assert!(
            done.iter()
                .all(|(_, how)| matches!(how, Err(f) if f.code == Code::Unavailable))
        );
        // Its last words come too late.
        assert_eq!(answer(&mut service, status, Reply::Nothing).1, 0);
    }

    #[test]
    fn the_newest_job_of_a_kind_counts() {
        let mut service = Service::default();
        for id in ["job-9", "job-10"] {
            service.hear(
                Heard::Signal(Signal::Job(job(id, JobState::Running).into())),
                &mut Vec::new(),
            );
        }
        assert_eq!(
            service.under_way("push").map(|job| job.id.as_str()),
            Some("job-10")
        );
    }

    #[test]
    fn jobs_that_ended_dont_pile_up() {
        let mut service = Service::default();
        for i in 0..500 {
            let done = job(&format!("job-{i}"), JobState::Done);
            service.hear(Heard::Signal(Signal::Job(done.into())), &mut Vec::new());
        }
        assert_eq!(service.jobs.len(), REMEMBERED);
    }
}
