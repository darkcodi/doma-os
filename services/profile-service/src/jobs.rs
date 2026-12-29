//! Slow work. A method starts a job and returns its ID at once, and everybody hears how it goes on.

use crate::error::{Failure, Result};
use crate::service::{News, Teller};
use doma_bus::types::{Job, JobState};
use serde_json::Value;
use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, watch};

/// The least time between two reports about progress. Changes of state are told at once.
const PAUSE: Duration = Duration::from_millis(250);

/// How many jobs that ended can still be asked for.
const REMEMBERED: usize = 100;

/// All jobs since the service started.
pub struct Jobs {
    list: Mutex<List>,
    tell: Teller,
    /// Something has ended, also what isn't a job, or can be stopped again.
    ended: Notify,
    /// Something has begun, also what isn't a job.
    began: Notify,
    /// How much goes on that nobody has to see.
    beside: AtomicUsize,
}

#[derive(Default)]
struct List {
    last: u64,
    /// The oldest first.
    jobs: VecDeque<Record>,
}

struct Record {
    job: Job,
    /// What it is about. Two of these at the same time would do the same.
    about: String,
    told: Option<Instant>,
    /// Somebody is going to tell the latest progress in a moment.
    due: bool,
    stop: Stop,
    /// Why it can't be cancelled, if it can't.
    keeps_going: Option<&'static str>,
    makes_room: bool,
}

fn ended(state: JobState) -> bool {
    matches!(
        state,
        JobState::Done | JobState::Failed | JobState::Cancelled
    )
}

/// Tells the work to end. Clones are about the same job.
#[derive(Clone)]
pub struct Stop {
    flag: Arc<watch::Sender<bool>>,
    /// For work on another thread that has a switch of its own.
    #[expect(clippy::type_complexity, reason = "it is only a list of things to do")]
    then: Arc<Mutex<Vec<Box<dyn FnOnce() + Send>>>>,
}

impl Default for Stop {
    fn default() -> Stop {
        Stop {
            flag: Arc::new(watch::Sender::new(false)),
            then: Arc::default(),
        }
    }
}

impl Stop {
    pub fn is_set(&self) -> bool {
        *self.flag.borrow()
    }

    /// Ends once the job is cancelled.
    pub async fn set(&self) {
        let mut flag = self.flag.subscribe();
        // The sender is right here, so it can't be gone.
        let _ = flag.wait_for(|set| *set).await;
    }

    /// Does this when the job is cancelled. At once, if it was already.
    pub fn then(&self, what: impl FnOnce() + Send + 'static) {
        let mut then = self.then.lock().unwrap_or_else(PoisonError::into_inner);
        if self.is_set() {
            drop(then);
            what();
        } else {
            then.push(Box::new(what));
        }
    }

    /// Tells the work to end, whether that is a good moment or not. For a job, [`Jobs::cancel`] looks at that first.
    pub fn stop(&self) {
        let then = {
            let mut then = self.then.lock().unwrap_or_else(PoisonError::into_inner);
            self.flag.send_replace(true);
            std::mem::take(&mut *then)
        };
        for what in then {
            what();
        }
    }
}

/// The work's own view of its job.
#[derive(Clone)]
pub struct Handle {
    pub id: String,
    pub stop: Stop,
    jobs: Arc<Jobs>,
}

impl Handle {
    /// For work that nobody asked for. Whatever it says, nobody hears it.
    pub fn nobodys(jobs: &Arc<Jobs>) -> Handle {
        Handle {
            id: String::new(),
            stop: Stop::default(),
            jobs: Arc::clone(jobs),
        }
    }

    /// What is going on right now, in plain words, and how far it is.
    pub fn say(&self, text: impl Into<String>, percent: Option<u8>) {
        self.change(|job| {
            job.state = JobState::Running;
            job.text = text.into();
            job.percent = percent.map(|percent| percent.min(100));
        });
    }

