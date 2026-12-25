//! The stand-in as a real service on a private bus, for tests of [`crate::service`] and for looking at the apps.
//!
//! It never starts on the owner's bus: see [`serve`].

use super::Fake;
use crate::ask::{Answer, Ask, Code, Failure, Passphrase, Reply};
use doma_bus::{Error, types::Job};
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::object_server::SignalEmitter;

/// What a test holds in its hands while the service runs.
#[derive(Clone, Default)]
pub struct Shared {
    fake: Arc<Mutex<Fake>>,
}

impl Shared {
    pub fn new(fake: Fake) -> Shared {
        Shared {
            fake: Arc::new(Mutex::new(fake)),
        }
    }
    pub fn fake(&self) -> MutexGuard<'_, Fake> {
        self.fake.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ask(&self, ask: Ask) -> Result<Answer, Error> {
        let reply: Reply = self.fake().answer(&ask);
        reply.map_err(|Failure { code, text }| match code {
            Code::NotFound => Error::NotFound(text),
            Code::Refused => Error::Refused(text),
            Code::Busy => Error::Busy(text),
            Code::Changed => Error::Changed(text),
            Code::Unavailable => Error::Unavailable(text),
            Code::Unknown | Code::Failed => Error::Failed(text),
        })
    }

    /// The answer as it travels.
    fn text(&self, ask: Ask) -> Result<String, Error> {
        let text =
            |value: serde_json::Result<String>| value.map_err(|e| Error::Failed(e.to_string()));
        match self.ask(ask)? {
            Answer::Setup(v) => text(serde_json::to_string(&v)),
            Answer::Status(v) => text(serde_json::to_string(&v)),
            Answer::Sources(v) => text(serde_json::to_string(&v)),
            Answer::Applied(v) => text(serde_json::to_string(&v)),
            Answer::Opened(v) => text(serde_json::to_string(&v)),
            Answer::Files(v) => text(serde_json::to_string(&v)),
            Answer::Review(v) => text(serde_json::to_string(&v)),
            Answer::Drives(v) => text(serde_json::to_string(&v)),
            Answer::Job(v) => text(serde_json::to_string(&v)),
            Answer::Name(name) => Ok(name),
            Answer::Names(_) | Answer::Entries(_) | Answer::Done => Ok(String::new()),
        }
    }
}

fn parse<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, Error> {
    serde_json::from_str(text).map_err(|e| Error::Failed(e.to_string()))
}

struct ProfileService(Shared);

#[zbus::interface(name = "os.doma.Profile1")]
impl ProfileService {
    fn setup(&self) -> Result<String, Error> {
        self.0.text(Ask::Setup)
    }
    fn status(&self) -> Result<String, Error> {
        self.0.text(Ask::Status)
    }
    fn sources(&self) -> Result<String, Error> {
        self.0.text(Ask::Sources)
    }
    fn apply(&self, changes: &str) -> Result<String, Error> {
        self.0.text(Ask::Apply(parse(changes)?))
    }
    fn build(&self) -> Result<String, Error> {
        self.0.text(Ask::Build)
    }
    fn activate(&self, snapshot: &str) -> Result<String, Error> {
        self.0.text(Ask::Activate(snapshot.into()))
    }
    fn open(&self, source: &str, computer: &str) -> Result<String, Error> {
        self.0.text(Ask::Open {
            source: source.into(),
            computer: computer.into(),
            build: None,
        })
    }
    fn open_on(&self, source: &str, computer: &str, build: &str) -> Result<String, Error> {
        self.0.text(Ask::Open {
            source: source.into(),
            computer: computer.into(),
            build: Some(build.into()),
        })
    }
    fn check_build(&self, snapshot: &str) -> Result<String, Error> {
        self.0.text(Ask::CheckBuild(snapshot.into()))
    }
    fn try_desktop(&self, snapshot: &str) -> Result<String, Error> {
        self.0.text(Ask::TryDesktop(snapshot.into()))
    }
    fn preview_files(&self, job: &str) -> Result<String, Error> {
        self.0.text(Ask::PreviewFiles(job.into()))
    }
    fn take_files(&self, job: &str, paths: Vec<String>) -> Result<Vec<String>, Error> {
        match self.0.ask(Ask::TakeFiles {
            job: job.into(),
            paths,
        })? {
            Answer::Names(names) => Ok(names),
            _ => Err(Error::Failed("No names.".into())),
        }
    }
    fn preview_setup(&self, job: &str) -> Result<String, Error> {
        self.0.text(Ask::PreviewSetup(job.into()))
    }
    fn end_preview(&self, job: &str) -> Result<(), Error> {
        self.0.ask(Ask::EndPreview(job.into())).map(drop)
    }
    fn save_as(&self, snapshot: &str, folder: &str) -> Result<(), Error> {
        let ask = Ask::SaveAs {
            snapshot: snapshot.into(),
            folder: folder.into(),
        };
        self.0.ask(ask).map(drop)
    }
    fn use_here(&self, snapshot: &str, computers: Vec<String>) -> Result<String, Error> {
        self.0.text(Ask::UseHere {
            snapshot: snapshot.into(),
            computers,
        })
    }
    fn review_share(&self, request: &str, passphrase: Vec<zbus::OwnedFd>) -> Result<String, Error> {
        let mut read = None;
        for pipe in passphrase {
            let pipe = std::fs::File::from(std::os::fd::OwnedFd::from(pipe));
            let text = std::io::read_to_string(pipe).map_err(|e| Error::Failed(e.to_string()))?;
            read = Some(Passphrase::new(text));
        }
        let ask = Ask::Review(parse(request)?, read);
        // For the test to see what arrived.
        self.0.fake().done.push(ask.clone());
        self.0.text(ask)
    }
    fn share(&self, review: &str) -> Result<String, Error> {
        self.0.text(Ask::Share(review.into()))
    }
    fn drives(&self) -> Result<String, Error> {
        self.0.text(Ask::Drives)
    }
    fn job(&self, id: &str) -> Result<String, Error> {
        self.0.text(Ask::Job(id.into()))
    }
    fn cancel(&self, id: &str) -> Result<(), Error> {
        self.0.ask(Ask::Cancel(id.into())).map(drop)
    }

    #[zbus(signal)]
    async fn job_changed(emitter: &SignalEmitter<'_>, job: String) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

struct SessionService(Shared);

#[zbus::interface(name = "os.doma.Session1")]
impl SessionService {
    fn open(&self, app: &str, files: Vec<String>, _token: &str) -> Result<u32, Error> {
        let ask = Ask::Show {
            app: app.into(),
            what: files,
        };
        self.0.ask(ask).map(|_| 1)
    }
}

/// Serves the stand-in on this bus, until the connection is dropped.
pub async fn serve(address: &str, shared: Shared) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::address(address)
        .serve_at(doma_bus::PROFILE.path, ProfileService(shared.clone()))
        .serve_at(doma_bus::SESSION.path, SessionService(shared))
        .name(doma_bus::PROFILE.bus)
        .name(doma_bus::SESSION.bus)
        .build()
        .await
}

/// Says that a job moved on.
pub async fn tell_job(connection: &zbus::Connection, job: &Job) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(connection, doma_bus::PROFILE.path)?;
    let job = serde_json::to_string(job).map_err(|e| zbus::Error::Failure(e.to_string()))?;
    ProfileService::job_changed(&emitter, job).await
}

pub async fn tell_changed(connection: &zbus::Connection) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(connection, doma_bus::PROFILE.path)?;
    ProfileService::changed(&emitter, Vec::new()).await
}
