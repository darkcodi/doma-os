//! Runs what the model asks for, beside the window.
//!
//! Each request gets a thread of its own, which ends with the answer. There are a handful at most, and none at rest.

use crate::engine::{Engine, Job};
use crate::model::{Answer, Ask, Do, News, Ticket};
use std::collections::HashMap;
use std::sync::Arc;

type Send_ = Arc<dyn Fn(News) + Send + Sync>;

pub struct Runner {
    engine: Arc<dyn Engine>,
    send: Send_,
    jobs: HashMap<Ticket, Job>,
}

/// What a window has to do itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForWindow {
    Copy(String),
    Close,
}

impl Runner {
    /// `send` is called from other threads, with everything that comes back.
    pub fn new(engine: Arc<dyn Engine>, send: impl Fn(News) + Send + Sync + 'static) -> Runner {
        Runner {
            engine,
            send: Arc::new(send),
            jobs: HashMap::new(),
        }
    }

    pub fn take(&mut self, work: Vec<Do>) -> Vec<ForWindow> {
        let mut rest = Vec::new();
        for work in work {
            match work {
                Do::Ask(ticket, ask) => self.start(ticket, ask),
                Do::Stop(ticket) => {
                    if let Some(job) = self.jobs.remove(&ticket) {
                        job.stop();
                    }
                }
                Do::Copy(text) => rest.push(ForWindow::Copy(text)),
                Do::Close => rest.push(ForWindow::Close),
            }
        }
        rest
    }

    /// Call it with everything that `send` delivered, so that finished jobs are forgotten.
    pub fn heard(&mut self, news: &News) {
        if let News::Answer(ticket, _) | News::Lost(ticket) = news {
            self.jobs.remove(ticket);
        }
    }

    pub fn is_idle(&self) -> bool {
        self.jobs.is_empty()
    }

    fn start(&mut self, ticket: Ticket, ask: Ask) {
        let report = self.send.clone();
        let job = Job::new(move |what| report(News::Report(ticket, what)));
        self.jobs.insert(ticket, job.clone());
        let engine = self.engine.clone();
        // Sends `Lost` if the thread ends in any other way than with an answer.
        let ending = Ending {
            send: self.send.clone(),
            news: Some(News::Lost(ticket)),
        };
        let started = std::thread::Builder::new()
            .name("installer job".into())
            .spawn(move || {
                let answer = perform(&*engine, ask, &job);
                ending.with(News::Answer(ticket, Box::new(answer)));
            });
        if started.is_err() {
            // The closure is gone, and `ending` has spoken for it.
            self.jobs.remove(&ticket);
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.jobs.values().for_each(Job::stop);
    }
}

struct Ending {
    send: Send_,
    news: Option<News>,
}

impl Ending {
    fn with(mut self, news: News) {
        self.news = Some(news);
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        if let Some(news) = self.news.take() {
            (self.send)(news);
        }
    }
}

fn perform(engine: &dyn Engine, ask: Ask, job: &Job) -> Answer {
    match ask {
        Ask::Hardware => Answer::Hardware(engine.check_hardware(job)),
        Ask::Drive => Answer::Drive(engine.read_drive(job)),
        Ask::GitKey => Answer::GitKey(engine.git_key(job)),
        Ask::Versions { address } => Answer::Versions(engine.versions(&address, job)),
        Ask::Offer { address, version } => {
            Answer::Offer(engine.read_version(&address, &version, job))
        }
        Ask::Verify(wanted) => Answer::Verified(engine.verify(&wanted, job)),
        Ask::OpenFiles(passphrase) => Answer::FilesOpened(engine.open_files(&passphrase, job)),
        Ask::RecoveryKey { wanted, key } => {
            Answer::RecoveryKey(engine.try_recovery_key(&wanted, &key, job))
        }
        Ask::Disks => Answer::Disks(engine.disks(job)),
        Ask::Plan { disk, encrypted } => Answer::Plan(engine.plan(&disk, encrypted, job)),
        Ask::Install(order) => Answer::Installed(engine.install(&order, job)),
        Ask::Join { network, password } => Answer::Joined(engine.join(&network, &password, job)),
        Ask::LookForNetworks => Answer::Looked(engine.look_for_networks(job)),
        Ask::Restart => Answer::Restarting(engine.restart(job)),
    }
}
