//! App preferences travel through the same profile writer as Control Panel.
//! Listen before reading so a profile change during startup cannot be missed.

use crate::ProfileProxy;
use doma_profile::{Change, Computers, Setup};
use futures_util::StreamExt;
use serde::Serialize;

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
