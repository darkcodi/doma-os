//! What Search asks of Doma's services over D-Bus, and what it hears from them.
//!
//! Nothing in the window waits for any of this. Without the services, Search still finds apps, windows and files.

use crate::model::Input;
use doma_bus::{ProfileProxy, SessionProxy};
use doma_profile::Setup;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::time::Duration;
use zbus::Connection;
use zbus::Variant;
use zbus::proxy::CacheProperties;

/// Starting an app takes a moment, but nobody waits longer than this for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// Doma's services on the session bus.
#[derive(Debug, Clone)]
pub struct Services {
    connection: Connection,
    profile: ProfileProxy<'static>,
    session: SessionProxy<'static>,
}

impl Services {
    pub async fn connect() -> zbus::Result<Services> {
        Services::on(&Connection::session().await?).await
    }

    pub async fn on(connection: &Connection) -> zbus::Result<Services> {
        Ok(Services {
            connection: connection.clone(),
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

    /// Passes on what the profile says that matters here: now, after every change of it, and when the service comes back.
    /// Ends when `tell` says that nobody listens any more.
    pub async fn follow(self, tell: impl Fn(Input) -> bool) -> zbus::Result<()> {
        // Listen first and read then, so that no change falls in between.
        let mut owners = self.profile.inner().receive_owner_changed().await?;
        let mut changes = self.profile.receive_changed().await?;
        loop {
            // While the service is away, what it said last still counts.
            match self.read().await {
                Ok(profile) => {
                    if !tell(profile) {
                        return Ok(());
                    }
                }
                Err(e) => tracing::info!("the profile can't be read now: {e}"),
            }
            loop {
                tokio::select! {
                    Some(owner) = owners.next() => if owner.is_some() { break },
                    Some(change) = changes.next() => {
                        let matters = |key: &String| {
                            key.starts_with("keep") || key.starts_with("software")
                        };
                        // A change that can't be read may have been one that matters.
                        if change.args().map_or(true, |args| args.keys.iter().any(matters)) {
                            break;
                        }
                    }
                    else => return Ok(()),
                }
            }
        }
    }

    async fn read(&self) -> zbus::Result<Input> {
        let setup = self.profile.setup().await?;
        let setup: Setup = serde_json::from_str(&setup)
            .map_err(|e| zbus::Error::Failure(format!("the setup has another form: {e}")))?;
        Ok(Input::Profile {
            keep: setup.keep.folders,
            apps: setup.software.apps,
        })
    }

    /// Starts an app or shows it, with these files or addresses. Returns what to tell Search if that fails.
    pub async fn open(&self, app: String, files: Vec<String>, name: String) -> Option<Input> {
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let opened = tokio::time::timeout(PATIENCE, self.session.open(&app, &files, "")).await;
        let why = match opened {
            Ok(Ok(_)) => return None,
            Ok(Err(e)) => in_words(e),
            Err(_) => "It doesn't answer. Try again in a moment.".into(),
        };
        Some(Input::Failed { name, why })
    }

    /// Shows a notification.
    pub async fn notify(&self, title: &str, text: &str) {
        const NAME: &str = "org.freedesktop.Notifications";
        let actions: [&str; 0] = [];
        let hints: HashMap<&str, Variant> = HashMap::new();
        let body = (
            "Search",
            0u32,
            "search",
            title,
            text,
            &actions[..],
            hints,
            -1i32,
        );
        let path = "/org/freedesktop/Notifications";
        let sent = self
            .connection
            .call_method(Some(NAME), path, Some(NAME), "Notify", &body)
            .await;
        if let Err(e) = sent {
            tracing::error!("{title}. {text} That can't be shown: {e}");
        }
    }
}

/// The sentence for the owner.
fn in_words(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(name, Some(text), _)
            if name.starts_with("os.doma.Error.") && !text.is_empty() =>
        {
            text
        }
        error => {
            tracing::warn!("something can't be opened: {error}");
            "The part of Doma that starts apps doesn't answer. Try again in a moment.".into()
        }
    }
}
