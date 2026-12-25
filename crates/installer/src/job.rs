//! Goes along with everything that takes a while: a way to report, and a way to be stopped.

use crate::Step;
use crate::error::{Error, Result};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use std::process::{Child, ExitStatus};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How far something is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Progress {
    /// What is happening right now, such as `Checking the system`.
    pub text: String,
    /// 0 to 100, or `None` while nobody knows.
    pub percent: Option<u8>,
}

/// What a job says while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    Progress(Progress),
    /// The installation has arrived at this step.
    Step(Step),
    /// From now on, the disk isn't what it was. Said right before the first byte is written.
    DiskChanged,
}

/// A program that ignores being asked to stop is ended after this time.
const PATIENCE: Duration = Duration::from_secs(10);

/// One request. Clones belong to the same one, so another thread can stop it.
#[derive(Clone)]
pub struct Job {
    state: Arc<(Mutex<State>, Condvar)>,
    /// Stops Git, which runs in a crate of its own.
    pub(crate) git: doma_history::Cancel,
    report: Arc<dyn Fn(Report) + Send + Sync>,
}

#[derive(Default)]
struct State {
    stopped: bool,
    /// Process groups that are running. A number is only in here while the process hasn't been waited for, so it can't
    /// belong to somebody else by now.
    running: Vec<Pid>,
}

impl Job {
    pub fn new(report: impl Fn(Report) + Send + Sync + 'static) -> Job {
        Job {
            state: Arc::default(),
            git: doma_history::Cancel::new(),
            report: Arc::new(report),
        }
    }

    /// A job that nobody watches.
    pub fn quiet() -> Job {
        Job::new(|_| {})
    }

    /// Reports to the same place and can't be stopped any more, for the end of something that is as good as done.
    pub(crate) fn to_the_end(&self) -> Job {
        Job {
            state: Arc::default(),
            git: doma_history::Cancel::new(),
            report: self.report.clone(),
        }
    }

    /// Asks the job to stop, and every program it has started.
    pub fn stop(&self) {
        let running = {
            let mut state = self.state();
            state.stopped = true;
            for &group in &state.running {
                // It may just have ended. Then there is nothing to stop.
                let _ = kill_process_group(group, Signal::TERM);
            }
            !state.running.is_empty()
        };
        self.state.1.notify_all();
        self.git.cancel();
        if running {
            let job = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(PATIENCE);
                for &group in &job.state().running {
                    let _ = kill_process_group(group, Signal::KILL);
                }
            });
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.state().stopped
    }

    /// Between two pieces of work: ends here if the job was stopped.
    pub(crate) fn check(&self) -> Result<()> {
        if self.is_stopped() {
            Err(Error::cancelled())
        } else {
            Ok(())
        }
    }

    /// Waits before another attempt. Ends at once when the job is stopped.
    pub(crate) fn pause(&self, time: Duration) -> Result<()> {
        let waited = self
            .state
            .1
            .wait_timeout_while(self.state(), time, |state| !state.stopped);
        drop(waited.unwrap_or_else(PoisonError::into_inner));
        self.check()
    }

    pub(crate) fn say(&self, text: impl Into<String>) {
        self.at(text, None);
    }

    pub(crate) fn at(&self, text: impl Into<String>, percent: Option<u8>) {
        (self.report)(Report::Progress(Progress {
            text: text.into(),
            percent,
        }));
    }

    pub(crate) fn report(&self, report: Report) {
        (self.report)(report);
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `child` has to lead a process group of its own. Stops it at once if the job was stopped before.
    pub(crate) fn watch(&self, child: &Child) {
        let group = Pid::from_child(child);
        let mut state = self.state();
        state.running.push(group);
        if state.stopped {
            let _ = kill_process_group(group, Signal::TERM);
        }
    }

    /// Waits for a child that [`Job::watch`] has seen.
    pub(crate) fn wait(&self, child: &mut Child) -> std::io::Result<ExitStatus> {
        let pid = Pid::from_child(child);
        // Wait without collecting the process, so that its number stays taken until it is off the list.
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
        while let Err(rustix::io::Errno::INTR) = waitid(WaitId::Pid(pid), options) {}
        self.state().running.retain(|&p| p != pid);
        child.wait()
    }
}

/// Counts bytes and reports each new percent once.
pub(crate) struct Meter<'a> {
    job: &'a Job,
    text: String,
    done: u64,
    all: u64,
    last: Option<u8>,
}

impl<'a> Meter<'a> {
    pub fn new(job: &'a Job, all: u64) -> Meter<'a> {
        Meter {
            job,
            text: String::new(),
            done: 0,
            all,
            last: None,
        }
    }

    pub fn text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.last = Some(self.percent());
        self.job.at(&self.text, self.last);
    }

    /// `false` once the job was stopped.
    pub fn add(&mut self, bytes: u64) -> bool {
        self.done = self.done.saturating_add(bytes);
        let now = Some(self.percent());
        if now != self.last {
            self.last = now;
            self.job.at(&self.text, now);
        }
        !self.job.is_stopped()
    }

    fn percent(&self) -> u8 {
        match self.all {
            0 => 100,
            all => (u128::from(self.done.min(all)) * 100 / u128::from(all)) as u8,
        }
    }
}
