//! Runs what the model asks for, beside the window.
//!
//! Each request runs on a thread of its own, which ends with the answer. There are a handful at most, and none at rest.

use crate::engine::{Engine, Job, Secret};
use crate::model::{Answer, Ask, Do, News, Ticket};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;

type Send_ = Arc<dyn Fn(News) + Send + Sync>;
/// One request, from start to end.
pub type Work = Box<dyn FnOnce() + Send>;

pub struct Runner {
    engine: Arc<dyn Engine>,
    send: Send_,
    jobs: HashMap<Ticket, Job>,
    /// The one that puts Doma on the disk.
    installs: Option<Ticket>,
    /// 1 while it does.
    going_on: watch::Sender<usize>,
}

/// What a window has to do itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForWindow {
    /// Join a network by its ID, and answer with [`Answer::Joined`].
    Join(Ticket, String, Option<Secret>),
    /// Look for networks, and answer with [`Answer::Looked`].
    LookForNetworks(Ticket),
    /// Type with these keyboard layouts from now on. Answer with [`News::NotTyped`] if that doesn't work.
    Type(String),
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
            installs: None,
            going_on: watch::Sender::new(0),
        }
    }

    /// Whether Doma is being installed, so that the computer doesn't fall asleep meanwhile.
    pub fn going_on(&self) -> watch::Receiver<usize> {
        self.going_on.subscribe()
    }

    /// `run` starts a job beside the window, on a thread of its own.
    pub fn take(&mut self, work: Vec<Do>, run: &mut dyn FnMut(Work)) -> Vec<ForWindow> {
        let mut rest = Vec::new();
        for work in work {
            match work {
                Do::Ask(ticket, Ask::Join { network, password }) => {
                    rest.push(ForWindow::Join(ticket, network, password));
                }
                Do::Ask(ticket, Ask::LookForNetworks) => {
                    rest.push(ForWindow::LookForNetworks(ticket))
                }
                Do::Ask(ticket, ask) => self.start(ticket, ask, run),
                Do::Stop(ticket) => {
                    if let Some(job) = self.jobs.remove(&ticket) {
                        job.stop();
                    }
                }
                Do::Type(layouts) => rest.push(ForWindow::Type(layouts)),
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
            if self.installs == Some(*ticket) {
                self.installs = None;
                self.going_on.send_replace(0);
            }
        }
    }

    pub fn is_idle(&self) -> bool {
        self.jobs.is_empty()
    }

    fn start(&mut self, ticket: Ticket, ask: Ask, run: &mut dyn FnMut(Work)) {
        let report = self.send.clone();
        let job = Job::new(move |what| report(News::Report(ticket, what)));
        self.jobs.insert(ticket, job.clone());
        if matches!(ask, Ask::Install(_)) {
            self.installs = Some(ticket);
            self.going_on.send_replace(1);
        }
        let engine = self.engine.clone();
        // Sends `Lost` if the thread ends in any other way than with an answer.
        let ending = Ending {
            send: self.send.clone(),
            news: Some(News::Lost(ticket)),
        };
        run(Box::new(move || {
            let answer = perform(&*engine, ask, &job);
            ending.with(News::Answer(ticket, Box::new(answer)));
        }));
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
        Ask::OpenFiles(passphrase) => {
            Answer::FilesOpened(engine.open_files(passphrase.as_ref(), job))
        }
        Ask::RecoveryKey { wanted, key } => {
            Answer::RecoveryKey(engine.try_recovery_key(&wanted, &key, job))
        }
        Ask::Disks => Answer::Disks(engine.disks(job)),
        Ask::Plan { disk, encrypted } => Answer::Plan(engine.plan(&disk, encrypted, job)),
        Ask::Install(order) => Answer::Installed(engine.install(&order, job)),
        // Those go to the network and never come here: see `Runner::take`.
        Ask::Join { .. } => Answer::Joined(Ok(())),
        Ask::LookForNetworks => Answer::Looked(Ok(())),
        Ask::Restart => Answer::Restarting(engine.restart(job)),
    }
}