    /// It can't go on without the owner. `text` says what for, such as "Close Blender to go on".
    pub fn wait(&self, text: impl Into<String>) {
        self.change(|job| {
            job.state = JobState::Waiting;
            job.text = text.into();
            job.percent = None;
        });
    }

    /// Something that is known before the job ends, such as where a preview can be seen.
    pub fn so_far(&self, result: Value) {
        self.change(|job| job.result = Some(result));
    }

    /// From here on, cancelling is refused with this sentence. Ends with an error if it was cancelled before.
    pub fn keeps_going(&self, why: &'static str) -> Result<()> {
        let mut list = self.jobs.list();
        self.check()?;
        let record = list.jobs.iter_mut().find(|record| record.job.id == self.id);
        if let Some(record) = record {
            record.keeps_going = Some(why);
        }
        Ok(())
    }

    /// Nothing has happened after all.
    pub fn can_be_cancelled(&self) {
        let mut list = self.jobs.list();
        if let Some(record) = list.jobs.iter_mut().find(|record| record.job.id == self.id) {
            record.keeps_going = None;
        }
        drop(list);
        self.jobs.ended.notify_waiters();
    }

    /// Ends with an error if the job was cancelled.
    pub fn check(&self) -> Result<()> {
        match self.stop.is_set() {
            true => Err(Failure::cancelled()),
            false => Ok(()),
        }
    }

    /// Does this until it is done or the job is cancelled.
    pub async fn unless_cancelled<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        tokio::select! {
            done = work => done,
            () = self.stop.set() => Err(Failure::cancelled()),
        }
    }

    pub(super) fn change(&self, how: impl FnOnce(&mut Job)) {
        self.jobs.change(&self.id, how);
    }
}

/// Which job to start. See [`Jobs::start`].
pub struct Order {
    kind: &'static str,
    about: String,
    app: Option<String>,
    text: String,
    keeps_going: Option<&'static str>,
    makes_room: bool,
    then: Option<Box<dyn FnOnce() + Send>>,
}

impl Order {
    /// `kind` is one of those that [`Job::kind`] lists, and `text` what is on the screen at first.
    pub fn new(kind: &'static str, text: impl Into<String>) -> Order {
        Order {
            kind,
            about: String::new(),
            app: None,
            text: text.into(),
            keeps_going: None,
            makes_room: false,
            then: None,
        }
    }

    /// Asking for the same again while it runs joins the running job.
    pub fn about(mut self, what: impl Into<String>) -> Order {
        self.about = what.into();
        self
    }

    /// For the kind `apps`: the one that this is for.
    pub fn app(mut self, app: Option<String>) -> Order {
        self.app = app;
        self
    }

    /// Cancelling is refused with this sentence.
    pub fn keeps_going(mut self, why: &'static str) -> Order {
        self.keeps_going = Some(why);
        self
    }

    /// Nobody has asked for it, so nobody has to wait for it either. See [`Jobs::has_room`].
    pub fn makes_room(mut self) -> Order {
        self.makes_room = true;
        self
    }

    /// Does this once the job has ended, however it did. By then, it isn't running for anybody any more.
    pub fn then(mut self, what: impl FnOnce() + Send + 'static) -> Order {
        self.then = Some(Box::new(what));
        self
    }
}

impl Jobs {
    pub fn new(tell: Teller) -> Arc<Jobs> {
        Arc::new(Jobs {
            list: Mutex::default(),
            tell,
            ended: Notify::new(),
            began: Notify::new(),
            beside: AtomicUsize::new(0),
        })
    }

