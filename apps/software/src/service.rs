//! What Software and Doma Update ask of Doma's services, and what they hear back.
//!
//! An app never waits. It hands an [`Ask`] to [`Services::answer`], which runs beside the interface, and gets a [`Told`]
//! when there is something to tell. [`Services::listen`] passes on what happens by itself.

use doma_bus::types::{Applied, Job, JobState, Status, Updates};
use doma_bus::{ProfileProxy, SessionProxy, handler};
use doma_downloads::Download;
use doma_profile::{Change, Setup};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::future::Future;
use std::time::Duration;
use zbus::proxy::CacheProperties;

/// Longer than anything that only starts work can take. Work itself is followed as a job, without a limit.
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// How things are: setup and status.
    State,
    Apply(Vec<Change>),
    /// Builds what isn't active yet.
    Build,
    /// Activates what was built from this snapshot.
    Activate(String),
    /// Takes the change with this ID back out of the profile.
    Undo(String),
    Cancel(String),
    /// How a job that was started earlier is doing.
    Job(String),
    /// Makes the version on a visit the current one.
    KeepVersion,
    /// Asks Flathub for this app, by its ID there, and puts it into the profile.
    InstallFromFlathub(String),
    /// Fetches the list of the apps of Flathub.
    ReadFlathub,
    /// Refreshes Debian's catalog and publisher repositories matching the search.
    ReadDebian(String),
    /// Also gets a newer version of an installed app, with the same identity.
    InstallFromDebian(String),
    /// Takes an app away that came as a file, with everything it kept.
    RemoveDownload(String),
    /// Starts one of the installed apps or of Doma's own, or shows it.
    Open(String),
    /// What the last look for updates found.
    Updates,
    LookForUpdates,
    Update,
    /// Like [`Ask::Update`], and activates them. The keys are those of the changes that the owner knows to take effect with it.
    Install(Vec<String>),
    /// Opens one of Doma's own apps at a place in it.
    OpenAt(String, String),
    /// Shows a page on the web in the browser.
    OpenPage(String),
    /// Temporary folders with new files in them.
    AtRisk,
    /// `restart` or `restart-anyway`.
    Leave(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    State(Box<State>),
    Applied(Applied),
    /// Work has begun, or is over already.
    Job(Box<Job>),
    Updates(Box<Updates>),
    Paths(Vec<String>),
    Done,
}

/// Everything the profile service says about now.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub setup: Setup,
    pub status: Status,
    /// The apps that came as a file.
    pub downloads: Vec<Download>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Told {
    /// The profile service can be asked: at the start, and again whenever it comes back.
    Ready,
    /// It went away. Nothing that was asked before gets an answer any more.
    Gone(Trouble),
    /// Something in [`State`] is different now.
    Changed,
    JobChanged(Box<Job>),
    Answer {
        ask: Ask,
        reply: Result<Reply, Trouble>,
    },
}

/// Why something didn't work, with a sentence for the owner.
#[derive(Debug, Clone, PartialEq)]
pub struct Trouble {
    pub kind: Kind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The service isn't there.
    Gone,
    /// It is there and says nothing.
    Late,
    /// It is from an earlier Doma, which can't do this.
    Unsupported,
    NotFound,
    /// Any other reason. The sentence says it.
    Refused,
}

impl Trouble {
    pub fn new(kind: Kind, text: impl Into<String>) -> Trouble {
        Trouble {
            kind,
            text: text.into(),
        }
    }

    fn gone(error: &zbus::Error) -> Trouble {
        tracing::warn!(%error, "the profile service");
        Trouble::new(
            Kind::Gone,
            "Doma's profile service isn't running. It starts again by itself.",
        )
    }

    fn late() -> Trouble {
        Trouble::new(
            Kind::Late,
            "Doma's profile service doesn't answer. Try again in a moment.",
        )
    }

    fn unreadable() -> Trouble {
        Trouble::new(
            Kind::Refused,
            "Doma's profile service gave an answer this app can't read. Sign out and in again, so that both are of the \
             same version.",
        )
    }
}

