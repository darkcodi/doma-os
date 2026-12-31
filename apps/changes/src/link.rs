//! The way to the real services, over the session bus.
//!
//! A [`Link`] connects when the first question comes, and listens before it asks, so that a job that is done in a moment
//! isn't missed. It never tries again by itself: the next question does.

use crate::service::{Call, Code, Failure, Reply, Signal};
use doma_bus::{Error, ProfileProxy, SessionProxy};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OnceCell;

/// A service that says nothing for this long won't.
const PATIENCE: Duration = Duration::from_secs(120);

type Hear = Arc<dyn Fn(Signal) + Send + Sync>;

#[derive(Clone)]
pub struct Link(Arc<Inner>);

struct Inner {
    /// Another bus than the one of the session. For tests.
    bus: Option<String>,
    lines: OnceCell<Lines>,
    hear: Hear,
}

struct Lines {
    profile: ProfileProxy<'static>,
    session: SessionProxy<'static>,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link")
            .field("connected", &self.0.lines.initialized())
            .finish()
    }
}

impl Link {
    /// Says what the service says to `hear`, from the first question on.
    pub fn new(hear: impl Fn(Signal) + Send + Sync + 'static) -> Link {
        Link::on(None, hear)
    }

    /// Like [`Link::new`], on the bus with this address.
    pub fn on(bus: Option<String>, hear: impl Fn(Signal) + Send + Sync + 'static) -> Link {
        Link(Arc::new(Inner {
            bus,
            lines: OnceCell::new(),
            hear: Arc::new(hear),
        }))
    }

    /// Asks, and waits for the answer. Belongs into a Tokio runtime.
    pub async fn ask(&self, call: Call) -> Result<Reply, Failure> {
        let lines = self.0.lines.get_or_try_init(|| self.connect()).await?;
        match tokio::time::timeout(PATIENCE, lines.ask(call)).await {
            Ok(answer) => answer,
            Err(_) => Err(Failure::new(
                Code::Timeout,
                "Doma got no answer. Try again in a moment.",
            )),
        }
    }

    async fn connect(&self) -> Result<Lines, Failure> {
        let connection = match &self.0.bus {
            Some(address) => {
                zbus::connection::Builder::address(address.as_str())
                    .build()
                    .await
            }
            None => zbus::Connection::session().await,
        };
        let connection = connection.map_err(|error| {
            tracing::error!("There is no session bus: {error}");
            Failure::unavailable()
        })?;
        let profile = ProfileProxy::new(&connection).await.map_err(failure)?;
        let session = SessionProxy::new(&connection).await.map_err(failure)?;
        let mut status = profile.receive_status_changed().await.map_err(failure)?;
        let mut setup = profile.receive_changed().await.map_err(failure)?;
        let mut jobs = profile.receive_job_changed().await.map_err(failure)?;
        let mut owner = profile
            .inner()
            .receive_owner_changed()
            .await
            .map_err(failure)?;
        let hear = self.0.hear.clone();
        tokio::spawn(async move {
            loop {
                let signal = tokio::select! {
                    // The end of a service comes after its last words.
                    biased;
                    Some(_) = status.next() => Signal::Status,
                    Some(_) = setup.next() => Signal::Setup,
                    Some(job) = jobs.next() => match job.args().map(|args| read(args.job())) {
                        Ok(Ok(job)) => Signal::Job(Box::new(job)),
                        _ => continue,
                    },
                    Some(owner) = owner.next() => match owner {
                        Some(_) => Signal::Here,
                        None => Signal::Gone,
                    },
                    else => break,
                };
                hear(signal);
            }
            hear(Signal::Gone);
        });
        Ok(Lines { profile, session })
    }
}

