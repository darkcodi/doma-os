//! The profile service, which reads, compares and installs, and the session, which opens the app.

use crate::app::Msg;
use doma_bus::types::{FileOptions, Job, JobState};
use doma_bus::{ProfileProxy, SessionProxy};
use doma_toolkit::{Cx, Sender};
use futures_util::StreamExt;
use std::sync::Arc;
use tokio::sync::Notify;
use zbus::Connection;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// What the file is. Ends with a `FileLook`.
    Look,
    /// Whether the same file is at this address.
    Compare(String),
    Install(FileOptions),
}

#[derive(Debug, Clone, PartialEq)]
pub enum End {
    Done(serde_json::Value),
    Cancelled,
    /// A sentence for the window.
    Failed(String),
}

pub trait Outside: 'static {
    /// Says how far it is with [`Msg::Goes`], and ends in [`Msg::Ended`]. Only one goes on at a time.
    fn start(&mut self, turn: u64, file: String, task: Task, cx: &mut Cx<Msg>);
    /// Stops the last one. It still ends in [`Msg::Ended`].
    fn stop(&mut self);
    /// Opens an app. Ends in [`Msg::Opened`].
    fn open(&mut self, id: String, token: String, cx: &mut Cx<Msg>);
}

/// This computer.
#[derive(Default)]
pub struct Here {
    /// Stops the last task, also if it hasn't got its job yet.
    stop: Arc<Notify>,
}

impl Outside for Here {
    fn start(&mut self, turn: u64, file: String, task: Task, cx: &mut Cx<Msg>) {
        self.stop = Arc::default();
        let stop = self.stop.clone();
        cx.listen(|sender| async move {
            let end = follow(turn, &file, &task, &stop, &sender).await;
            sender.send(Msg::Ended(
                turn,
                end.unwrap_or_else(|e| End::Failed(plain(e))),
            ));
        });
    }

    fn stop(&mut self) {
        self.stop.notify_one();
    }

    fn open(&mut self, id: String, token: String, cx: &mut Cx<Msg>) {
        cx.spawn(async move {
            let open = async {
                let bus = Connection::session().await?;
                let session = SessionProxy::new(&bus).await?;
                session.open(&id, &[], &token).await
            };
            Msg::Opened(open.await.map(drop).map_err(plain))
        });
    }
}

/// From the start of a job to its end.
async fn follow(
    turn: u64,
    file: &str,
    task: &Task,
    stop: &Notify,
    sender: &Sender<Msg>,
) -> zbus::Result<End> {
    let bus = Connection::session().await?;
    let profile = ProfileProxy::new(&bus).await?;
    // Before the job starts, so that nothing of it is missed.
    let mut changes = profile.receive_job_changed().await?;
    let id = match task {
        Task::Look => profile.look_at_download(file).await?,
        Task::Compare(address) => profile.check_download_address(file, address).await?,
        Task::Install(options) => {
            let options = serde_json::to_string(options).unwrap_or_default();
            profile.install_download(file, &options).await?
        }
    };
    let mut now = profile.job(&id).await?;
    loop {
        let job: Option<Job> = serde_json::from_str(&now).ok();
        if let Some(job) = job.filter(|job| job.id == id) {
            match job.state {
                JobState::Running | JobState::Waiting => {
                    sender.send(Msg::Goes(turn, job.text, job.percent));
                }
                JobState::Done => return Ok(End::Done(job.result.unwrap_or_default())),
                JobState::Cancelled => return Ok(End::Cancelled),
                JobState::Failed => return Ok(End::Failed(job.error.unwrap_or(job.text))),
            }
        }
        now = tokio::select! {
            next = changes.next() => {
                let gone = || zbus::Error::Failure("Doma's profile service has ended. Try it again.".into());
                next.ok_or_else(gone)?.args()?.job.clone()
            }
            () = stop.notified() => {
                if let Err(error) = profile.cancel(&id).await {
                    // It is over, or it can't be stopped any more.
                    tracing::info!("the job goes on: {error}");
                }
                profile.job(&id).await?
            }
        };
    }
}

fn plain(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(why), _) | zbus::Error::Failure(why) => why,
        error => {
            tracing::warn!("the service doesn't answer: {error}");
            "A part of Doma doesn't answer. Try it again in a moment.".into()
        }
    }
}