impl From<zbus::Error> for Trouble {
    fn from(error: zbus::Error) -> Trouble {
        use zbus::fdo;
        match &error {
            zbus::Error::MethodError(name, text, _) if name.starts_with("os.doma.Error.") => {
                let kind = match name.trim_start_matches("os.doma.Error.") {
                    "NotFound" => Kind::NotFound,
                    "Unavailable" => Kind::Gone,
                    "Timeout" => Kind::Late,
                    _ => Kind::Refused,
                };
                let text = text.clone().filter(|text| !text.is_empty());
                Trouble {
                    kind,
                    text: text.unwrap_or_else(|| "That didn't work, and nobody said why.".into()),
                }
            }
            zbus::Error::FDO(standard) => match &**standard {
                fdo::Error::UnknownMethod(_)
                | fdo::Error::UnknownInterface(_)
                | fdo::Error::UnknownObject(_) => Trouble::new(
                    Kind::Unsupported,
                    "The running Doma can't do this yet. Sign out and in again to finish its update.",
                ),
                fdo::Error::Timeout(_) | fdo::Error::TimedOut(_) => Trouble::late(),
                _ => Trouble::gone(&error),
            },
            _ => Trouble::gone(&error),
        }
    }
}

/// Doma's services on the session bus.
#[derive(Clone)]
pub struct Services {
    profile: ProfileProxy<'static>,
    session: SessionProxy<'static>,
}

impl Services {
    pub async fn connect() -> Result<Services, Trouble> {
        Services::on(&zbus::Connection::session().await?).await
    }

    /// Connects, hands out the services, and tells what happens from then on. Without a bus, it says so and ends.
    pub async fn attach(connected: impl FnOnce(Services), tell: impl Fn(Told)) {
        let services = match Services::connect().await {
            Ok(services) => services,
            Err(trouble) => return tell(Told::Gone(trouble)),
        };
        connected(services.clone());
        let listened = services.listen(|told| {
            tell(told);
            true
        });
        if let Err(trouble) = listened.await {
            tell(Told::Gone(trouble));
        }
    }

    pub async fn on(connection: &zbus::Connection) -> Result<Services, Trouble> {
        Ok(Services {
            profile: ProfileProxy::builder(connection)
                .cache_properties(CacheProperties::No)
                .build()
                .await?,
            session: SessionProxy::builder(connection)
                .cache_properties(CacheProperties::No)
                .build()
                .await?,
        })
    }

    /// Tells what happens until nobody listens any more. Every signal is subscribed before the first [`Told::Ready`], so
    /// that whoever asks after it misses nothing.
    pub async fn listen(self, tell: impl Fn(Told) -> bool) -> Result<(), Trouble> {
        let mut owners = self.profile.inner().receive_owner_changed().await?;
        let mut changed = self.profile.receive_changed().await?;
        let mut status = self.profile.receive_status_changed().await?;
        let mut jobs = self.profile.receive_job_changed().await?;
        if !tell(Told::Ready) {
            return Ok(());
        }
        loop {
            let told = tokio::select! {
                // A service that starts again says so before anything else it says.
                biased;
                Some(owner) = owners.next() => match owner {
                    Some(_) => Told::Ready,
                    None => Told::Gone(Trouble::new(
                        Kind::Gone,
                        "Doma's profile service has stopped. It starts again by itself.",
                    )),
                },
                Some(job) = jobs.next() => {
                    let job = job.args().ok().and_then(|args| serde_json::from_str(&args.job).ok());
                    match job {
                        Some(job) => Told::JobChanged(Box::new(job)),
                        None => continue,
                    }
                }
                Some(_) = status.next() => Told::Changed,
                Some(_) = changed.next() => Told::Changed,
                else => return Ok(()),
            };
            if !tell(told) {
                return Ok(());
            }
        }
    }

    /// Asks, and comes back with what became of it.
    pub async fn answer(self, ask: Ask) -> Told {
        let reply = match tokio::time::timeout(PATIENCE, self.reply(&ask)).await {
            Ok(reply) => reply,
            Err(_) => Err(Trouble::late()),
        };
        Told::Answer { ask, reply }
    }