impl Lines {
    async fn ask(&self, call: Call) -> Result<Reply, Failure> {
        let profile = &self.profile;
        Ok(match call {
            Call::Status => Reply::Status(json(profile.status().await)?),
            Call::Setup => Reply::Setup(json(profile.setup().await)?),
            Call::Versions => Reply::Versions(json(profile.versions(0).await)?),
            Call::Compare(version) => Reply::Visit(json(profile.compare(&version).await)?),
            Call::ChangesIn(version) => {
                Reply::Differences(json(profile.changes_in(&version).await)?)
            }
            Call::DiffOf(version) => Reply::Text(profile.diff_of(&version).await.map_err(failure)?),
            Call::Diff(changes) => {
                let changes: Vec<&str> = changes.iter().map(String::as_str).collect();
                Reply::Text(profile.diff(&changes).await.map_err(failure)?)
            }
            Call::SetAuthor(author) => {
                profile
                    .set_git_author(&author.name, &author.email)
                    .await
                    .map_err(failure)?;
                Reply::Nothing
            }
            Call::Commit { message, changes } => {
                let author: doma_bus::types::GitAuthor = json(profile.git_author().await)?;
                if author.missing() {
                    return Ok(Reply::MissingAuthor(author));
                }
                let changes: Vec<&str> = changes.iter().map(String::as_str).collect();
                Reply::Text(profile.commit(&message, &changes).await.map_err(failure)?)
            }
            Call::Push => Reply::Started(profile.push().await.map_err(failure)?),
            Call::Look => Reply::Started(profile.look().await.map_err(failure)?),
            Call::Incoming => Reply::Incoming(json(profile.incoming().await)?),
            Call::GetChanges(answers) => {
                let answers = serde_json::to_string(&answers)
                    .map_err(|error| Failure::new(Code::Failed, error.to_string()))?;
                Reply::Started(profile.get_changes(&answers).await.map_err(failure)?)
            }
            Call::CheckRepository(address) => {
                Reply::Repository(json(profile.check_repository(&address).await)?)
            }
            Call::Build => Reply::Started(profile.build().await.map_err(failure)?),
            Call::Activate(snapshot) => {
                Reply::Started(profile.activate(&snapshot).await.map_err(failure)?)
            }
            Call::Undo(change) => {
                profile.undo(&change).await.map_err(failure)?;
                Reply::Nothing
            }
            Call::Visit(version) => Reply::Started(profile.visit(&version).await.map_err(failure)?),
            Call::EndVisit => Reply::Started(profile.end_visit().await.map_err(failure)?),
            Call::KeepVersion => Reply::Text(profile.keep_version().await.map_err(failure)?),
            Call::Job(id) => Reply::Job(Box::new(json(profile.job(&id).await)?)),
            Call::Cancel(id) => {
                profile.cancel(&id).await.map_err(failure)?;
                Reply::Nothing
            }
            Call::AtRisk => Reply::Paths(profile.at_risk().await.map_err(failure)?),
            Call::Restart { anyway } => {
                let how = if anyway { "restart-anyway" } else { "restart" };
                self.session.leave(how).await.map_err(session_failure)?;
                Reply::Nothing
            }
            Call::OpenApp(app, what) => {
                let what: Vec<&str> = what.iter().map(String::as_str).collect();
                self.session
                    .open(app, &what, "")
                    .await
                    .map_err(session_failure)?;
                Reply::Nothing
            }
        })
    }
}

fn read<T: DeserializeOwned>(text: &str) -> Result<T, Failure> {
    serde_json::from_str(text).map_err(|error| {
        // Two builds that are too far apart. Nobody can do anything about the details.
        tracing::error!("The profile service said something that can't be read: {error}");
        Failure::new(
            Code::Failed,
            "This program and the profile service come from different versions of Doma. Sign out and in again.",
        )
    })
}

fn json<T: DeserializeOwned>(answer: zbus::Result<String>) -> Result<T, Failure> {
    read(&answer.map_err(failure)?)
}

/// What an error on the bus means for the owner.
fn failure(error: zbus::Error) -> Failure {
    let (code, text) = match Error::from(error) {
        Error::NotFound(text) => (Code::NotFound, text),
        Error::Refused(text) => (Code::Refused, text),
        Error::Denied(text) => (Code::Denied, text),
        Error::Busy(text) => (Code::Busy, text),
        Error::Timeout(text) => (Code::Timeout, text),
        Error::NeedsAnswer(text) => (Code::NeedsAnswer, text),
        Error::NeedsChanges(text) => (Code::NeedsChanges, text),
        Error::Changed(text) => (Code::Changed, text),
        Error::InvalidProfile(text) => (Code::InvalidProfile, text),
        Error::NewerSchema(text) => (Code::NewerSchema, text),
        Error::BuildFailed(text) => (Code::BuildFailed, text),
        // The service is there and misses something itself, such as the helper that switches the system.
        Error::Unavailable(text) => (Code::Failed, text),
        Error::Failed(text) => (Code::Failed, text),
        Error::Cancelled(text) => (Code::Cancelled, text),
        Error::Bus(error) => return from_the_bus(error),
    };
    match text.trim() {
        "" => Failure::new(code, "That didn't work."),
        text => Failure::new(code, text),
    }
}

/// Without the session manager, the profile is still there.
fn session_failure(error: zbus::Error) -> Failure {
    let failure = failure(error);
    match failure.code {
        Code::Unavailable => Failure::new(Code::Failed, "This session can't do that right now."),
        _ => failure,
    }
}

fn from_the_bus(error: zbus::Error) -> Failure {
    let name = match &error {
        zbus::Error::FDO(known) => zbus::DBusError::name(known.as_ref()).as_str().to_owned(),
        zbus::Error::MethodError(name, _, _) => name.as_str().to_owned(),
        zbus::Error::InputOutput(_) => "org.freedesktop.DBus.Error.Disconnected".into(),
        _ => String::new(),
    };
    tracing::error!("The bus says: {error}");
    match name.strip_prefix("org.freedesktop.DBus.Error.") {
        Some("UnknownMethod" | "UnknownInterface" | "UnknownObject" | "InvalidArgs") => {
            Failure::new(
                Code::Failed,
                "The part of Doma that keeps your profile can't do this yet. Sign out and in again.",
            )
        }
        Some(gone)
            if gone.starts_with("Spawn.")
                || matches!(
                    gone,
                    "ServiceUnknown"
                        | "NameHasNoOwner"
                        | "NoReply"
                        | "Disconnected"
                        | "NoServer"
                        | "TimedOut"
                ) =>
        {
            Failure::unavailable()
        }
        _ => Failure::new(
            Code::Failed,
            "That didn't work. The log of this session says more.",
        ),
    }
}

#[cfg(test)]
mod tests;
