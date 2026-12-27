//! Talks to the profile service, the only program that writes a profile.

use super::words;
use crate::error::{Error, Result, from_bus};
use crate::output::note;
use doma_bus::types::{
    Answer, Applied, Folder, Incoming, Job, JobState, Opened, Pending, PendingState, ShareRequest,
    ShareReview, Status, Version, Visit,
};
use doma_bus::{PROFILE, ProfileProxy};
use doma_profile::{Change, Setup};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::fs::File;
use std::io::{Seek, Write};
use std::os::fd::AsFd;
use zbus::proxy::OwnerChangedStream;

pub struct Service {
    proxy: ProfileProxy<'static>,
    /// Others are on the same bus, and the service can end while this command goes on.
    on_a_bus: bool,
}

fn read<T: DeserializeOwned>(answer: zbus::Result<String>) -> Result<T> {
    let text = answer.map_err(|e| from_bus(&e))?;
    serde_json::from_str(&text).map_err(|e| {
        Error::failed(format!(
            "The profile service answered something that this command can't read: {e}. Use both from the same Doma build."
        ))
    })
}

impl Service {
    /// `None` if this session has no profile service: in CI, for example, or on a computer without Doma.
    pub async fn find() -> Result<Option<Service>> {
        // No bus at all.
        let Ok(connection) = zbus::Connection::session().await else {
            return Ok(None);
        };
        let bus = zbus::fdo::DBusProxy::new(&connection)
            .await
            .map_err(|e| from_bus(&e))?;
        // It runs, or the bus can start it.
        let named = |names: Vec<zbus::names::OwnedBusName>| {
            names.iter().any(|name| name.as_str() == PROFILE.bus)
        };
        let running = bus.list_names().await.map(named).unwrap_or_default();
        let there = running
            || bus
                .list_activatable_names()
                .await
                .map(named)
                .unwrap_or_default();
        if !there {
            return Ok(None);
        }
        Ok(Some(Service::at(&connection, true).await?))
    }

    /// The service at the other end of a line.
    pub async fn at(connection: &zbus::Connection, on_a_bus: bool) -> Result<Service> {
        let proxy = ProfileProxy::new(connection).await;
        let proxy = proxy.map_err(|e| from_bus(&e))?;
        Ok(Service { proxy, on_a_bus })
    }

    pub async fn setup(&self) -> Result<Setup> {
        read(self.proxy.setup().await)
    }

    pub async fn create(&self, name: &str, computer: &str) -> Result<()> {
        let done = self.proxy.create(name, computer).await;
        done.map_err(|e| from_bus(&e))
    }

    pub async fn status(&self) -> Result<Status> {
        read(self.proxy.status().await)
    }

    pub async fn apply(&self, changes: &[Change]) -> Result<Applied> {
        let changes = serde_json::to_string(changes).map_err(|e| Error::failed(e.to_string()))?;
        read(self.proxy.apply(&changes).await)
    }

    pub async fn folder(&self, path: &str) -> Result<Folder> {
        read(self.proxy.folder(path).await)
    }

    pub async fn stop_keeping(&self, path: &str) -> Result<()> {
        let done = self.proxy.stop_keeping(path).await;
        done.map_err(|e| from_bus(&e))
    }

    pub async fn diff(&self, changes: &[String]) -> Result<String> {
        let changes: Vec<&str> = changes.iter().map(String::as_str).collect();
        self.proxy.diff(&changes).await.map_err(|e| from_bus(&e))
    }

    pub async fn commit(&self, message: &str, changes: &[String]) -> Result<String> {
        let changes: Vec<&str> = changes.iter().map(String::as_str).collect();
        let done = self.proxy.commit(message, &changes).await;
        done.map_err(|e| from_bus(&e))
    }

    pub async fn incoming(&self) -> Result<Incoming> {
        read(self.proxy.incoming().await)
    }

    pub async fn versions(&self, limit: u32) -> Result<Vec<Version>> {
        read(self.proxy.versions(limit).await)
    }

    pub async fn compare(&self, version: &str) -> Result<Visit> {
        read(self.proxy.compare(version).await)
    }

    pub async fn keep_version(&self) -> Result<String> {
        self.proxy.keep_version().await.map_err(|e| from_bus(&e))
    }

    pub async fn open(&self, source: &str, computer: &str, build: Option<&str>) -> Result<Opened> {
        read(match build {
            Some(build) => self.proxy.open_on(source, computer, build).await,
            None => self.proxy.open(source, computer).await,
        })
    }

    /// The same profile, with the answer to whether its build really is an official release.
    pub async fn check_build(&self, snapshot: &str) -> Result<Opened> {
        read(self.proxy.check_build(snapshot).await)
    }

    pub async fn save_as(&self, snapshot: &str, folder: &str) -> Result<()> {
        let done = self.proxy.save_as(snapshot, folder).await;
        done.map_err(|e| from_bus(&e))
    }

    pub async fn review_share(
        &self,
        request: &ShareRequest,
        passphrase: Option<&str>,
    ) -> Result<ShareReview> {
        let request = serde_json::to_string(request).map_err(|e| Error::failed(e.to_string()))?;
        let words = passphrase.map(hidden).transpose()?;
        let words = words
            .iter()
            .map(|file| zbus::Fd::from(file.as_fd()))
            .collect();
        read(self.proxy.review_share(&request, words).await)
    }

