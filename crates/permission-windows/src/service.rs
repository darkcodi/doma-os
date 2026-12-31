//! The way to `doma-permission-service`, which keeps the answers, and to the session manager, which starts an app again.
//!
//! It connects with the first question. If nobody answers, the question fails, and the next one tries again. Nothing here tries by
//! itself.

use crate::words::GONE;
use doma_bus::{Error, PermissionsProxy, SessionProxy};
use doma_permissions::{App, Change, Everywhere};
use futures_util::StreamExt;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, PidfdFlags, getuid, pidfd_open};
use serde::de::DeserializeOwned;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OnceCell;
use zbus::Connection;

/// An answer that takes its time.
pub type Answer<T> = Pin<Box<dyn Future<Output = Result<T, Problem>> + Send>>;

/// Hears that the answers of some app are different now, or that the service is there again.
pub type Tell = Arc<dyn Fn() + Send + Sync>;

/// Why something didn't work, as a sentence for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem(pub String);

impl Problem {
    pub fn gone() -> Problem {
        Problem(GONE.into())
    }
}

/// What the windows ask. Every call returns at once.
pub trait Permissions: Send + Sync + 'static {
    /// Every app with an answer.
    fn apps(&self) -> Answer<Vec<App>>;
    /// One that nobody has opened yet has the answers of a new app.
    fn app(&self, app: String) -> Answer<App>;
    /// All of them or none. Returns whether the app runs and has to be restarted for all of it to count.
    fn change(&self, app: String, changes: Vec<Change>) -> Answer<bool>;
    fn everywhere(&self) -> Answer<Everywhere>;
    fn set_everywhere(&self, everywhere: Everywhere) -> Answer<()>;
    /// Ends the app at once and opens it again.
    fn restart(&self, app: String) -> Answer<()>;
    /// Tells of changes for as long as it runs.
    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

/// The real service. In a build for tests, on a virtual screen with `DOMA_PERMISSIONS=made-up`, answers that exist only in memory.
pub fn here() -> Arc<dyn Permissions> {
    made_up().unwrap_or_else(|| Arc::new(Bus::default()))
}

/// The same over a connection that is there already.
pub fn over(connection: Connection) -> Arc<dyn Permissions> {
    made_up().unwrap_or_else(|| Arc::new(Bus::over(connection)))
}

#[cfg(any(feature = "fake", debug_assertions))]
fn made_up() -> Option<Arc<dyn Permissions>> {
    let on_a_screen = std::env::var_os("DOMA_SCREEN").is_some();
    let made_up = std::env::var_os("DOMA_PERMISSIONS").is_some_and(|what| what == "made-up");
    let fake = || Arc::new(crate::fake::Fake::as_in_the_pictures()) as Arc<dyn Permissions>;
    (on_a_screen && made_up).then(fake)
}

/// A finished program always asks the real one.
#[cfg(not(any(feature = "fake", debug_assertions)))]
fn made_up() -> Option<Arc<dyn Permissions>> {
    None
}

/// Whoever says nothing for this long won't.
const PATIENCE: Duration = Duration::from_secs(20);
/// An app that is ended is gone in a moment.
const ENDING: Duration = Duration::from_secs(10);

#[derive(Clone, Default)]
pub struct Bus(Arc<OnceCell<Connection>>);

impl Bus {
    /// Over a connection that is there already.
    pub fn over(connection: Connection) -> Bus {
        Bus(Arc::new(OnceCell::new_with(Some(connection))))
    }

    async fn connection(&self) -> Result<&Connection, Problem> {
        let connected = self.0.get_or_try_init(Connection::session).await;
        connected.map_err(|error| {
            tracing::error!("There is no message bus: {error}");
            Problem::gone()
        })
    }

    async fn service(&self) -> Result<PermissionsProxy<'static>, Problem> {
        let proxy = PermissionsProxy::new(self.connection().await?).await;
        proxy.map_err(problem)
    }

    /// Asks the service something, and reads what it says.
    fn ask<T, R, F>(
        &self,
        ask: impl FnOnce(PermissionsProxy<'static>) -> F + Send + 'static,
        read: impl FnOnce(R) -> Result<T, Problem> + Send + 'static,
    ) -> Answer<T>
    where
        T: 'static,
        R: 'static,
        F: Future<Output = zbus::Result<R>> + Send + 'static,
    {
        let bus = self.clone();
        patient(async move { read(ask(bus.service().await?).await.map_err(problem)?) })
    }

    async fn restart_now(self, app: String) -> Result<(), Problem> {
        let session = SessionProxy::new(self.connection().await?).await;
        let session = session.map_err(problem)?;
        for pid in running(&app) {
            let end = Pid::from_raw(pid as i32);
            let end = end.and_then(|pid| pidfd_open(pid, PidfdFlags::empty()).ok());
            session.end(pid).await.map_err(problem)?;
            // Otherwise the session manager would only show the window that is about to go.
            let ended = tokio::task::spawn_blocking(move || end.is_none_or(|end| has_ended(&end)));
            if !ended.await.unwrap_or(true) {
                let words = "It doesn't end. Close it yourself, and open it again.";
                return Err(Problem(words.into()));
            }
        }
        session.open(&app, &[], "").await.map_err(problem)?;
        Ok(())
    }

    async fn listen(&self, tell: &Tell) -> Result<(), Problem> {
        let service = self.service().await?;
        let mut changed = service
            .receive_permissions_changed()
            .await
            .map_err(problem)?;
        let owner = service.inner().receive_owner_changed().await;
        let mut owner = owner.map_err(problem)?;
        // Something may have changed since the first question and before anybody listened.
        tell();
        loop {
            tokio::select! {
                Some(_) = changed.next() => tell(),
                Some(_) = owner.next() => tell(),
                else => return Ok(()),
            }
        }
    }
}