    fn list(&self) -> MutexGuard<'_, List> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts `work` on a task of its own, and returns the job's ID. What the work returns becomes the job's result.
    pub fn start<Work>(self: &Arc<Self>, order: Order, work: impl FnOnce(Handle) -> Work) -> String
    where
        Work: Future<Output = Result<Value>> + Send + 'static,
    {
        let stop = Stop::default();
        let id = {
            let mut list = self.list();
            if !order.about.is_empty()
                && let Some(same) = list.jobs.iter().find(|r| {
                    r.job.kind == order.kind && r.about == order.about && !ended(r.job.state)
                })
            {
                let id = same.job.id.clone();
                if order.kind == "keep" {
                    // An Explorer joining an existing move missed its progress. The helper
                    // won't repeat a waiting list until a process lets go.
                    drop(list);
                    self.tell_now(&id);
                }
                return id;
            }
            list.last += 1;
            let id = format!("job-{}", list.last);
            list.jobs.push_back(Record {
                job: Job {
                    id: id.clone(),
                    kind: order.kind.into(),
                    about: order.app,
                    state: JobState::Running,
                    text: order.text,
                    percent: None,
                    error: None,
                    code: None,
                    result: None,
                },
                about: order.about,
                told: None,
                due: false,
                stop: stop.clone(),
                keeps_going: order.keeps_going,
                makes_room: order.makes_room,
            });
            list.tidy();
            id
        };
        self.began.notify_waiters();
        self.tell_now(&id);
        let handle = Handle {
            id: id.clone(),
            stop,
            jobs: Arc::clone(self),
        };
        let work = tokio::spawn(work(handle));
        let (jobs, its_id, then) = (Arc::clone(self), id.clone(), order.then);
        tokio::spawn(async move {
            let result = work.await.unwrap_or_else(|error| {
                tracing::error!("A job broke: {error}");
                Err(Failure::failed(
                    "Something in Doma's profile service broke.",
                ))
            });
            jobs.end(&its_id, result);
            jobs.ended.notify_waiters();
            if let Some(then) = then {
                then();
            }
        });
        id
    }

    /// A job that has nothing to do. It is done already.
    pub fn done(self: &Arc<Self>, kind: &'static str, text: &str, result: Value) -> String {
        let id = {
            let mut list = self.list();
            list.last += 1;
            let id = format!("job-{}", list.last);
            list.jobs.push_back(Record {
                job: Job {
                    id: id.clone(),
                    kind: kind.into(),
                    about: None,
                    state: JobState::Done,
                    text: text.into(),
                    percent: Some(100),
                    error: None,
                    code: None,
                    result: Some(result),
                },
                about: String::new(),
                told: None,
                due: false,
                stop: Stop::default(),
                keeps_going: None,
                makes_room: false,
            });
            list.tidy();
            id
        };
        self.tell_now(&id);
        id
    }

    pub fn get(&self, id: &str) -> Result<Job> {
        let list = self.list();
        let found = list.jobs.iter().find(|record| record.job.id == id);
        found
            .map(|record| record.job.clone())
            .ok_or_else(|| Failure::not_found(format!("There is no job \"{id}\".")))
    }

    /// Stops a job. One that has ended already stays as it is.
    pub fn cancel(&self, id: &str) -> Result<()> {
        let stop = {
            let list = self.list();
            let found = list.jobs.iter().find(|record| record.job.id == id);
            let record =
                found.ok_or_else(|| Failure::not_found(format!("There is no job \"{id}\".")))?;
            if ended(record.job.state) {
                return Ok(());
            }
            if let Some(why) = record.keeps_going {
                return Err(Failure::refused(why));
            }
            record.stop.clone()
        };
        stop.stop();
        Ok(())
    }

    /// Whether a job of this kind is going on.
    pub fn is_running(&self, kind: &str) -> bool {
        let list = self.list();
        list.jobs
            .iter()
            .any(|record| record.job.kind == kind && !ended(record.job.state))
    }

    /// Whether another job of this kind can start. One that nobody has asked for is stopped first, as soon as that is possible.
    pub async fn has_room(&self, kind: &str) -> bool {
        let in_the_way = {
            let list = self.list();
            let mut jobs = list.jobs.iter();
            let found =
                jobs.find(|one| one.job.kind == kind && one.makes_room && !ended(one.job.state));
            found.map(|record| record.job.id.clone())
        };
        if let Some(id) = in_the_way {
            self.until(|jobs| jobs.cancel(&id).is_ok()).await;
            self.until(|jobs| !jobs.goes_on(&id)).await;
        }
        !self.is_running(kind)
    }

