//! App preferences travel through the same profile writer as Control Panel.
//! Listen before reading so a profile change during startup cannot be missed.

use crate::ProfileProxy;
use doma_profile::{Change, Computers, Setup};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// A single read binds all three choices to the same profile.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Builds {
    pub monitor: doma_profile::BuildMonitorSettings,
    pub server: doma_profile::BuildServerSettings,
    pub tools: Option<doma_profile::BuildToolsSettings>,
}

pub async fn read<T: DeserializeOwned>(app: &str) -> zbus::Result<(String, T)> {
    let connection = zbus::Connection::session().await?;
    let (target, json) = ProfileProxy::new(&connection)
        .await?
        .preferences(app)
        .await?;
    Ok((target, serde_json::from_str(&json).map_err(invalid)?))
}

/// Capture the target and both sets of choices before handing the edit to
/// a worker. Connecting later cannot retarget a queued write.
pub async fn write<T: Serialize>(
    app: &str,
    target: &str,
    before: &T,
    after: &T,
) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    ProfileProxy::new(&connection)
        .await?
        .apply_preferences(
            app,
            target,
            &serde_json::to_string(before).map_err(invalid)?,
            &serde_json::to_string(after).map_err(invalid)?,
        )
        .await
}

/// Keep listening while the profile service starts or restarts.
pub async fn watch<T: DeserializeOwned + PartialEq + Clone>(
    app: &'static str,
    mut update: impl FnMut(zbus::Result<(String, T)>),
) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let mut section = Section::subscribe(&connection, app).await?;
    let mut last = None;
    loop {
        let read = section.read().await.and_then(|snapshot| {
            Ok((
                snapshot.target,
                serde_json::from_value(snapshot.value).map_err(invalid)?,
            ))
        });
        if read.is_err() || last.as_ref() != read.as_ref().ok() {
            last = read.as_ref().ok().cloned();
            update(read);
        }
        section.changed().await?;
    }
}

fn invalid(error: serde_json::Error) -> zbus::Error {
    zbus::Error::Failure(error.to_string())
}

pub async fn save<T: Serialize>(key: &str, value: &T) -> zbus::Result<()> {
    let changes = [Change::Set {
        key: key.to_owned(),
        value: serde_json::to_value(value).map_err(invalid)?,
        computers: Computers::All,
    }];
    let request = serde_json::to_string(&changes).map_err(invalid)?;
    let connection = zbus::Connection::session().await?;
    ProfileProxy::new(&connection)
        .await?
        .apply(&request)
        .await?;
    Ok(())
}

pub async fn follow(mut update: impl FnMut(Setup)) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let profile = ProfileProxy::new(&connection).await?;
    let mut changes = profile.receive_changed().await?;
    loop {
        let setup = profile.setup().await?;
        update(serde_json::from_str(&setup).map_err(invalid)?);
        if changes.next().await.is_none() {
            return Err(zbus::Error::Failure(
                "The profile service has stopped.".into(),
            ));
        }
    }
}

/// An app or service follows just its own part of the selected profile. Listening
/// starts before the first read, including for a restart of the profile service.
pub struct Section {
    app: &'static str,
    profile: ProfileProxy<'static>,
    changes: crate::ChangedStream,
    owners: zbus::proxy::OwnerChangedStream<'static>,
}

impl Section {
    pub async fn subscribe(bus: &zbus::Connection, app: &'static str) -> zbus::Result<Self> {
        let profile = ProfileProxy::new(bus).await?;
        let owners = profile.inner().receive_owner_changed().await?;
        let changes = profile.receive_changed().await?;
        Ok(Self {
            app,
            profile,
            changes,
            owners,
        })
    }

    /// The initial choices, or a fresh copy after [Self::changed]. If the
    /// profile isn't ready yet, keep listening for its arrival.
    pub async fn read(&self) -> zbus::Result<Snapshot> {
        let (target, json) = self.profile.preferences(self.app).await?;
        Ok(Snapshot {
            app: self.app,
            profile: self.profile.clone(),
            target,
            value: serde_json::from_str(&json).map_err(invalid)?,
        })
    }

    /// Also look again if another profile was selected with the same settings.
    /// An edit then needs the new profile's token.
    pub async fn changed(&mut self) -> zbus::Result<()> {
        use futures_util::future::{Either, select};
        match select(self.changes.next(), self.owners.next()).await {
            Either::Left((Some(_), _)) | Either::Right((Some(_), _)) => Ok(()),
            _ => Err(zbus::Error::Failure("The session bus has stopped.".into())),
        }
    }
}

/// Keep this with the choices being edited. A late answer must never write
/// to a different computer or a newly selected profile.
#[derive(Clone)]
pub struct Snapshot {
    pub value: serde_json::Value,
    app: &'static str,
    profile: ProfileProxy<'static>,
    target: String,
}

impl Snapshot {
    /// Two complete, equally serialized sets of choices, including the app's
    /// own defaults. The service merges just their differences under its lock.
    pub async fn apply<T: Serialize>(&self, before: &T, after: &T) -> zbus::Result<()> {
        let before = serde_json::to_string(before).map_err(invalid)?;
        let after = serde_json::to_string(after).map_err(invalid)?;
        self.profile
            .apply_preferences(self.app, &self.target, &before, &after)
            .await
    }
}