impl Permissions for Bus {
    fn apps(&self) -> Answer<Vec<App>> {
        self.ask(|service| async move { service.apps().await }, read)
    }

    fn app(&self, app: String) -> Answer<App> {
        self.ask(|service| async move { service.app(&app).await }, read)
    }

    fn change(&self, app: String, changes: Vec<Change>) -> Answer<bool> {
        let ask = |service: PermissionsProxy<'static>| async move {
            let changes = serde_json::to_string(&changes).unwrap_or_default();
            service.change(&app, &changes).await
        };
        self.ask(ask, Ok)
    }

    fn everywhere(&self) -> Answer<Everywhere> {
        self.ask(|service| async move { service.everywhere().await }, read)
    }

    fn set_everywhere(&self, everywhere: Everywhere) -> Answer<()> {
        let ask = |service: PermissionsProxy<'static>| async move {
            let everywhere = serde_json::to_string(&everywhere).unwrap_or_default();
            service.set_everywhere(&everywhere).await
        };
        self.ask(ask, Ok)
    }

    fn restart(&self, app: String) -> Answer<()> {
        patient(self.clone().restart_now(app))
    }

    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let bus = self.clone();
        Box::pin(async move {
            if let Err(Problem(why)) = bus.listen(&tell).await {
                tracing::warn!("Changes of what apps may do don't show by themselves: {why}");
            }
        })
    }
}

fn patient<T: 'static>(
    answer: impl Future<Output = Result<T, Problem>> + Send + 'static,
) -> Answer<T> {
    Box::pin(async move {
        match tokio::time::timeout(PATIENCE, answer).await {
            Ok(answer) => answer,
            Err(_) => Err(Problem("Doma got no answer. Try again in a moment.".into())),
        }
    })
}

fn read<T: DeserializeOwned>(text: String) -> Result<T, Problem> {
    serde_json::from_str(&text).map_err(|error| {
        tracing::error!("The permission service said something that can't be read: {error}");
        Problem("The parts of Doma come from different versions. Sign out and in again.".into())
    })
}

fn problem(error: zbus::Error) -> Problem {
    let text = match Error::from(error) {
        Error::Bus(error) => {
            tracing::warn!("The bus says: {error}");
            return Problem::gone();
        }
        Error::Unavailable(text)
        | Error::NotFound(text)
        | Error::Refused(text)
        | Error::Denied(text)
        | Error::Busy(text)
        | Error::Timeout(text)
        | Error::NeedsAnswer(text)
        | Error::NeedsChanges(text)
        | Error::Changed(text)
        | Error::InvalidProfile(text)
        | Error::NewerSchema(text)
        | Error::BuildFailed(text)
        | Error::Cancelled(text)
        | Error::Failed(text) => text,
    };
    Problem(match text.trim() {
        "" => "That didn't work.".into(),
        text => text.into(),
    })
}

/// Waits for the end of a process, but not for ever.
fn has_ended(process: &OwnedFd) -> bool {
    let most = Timespec {
        tv_sec: ENDING.as_secs() as i64,
        tv_nsec: 0,
    };
    let mut wait = [PollFd::new(process, PollFlags::IN)];
    poll(&mut wait, Some(&most)).is_ok_and(|ready| ready > 0)
}

/// The processes that the session manager has started for an app. Each has a group with its number in the name.
fn running(app: &str) -> Vec<u32> {
    let user = getuid().as_raw();
    let slice =
        format!("/sys/fs/cgroup/user.slice/user-{user}.slice/user@{user}.service/app.slice");
    running_in(&PathBuf::from(slice), app)
}

fn running_in(slice: &Path, app: &str) -> Vec<u32> {
    // As the session manager names them.
    let of_a_unit = |c: char| match c {
        'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '.' => c,
        _ => '_',
    };
    let name: String = app.chars().map(of_a_unit).take(100).collect();
    let start = format!("app-doma-{name}-");
    let entries = std::fs::read_dir(slice).into_iter().flatten().flatten();
    let units = entries.filter_map(|entry| entry.file_name().into_string().ok());
    units
        .filter_map(|unit| {
            unit.strip_prefix(&start)?
                .strip_suffix(".scope")?
                .parse()
                .ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_groups_of_an_app_and_of_no_other() {
        let slice = tempfile::tempdir().unwrap();
        for unit in [
            "app-doma-org.gimp.GIMP-41.scope",
            "app-doma-steam-42.scope",
            "app-doma-steam_run-43.scope",
            "app-doma-steam-more-44.scope",
            "app-doma-steam-45.service",
        ] {
            std::fs::create_dir(slice.path().join(unit)).unwrap();
        }
        assert_eq!(running_in(slice.path(), "steam"), [42]);
        assert_eq!(running_in(slice.path(), "steam-run"), [43]);
        assert_eq!(running_in(slice.path(), "org.gimp.GIMP"), [41]);
        assert!(running_in(slice.path(), "firefox").is_empty());
    }
}