    /// Whether this job hasn't ended yet.
    pub fn goes_on(&self, id: &str) -> bool {
        let list = self.list();
        let found = list.jobs.iter().find(|record| record.job.id == id);
        found.is_some_and(|record| !ended(record.job.state))
    }

    /// Whether a job of any of these kinds is going on, or any job at all if none is named.
    pub fn is_any_running(&self, kinds: &[&str]) -> bool {
        self.list().jobs.iter().any(|record| {
            !ended(record.job.state) && (kinds.is_empty() || kinds.contains(&&*record.job.kind))
        })
    }

    /// Whether a job of any of these kinds is going on that can't be stopped any more, because it has begun to change things.
    pub fn is_any_halfway(&self, kinds: &[&str]) -> bool {
        self.list().jobs.iter().any(|record| {
            !ended(record.job.state)
                && record.keeps_going.is_some()
                && kinds.contains(&&*record.job.kind)
        })
    }

    /// For work without a job, because nobody waits for it or has to see it. It counts as long as this is held.
    pub fn beside(self: &Arc<Self>) -> Beside {
        self.beside.fetch_add(1, Ordering::SeqCst);
        self.began.notify_waiters();
        Beside(Arc::clone(self))
    }

    /// Does something only as long as nothing else goes on: no job, and nothing [beside](Jobs::beside) them. `None` if there
    /// was something, or if something has begun meanwhile. Then the work was dropped.
    pub async fn unless_busy<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let began = self.began.notified();
        let mut began = std::pin::pin!(began);
        began.as_mut().enable();
        if self.beside.load(Ordering::SeqCst) > 0 || self.is_any_running(&[]) {
            return None;
        }
        tokio::select! {
            biased;
            () = began => None,
            done = work => Some(done),
        }
    }

    /// Does something after everything that goes on now, and only as long as nothing else begins. `None` if something has. Then
    /// the work was dropped. It counts as something [beside](Jobs::beside) the jobs.
    pub async fn at_the_end<T>(self: &Arc<Self>, work: impl Future<Output = T>) -> Option<T> {
        loop {
            let ended = self.ended.notified();
            let mut ended = std::pin::pin!(ended);
            ended.as_mut().enable();
            if self.beside.load(Ordering::SeqCst) == 0 && !self.is_any_running(&[]) {
                break;
            }
            ended.await;
        }
        let _beside = self.beside();
        let began = self.began.notified();
        let mut began = std::pin::pin!(began);
        began.as_mut().enable();
        if self.is_any_running(&[]) {
            return None;
        }
        tokio::select! {
            biased;
            () = began => None,
            done = work => Some(done),
        }
    }

    /// The ID of a job of this kind that is going on.
    pub fn running(&self, kind: &str) -> Option<String> {
        let list = self.list();
        let mut jobs = list.jobs.iter();
        let found = jobs.find(|record| record.job.kind == kind && !ended(record.job.state));
        found.map(|record| record.job.id.clone())
    }

    /// Waits until no job of these kinds is going on, or none at all if none is named.
    pub async fn over(&self, kinds: &[&str]) {
        self.until(|jobs| !jobs.is_any_running(kinds)).await;
    }

    /// Waits until this is true. Jobs that end make it true, or those that can be stopped again.
    pub async fn until(&self, is_it: impl Fn(&Jobs) -> bool) {
        loop {
            let ended = self.ended.notified();
            let mut ended = std::pin::pin!(ended);
            // From here on it hears of every end, also of one before the first wait.
            ended.as_mut().enable();
            if is_it(self) {
                return;
            }
            ended.await;
        }
    }

    fn end(&self, id: &str, result: Result<Value>) {
        self.change(id, |job| match result {
            Ok(result) => {
                job.state = JobState::Done;
                job.percent = Some(100);
                job.result = Some(result).filter(|result| !result.is_null());
            }
            Err(failure) if failure.is_cancelled() => {
                job.state = JobState::Cancelled;
                job.percent = None;
                job.result = None;
            }
            Err(failure) => {
                job.state = JobState::Failed;
                job.percent = None;
                job.result = None;
                job.code = Some(failure.code.into_owned());
                job.error = Some(failure.text);
            }
        });
    }

    fn change(&self, id: &str, how: impl FnOnce(&mut Job)) {
        enum Tell {
            Now(Box<Job>),
            In(Duration),
            Not,
        }
        let tell = {
            let mut list = self.list();
            let Some(record) = list.jobs.iter_mut().find(|record| record.job.id == id) else {
                return;
            };
            if ended(record.job.state) {
                return;
            }
            let before = record.job.clone();
            how(&mut record.job);
            let since = record.told.map(|told| told.elapsed());
            if record.job == before {
                Tell::Not
            } else if record.job.state != before.state || since.is_none_or(|since| since >= PAUSE) {
                record.told = Some(Instant::now());
                Tell::Now(Box::new(record.job.clone()))
            } else if record.due {
                Tell::Not
            } else {
                record.due = true;
                Tell::In(PAUSE.saturating_sub(since.unwrap_or_default()))
            }
        };
        match tell {
            Tell::Now(job) => self.tell.send(News::Job(job)),
            Tell::In(pause) => self.tell.send(News::JobLater(id.to_owned(), pause)),
            Tell::Not => {}
        }
    }

    /// Tells how a job is, as of now.
    fn tell_now(&self, id: &str) {
        let job = {
            let mut list = self.list();
            let Some(record) = list.jobs.iter_mut().find(|record| record.job.id == id) else {
                return;
            };
            record.told = Some(Instant::now());
            record.due = false;
            record.job.clone()
        };
        self.tell.send(News::Job(Box::new(job)));
    }

    /// The pause that [`News::JobLater`] asked for is over. Says nothing if the job has ended meanwhile, because its
    /// end was told already.
    pub(crate) fn later(&self, id: &str) {
        let still = {
            let mut list = self.list();
            let record = list.jobs.iter_mut().find(|record| record.job.id == id);
            record.is_some_and(|record| std::mem::take(&mut record.due) && !ended(record.job.state))
        };
        if still {
            self.tell_now(id);
        }
    }
}

