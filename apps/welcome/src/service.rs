//! Asks the profile service and the session manager over the bus.

use crate::welcome::Trouble;
use doma_bus::{PROFILE, ProfileProxy, SessionProxy};
use futures_util::StreamExt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use tokio::sync::OnceCell;
use zbus::Connection;

/// What a service says after a while.
pub type Answer = Pin<Box<dyn Future<Output = Result<(), Trouble>> + Send>>;

/// Creating a profile writes a few files and commits them.
const PATIENCE: Duration = Duration::from_secs(30);

/// What **Open a profile…** opens: the page of System Properties that takes an address. It shows what is in a profile, and changes
/// nothing before the owner has seen it.
pub const OPEN_PROFILE: (&str, &[&str]) = ("about", &["doma:sources?open="]);

/// The session bus, connected on first use, so that the window never waits for it.
#[derive(Debug, Default)]
pub struct Service {
    connection: OnceCell<Connection>,
}

impl Service {
    /// For a bus that is there already.
    pub fn on(connection: Connection) -> Service {
        Service {
            connection: OnceCell::new_with(Some(connection)),
        }
    }

    async fn connection(&self) -> zbus::Result<&Connection> {
        self.connection.get_or_try_init(Connection::session).await
    }

    /// Creates the first profile.
    pub async fn create(&self, name: &str, computer: &str) -> Result<(), Trouble> {
        let work = async {
            let profile = ProfileProxy::new(self.connection().await?).await?;
            profile.create(name, computer).await
        };
        match within(work).await {
            Ok(()) => Ok(()),
            // The service may have stopped right after its work was done, or somebody else was quicker.
            Err(_) if self.has_profile().await => Ok(()),
            Err(trouble) => Err(trouble),
        }
    }

    /// Opens an app, or shows it if it is open.
    pub async fn open(&self, app: &str, files: &[&str]) -> Result<(), Trouble> {
        within(async {
            let session = SessionProxy::new(self.connection().await?).await?;
            session.open(app, files, "").await.map(drop)
        })
        .await
    }

    /// Whether there is a profile, also one with mistakes in it. A service that doesn't answer hasn't said so.
    pub async fn has_profile(&self) -> bool {
        let ask = async {
            let profile = ProfileProxy::new(self.connection().await?).await?;
            match profile.setup().await {
                Err(zbus::Error::MethodError(name, _, _))
                    if name.ends_with(".InvalidProfile") || name.ends_with(".NewerSchema") =>
                {
                    Ok(())
                }
                other => other.map(drop),
            }
        };
        within(ask).await.is_ok()
    }

    /// Ends once there is a profile, whoever made it.
    pub async fn until_there_is_a_profile(&self) -> zbus::Result<()> {
        let connection = self.connection().await?;
        let profile = ProfileProxy::new(connection).await?;
        // Listen first and ask then, or a profile that is made in between would be missed.
        let mut changed = profile.receive_changed().await?;
        let bus = zbus::fdo::DBusProxy::new(connection).await?;
        let mut owners = bus
            .receive_name_owner_changed_with_args(&[(0, PROFILE.bus)])
            .await?;
        while !self.has_profile().await {
            tokio::select! {
                signal = changed.next() => if signal.is_none() { break },
                owner = owners.next() => if owner.is_none() { break },
            }
        }
        Ok(())
    }
}

async fn within<T>(work: impl Future<Output = zbus::Result<T>>) -> Result<T, Trouble> {
    match tokio::time::timeout(PATIENCE, work).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(trouble(e)),
        Err(_) => Err(Trouble::Unavailable),
    }
}

/// Doma's own errors carry a sentence for the owner. Those of the bus mean that nobody was there.
fn trouble(error: zbus::Error) -> Trouble {
    match error {
        zbus::Error::MethodError(name, Some(text), _) if name.starts_with("os.doma.Error.") => {
            if name.ends_with(".Unavailable") && text.trim().is_empty() {
                Trouble::Unavailable
            } else {
                Trouble::Said(text)
            }
        }
        other => {
            tracing::warn!("Doma's services don't answer: {other}");
            Trouble::Unavailable
        }
    }
}