    async fn reply(&self, ask: &Ask) -> Result<Reply, Trouble> {
        let profile = &self.profile;
        Ok(match ask {
            Ask::State => Reply::State(Box::new(self.state().await?)),
            Ask::Apply(changes) => {
                let changes = serde_json::to_string(changes).map_err(|_| Trouble::unreadable())?;
                Reply::Applied(read(&profile.apply(&changes).await?)?)
            }
            Ask::Build => self.started("build", profile.build()).await?,
            Ask::Activate(snapshot) => self.started("activate", profile.activate(snapshot)).await?,
            Ask::LookForUpdates => {
                self.started("look-for-updates", profile.look_for_updates())
                    .await?
            }
            Ask::Update => self.started("update", profile.update()).await?,
            Ask::Install(known) => {
                let install = profile.install_updates(known.clone());
                self.started("update", install).await?
            }
            Ask::OpenAt(app, place) => {
                self.session.open(app, &[place], "").await?;
                Reply::Done
            }
            Ask::OpenPage(address) => {
                let browser = tokio::task::spawn_blocking(|| handler::find(handler::WEB)).await;
                let browser = browser.ok().flatten().ok_or_else(|| {
                    Trouble::new(
                        Kind::NotFound,
                        format!("No browser is installed here. The page is {address}."),
                    )
                })?;
                self.session.open(&browser, &[address], "").await?;
                Reply::Done
            }
            Ask::AtRisk => Reply::Paths(profile.at_risk().await?),
            Ask::Leave(how) => {
                self.session.leave(how).await?;
                Reply::Done
            }
            Ask::Job(id) => Reply::Job(Box::new(read(&profile.job(id).await?)?)),
            Ask::Undo(change) => {
                profile.undo(change).await?;
                Reply::Done
            }
            Ask::InstallFromFlathub(id) => {
                self.started("apps", profile.install_from_flathub(id))
                    .await?
            }
            Ask::ReadFlathub => self.started("list", profile.read_flathub()).await?,
            Ask::ReadDebian(words) => self.started("list", profile.read_debian(words)).await?,
            Ask::InstallFromDebian(id) => {
                self.started("apps", profile.install_from_debian(id))
                    .await?
            }
            Ask::RemoveDownload(id) => {
                profile.remove_download(id).await?;
                Reply::Done
            }
            Ask::Cancel(job) => {
                profile.cancel(job).await?;
                Reply::Done
            }
            Ask::KeepVersion => {
                profile.keep_version().await?;
                Reply::Done
            }
            Ask::Open(app) => {
                self.session.open(app, &[], "").await?;
                Reply::Done
            }
            Ask::Updates => Reply::Updates(Box::new(read(&profile.updates().await?)?)),
        })
    }

    async fn state(&self) -> Result<State, Trouble> {
        let profile = &self.profile;
        let (setup, status, downloads) =
            tokio::join!(profile.setup(), profile.status(), profile.downloads());
        let setup: Setup = read(&setup?)?;
        let status: Status = read(&status?)?;
        // A service from before there were any doesn't know the question.
        let downloads = downloads
            .ok()
            .and_then(|list| serde_json::from_str(&list).ok());
        Ok(State {
            setup,
            status,
            downloads: downloads.unwrap_or_default(),
        })
    }

    /// Starts work, then looks at it once: a job that ended at once has sent its last signal already.
    async fn started(
        &self,
        kind: &str,
        start: impl Future<Output = zbus::Result<String>>,
    ) -> Result<Reply, Trouble> {
        let id = start.await?;
        let job = match self.profile.job(&id).await {
            Ok(job) => read(&job)?,
            Err(_) => Job {
                id,
                kind: kind.into(),
                about: None,
                state: JobState::Running,
                text: String::new(),
                percent: None,
                error: None,
                code: None,
                result: None,
            },
        };
        Ok(Reply::Job(Box::new(job)))
    }
}

fn read<T: DeserializeOwned>(json: &str) -> Result<T, Trouble> {
    serde_json::from_str(json).map_err(|error| {
        tracing::warn!(%error, "an answer of the profile service");
        Trouble::unreadable()
    })
}