    /// Who has the name of the service, whenever that changes. `None` without a bus.
    async fn owners(&self) -> Result<Option<OwnerChangedStream<'_>>> {
        if !self.on_a_bus {
            return Ok(None);
        }
        let owners = self.proxy.inner().receive_owner_changed().await;
        owners.map(Some).map_err(|e| from_bus(&e))
    }

    /// Waits until no app of the set is on its way any more, and returns how things are then. One that nobody works on
    /// doesn't come.
    pub async fn when_apps_are_there(&self) -> Result<Status> {
        let news = self.proxy.receive_status_changed().await;
        let mut news = news.map_err(|e| from_bus(&e))?;
        let mut owners = self.owners().await?;
        let mut said = Vec::new();
        loop {
            let status = self.status().await?;
            let coming = status.pending.iter().filter(|pending| {
                pending.app_of_the_set().is_some() && pending.state == PendingState::Building
            });
            let coming: Vec<String> = coming.map(words::pending).collect();
            // A service in this very program gets nothing.
            if coming.is_empty() || !self.on_a_bus {
                return Ok(status);
            }
            if coming != said {
                note(&coming.join("\n"));
                said = coming;
            }
            tokio::select! {
                Some(_) = news.next() => {}
                () = until_it_ends(&mut owners) => return Err(gone()),
            }
        }
    }

    /// Starts a job and waits for its end. What it says on the way goes to stderr.
    pub async fn run(&self, start: Start<'_>, wait: bool) -> Result<Job> {
        // First the ears, then the question. A job can be over before its number is here.
        let mut moves = self
            .proxy
            .receive_job_changed()
            .await
            .map_err(|e| from_bus(&e))?;
        let mut owners = self.owners().await?;
        let id = self.start(start).await.map_err(|e| from_bus(&e))?;
        let mut job: Job = read(self.proxy.job(&id).await)?;
        // A job in this very program would end with it.
        if !wait && self.on_a_bus {
            return Ok(job);
        }
        let mut said = String::new();
        loop {
            let percent = job.percent.map(|p| format!(" ({p} %)")).unwrap_or_default();
            let over = !matches!(job.state, JobState::Running | JobState::Waiting);
            if over {
                return ended(job);
            }
            let text = format!("{}{percent}", job.text);
            if text != said && !job.text.is_empty() {
                note(&text);
                said = text;
            }
            tokio::select! {
                moved = moves.next() => {
                    let Some(moved) = moved else { return Err(gone()) };
                    let news = moved.args().ok().and_then(|args| serde_json::from_str::<Job>(&args.job).ok());
                    if let Some(news) = news.filter(|news| news.id == id) {
                        job = news;
                    }
                }
                // It ended in the middle of the job. A new one knows nothing about it.
                () = until_it_ends(&mut owners) => return Err(gone()),
            }
        }
    }

    async fn start(&self, start: Start<'_>) -> zbus::Result<String> {
        let proxy = &self.proxy;
        match start {
            Start::Keep(folder) => proxy.keep(folder).await,
            Start::Push => proxy.push().await,
            Start::Look => proxy.look().await,
            Start::GetChanges(answers) => {
                proxy
                    .get_changes(&serde_json::to_string(answers).unwrap_or_default())
                    .await
            }
            Start::Build => proxy.build().await,
            Start::Activate(snapshot) => proxy.activate(snapshot).await,
            Start::Visit(version) => proxy.visit(version).await,
            Start::EndVisit => proxy.end_visit().await,
            Start::Try(snapshot) => proxy.try_desktop(snapshot).await,
            Start::Use(snapshot, computers) => {
                let computers: Vec<&str> = computers.iter().map(String::as_str).collect();
                proxy.use_here(snapshot, &computers).await
            }
            Start::Share(review) => proxy.share(review).await,
        }
    }
}

async fn until_it_ends(owners: &mut Option<OwnerChangedStream<'_>>) {
    let Some(owners) = owners else {
        return std::future::pending().await;
    };
    while let Some(Some(_)) = owners.next().await {}
}

/// The apps of the set that couldn't be had, each with the reason.
pub fn not_there(status: &Status) -> Option<Error> {
    let failed = status.pending.iter().filter(|pending: &&Pending| {
        pending.app_of_the_set().is_some() && pending.state == PendingState::Failed
    });
    let failed: Vec<String> = failed.map(words::pending).collect();
    (!failed.is_empty()).then(|| Error::new("build-failed", failed.join("\n")))
}

/// Everything that takes a while.
#[derive(Debug, Clone, Copy)]
pub enum Start<'a> {
    Keep(&'a str),
    Push,
    Look,
    GetChanges(&'a [Answer]),
    Build,
    Activate(&'a str),
    Visit(&'a str),
    EndVisit,
    Try(&'a str),
    Use(&'a str, &'a [String]),
    Share(&'a str),
}

/// The last word about a job: itself, or why it failed.
pub fn ended(job: Job) -> Result<Job> {
    let code = match job.state {
        JobState::Failed => job.code.as_deref().unwrap_or("failed"),
        JobState::Cancelled => "cancelled",
        _ => return Ok(job),
    };
    let message = match (&job.error, job.state) {
        (Some(error), _) => error.clone(),
        (None, JobState::Cancelled) => "It was cancelled.".into(),
        (None, _) => job.text.clone(),
    };
    Err(Error::new(code, message).with("job", &job))
}

fn gone() -> Error {
    Error::new(
        "unavailable",
        "Doma's profile service ended in the middle of this. Look at \"doma profile status\", and try again.",
    )
}

/// A file that has no name anywhere and is never on a disk.
fn hidden(words: &str) -> Result<File> {
    let failed =
        |e: std::io::Error| Error::failed(format!("The passphrase can't be handed over: {e}."));
    let file = rustix::fs::memfd_create("doma-passphrase", rustix::fs::MemfdFlags::CLOEXEC);
    let mut file = File::from(file.map_err(|e| failed(e.into()))?);
    file.write_all(words.as_bytes()).map_err(failed)?;
    file.rewind().map_err(failed)?;
    Ok(file)
}