/// Something goes on that isn't a job.
pub struct Beside(Arc<Jobs>);

impl Drop for Beside {
    fn drop(&mut self) {
        self.0.beside.fetch_sub(1, Ordering::SeqCst);
        self.0.ended.notify_waiters();
    }
}

impl List {
    /// Forgets the oldest jobs that have ended.
    fn tidy(&mut self) {
        let mut many = self
            .jobs
            .iter()
            .filter(|record| ended(record.job.state))
            .count();
        self.jobs.retain(|record| {
            let goes = many > REMEMBERED && ended(record.job.state);
            many -= usize::from(goes);
            !goes
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::sync::mpsc::UnboundedReceiver;

    fn jobs() -> (Arc<Jobs>, UnboundedReceiver<News>) {
        let (tell, news) = Teller::new();
        (Jobs::new(tell), news)
    }

    /// The next thing that is said about a job.
    async fn next(jobs: &Jobs, news: &mut UnboundedReceiver<News>) -> Job {
        loop {
            match news.recv().await {
                Some(News::Job(job)) => return *job,
                Some(News::JobLater(id, _)) => jobs.later(&id),
                _ => panic!("no job"),
            }
        }
    }

    #[tokio::test]
    async fn a_job_says_how_it_ended() {
        let (jobs, mut news) = jobs();
        let id = jobs.start(Order::new("push", "Pushing"), |_| async {
            Ok(json!({"versions": 2}))
        });
        assert_eq!(id, "job-1");
        let first = next(&jobs, &mut news).await;
        assert_eq!(
            (first.state, first.text.as_str()),
            (JobState::Running, "Pushing")
        );
        let last = next(&jobs, &mut news).await;
        assert_eq!((last.state, last.percent), (JobState::Done, Some(100)));
        assert_eq!(last.result, Some(json!({"versions": 2})));
        assert_eq!(jobs.get("job-1").unwrap(), last);
        assert!(jobs.get("job-2").is_err());
        // Nothing happens to one that has ended.
        jobs.cancel("job-1").unwrap();
        assert_eq!(jobs.get("job-1").unwrap(), last);
    }

    #[tokio::test]
    async fn a_failure_has_its_code_and_sentence() {
        let (jobs, mut news) = jobs();
        jobs.start(Order::new("push", "Pushing"), |_| async {
            Err(Failure::new("needs-changes", "Get changes first."))
        });
        next(&jobs, &mut news).await;
        let last = next(&jobs, &mut news).await;
        assert_eq!(last.state, JobState::Failed);
        assert_eq!(last.code.as_deref(), Some("needs-changes"));
        assert_eq!(last.error.as_deref(), Some("Get changes first."));
    }

    #[tokio::test]
    async fn cancelling_reaches_the_work() {
        let (jobs, mut news) = jobs();
        let (heard, hears) = std::sync::mpsc::channel();
        let id = jobs.start(Order::new("look", "Looking"), move |job| async move {
            job.stop.then(move || heard.send(()).unwrap());
            job.unless_cancelled(std::future::pending::<Result<Value>>())
                .await
        });
        next(&jobs, &mut news).await;
        tokio::task::yield_now().await;
        jobs.cancel(&id).unwrap();
        assert_eq!(next(&jobs, &mut news).await.state, JobState::Cancelled);
        hears.recv().unwrap();
        assert!(jobs.cancel("job-9").is_err());
    }

    #[tokio::test]
    async fn some_jobs_go_on_whatever_happens() {
        let (jobs, _news) = jobs();
        let order = Order::new("keep", "Keeping").keeps_going("It can't be stopped halfway.");
        let id = jobs.start(order, |_| std::future::pending());
        assert_eq!(
            jobs.cancel(&id),
            Err(Failure::refused("It can't be stopped halfway."))
        );
    }

    #[tokio::test]
    async fn somebody_waits_until_a_job_changes_nothing_any_more() {
        let (jobs, _news) = jobs();
        let (go, went) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let (goes, tells) = (Arc::clone(&go), Arc::clone(&went));
        jobs.start(Order::new("visit", ""), |job| async move {
            goes.notified().await;
            job.keeps_going("It is halfway there.")?;
            tells.notify_one();
            goes.notified().await;
            job.can_be_cancelled();
            std::future::pending().await
        });
        assert!(jobs.is_running("visit") && !jobs.is_any_halfway(&["visit"]));
        go.notify_one();
        went.notified().await;
        assert!(jobs.is_any_halfway(&["push", "visit"]) && !jobs.is_any_halfway(&["push"]));
        let over = jobs.until(|jobs| !jobs.is_any_halfway(&["visit"]));
        let both = async { tokio::join!(over, async { go.notify_one() }) };
        tokio::time::timeout(Duration::from_secs(20), both)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn what_nobody_has_asked_for_makes_room() {
        let (jobs, _news) = jobs();
        assert!(jobs.has_room("visit").await);
        let halfway = Arc::new(Notify::new());
        let goes_on = Arc::clone(&halfway);
        let order = Order::new("visit", "").keeps_going("It is halfway there.");
        let id = jobs.start(order.makes_room(), |job| async move {
            goes_on.notified().await;
            job.can_be_cancelled();
            job.unless_cancelled(std::future::pending()).await
        });
        let both = async { tokio::join!(jobs.has_room("visit"), async { halfway.notify_one() }) };
        let done = tokio::time::timeout(Duration::from_secs(20), both).await;
        assert!(done.unwrap().0);
        assert_eq!(jobs.get(&id).unwrap().state, JobState::Cancelled);
        // What the owner has asked for stays.
        let id = jobs.start(Order::new("visit", ""), |_| std::future::pending());
        assert!(!jobs.has_room("visit").await && jobs.goes_on(&id));
    }

    #[tokio::test]
    async fn the_same_twice_is_one_job() {
        let (jobs, _news) = jobs();
        let start = |about: &str| {
            jobs.start(Order::new("keep", "").about(about), |_| {
                std::future::pending()
            })
        };
        assert_eq!(start("~/Sample"), start("~/Sample"));
        assert_ne!(start("~/Sample"), start("~/Other"));
        assert!(jobs.is_running("keep"));
        assert!(!jobs.is_running("build"));
    }

    #[tokio::test]
    async fn some_work_waits_until_nothing_goes_on() {
        let (jobs, _news) = jobs();
        assert_eq!(jobs.unless_busy(async { 1 }).await, Some(1));
        let beside = jobs.beside();
        assert_eq!(jobs.unless_busy(async { 1 }).await, None);
        drop(beside);
        // It is dropped as soon as something begins.
        let work = jobs.unless_busy(std::future::pending::<()>());
        let start = async {
            tokio::task::yield_now().await;
            jobs.start(Order::new("keep", ""), |_| std::future::pending())
        };
        let done =
            tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(work, start) });
        assert_eq!(done.await.unwrap().0, None);
        assert!(jobs.is_any_running(&["push", "keep"]) && !jobs.is_any_running(&["push"]));
    }

    #[tokio::test]
    async fn some_work_comes_after_everything_else() {
        let (jobs, _news) = jobs();
        let (first, second) = (Arc::new(Notify::new()), jobs.beside());
        let goes_on = Arc::clone(&first);
        jobs.start(Order::new("keep", ""), |_| async move {
            goes_on.notified().await;
            Ok(Value::Null)
        });
        let work = jobs.at_the_end(async { jobs.unless_busy(async {}).await });
        let others = async {
            tokio::task::yield_now().await;
            drop(second);
            tokio::task::yield_now().await;
            first.notify_one();
        };
        let both = async { tokio::join!(work, others) };
        let done = tokio::time::timeout(Duration::from_secs(20), both).await;
        // Nobody clears away what it has just made.
        assert_eq!(done.unwrap().0, Some(None));
        let work = jobs.at_the_end(std::future::pending::<()>());
        let start = async {
            tokio::task::yield_now().await;
            jobs.start(Order::new("keep", ""), |_| std::future::pending())
        };
        let both = async { tokio::join!(work, start) };
        let done = tokio::time::timeout(Duration::from_secs(20), both).await;
        assert_eq!(done.unwrap().0, None);
    }

    #[tokio::test]
    async fn progress_comes_in_portions_and_the_last_word_always() {
        let (jobs, mut news) = jobs();
        jobs.start(Order::new("build", "Building"), |job| async move {
            for percent in 0..=100 {
                job.say("Building Blender", Some(percent));
            }
            Ok(Value::Null)
        });
        let mut said = Vec::new();
        loop {
            let job = next(&jobs, &mut news).await;
            said.push(job.clone());
            if job.state == JobState::Done {
                break;
            }
        }
        assert!(said.len() <= 4, "{said:?}");
        assert_eq!(said.last().unwrap().result, None);
    }

    #[tokio::test]
    async fn old_jobs_are_forgotten_and_running_ones_never() {
        let (jobs, _news) = jobs();
        let running = jobs.start(Order::new("keep", ""), |_| std::future::pending());
        for _ in 0..150 {
            jobs.done("keep", "", Value::Null);
        }
        assert!(jobs.get(&running).is_ok());
        assert!(jobs.get("job-2").is_err());
        assert!(jobs.get("job-151").is_ok());
    }
}
