//! What is left to do after an import: the file with all the passwords in it, and two add-ons in Firefox.

use super::files::{self, Same};
use doma_bus::{ProfileProxy, SessionProxy};
use doma_profile::{Change, Computers};
use std::path::PathBuf;
use std::time::Duration;
use zbus::Connection;

/// Somebody may have to be asked, if the profile service doesn't know this window.
const PATIENCE: Duration = Duration::from_secs(120);

/// Each `Err` is a sentence.
pub struct Finished {
    pub file: Result<(), String>,
    pub setting: Result<(), String>,
}

/// Deletes the file if there is one, and keeps Doma Keys out of Firefox if somebody wants that for now. Then **Your changes** opens, because
/// that setting counts after the next activation.
pub async fn finish(file: Option<(PathBuf, Same)>, stays_out: bool) -> Finished {
    let delete = tokio::task::spawn_blocking(move || match file {
        Some((path, same)) => files::delete(&path, same),
        None => Ok(()),
    });
    Finished {
        file: delete
            .await
            .unwrap_or_else(|_| Err("This file can't be deleted.".into())),
        setting: match stays_out {
            true => turn_off().await,
            false => Ok(()),
        },
    }
}

/// The setting `keys.firefox`, on all computers of the owner, because the profile is the same.
fn change() -> Change {
    Change::Set {
        key: "keys.firefox".into(),
        value: false.into(),
        computers: Computers::All,
    }
}

async fn turn_off() -> Result<(), String> {
    let work = async {
        let changes = serde_json::to_string(&[change()]).unwrap_or_default();
        let bus = Connection::session().await?;
        // This window can't be looked into, so only the guard can say to the profile service that it is Doma's own.
        doma_guard::prove(&bus, doma_guard::proof::Bus::Session).await;
        ProfileProxy::new(&bus).await?.apply(&changes).await?;
        // It counts after the next activation, and that is where somebody does it.
        if let Err(error) = SessionProxy::new(&bus)
            .await?
            .open("changes", &[], "")
            .await
        {
            tracing::warn!("Your changes didn't open: {error}");
        }
        Ok(())
    };
    match tokio::time::timeout(PATIENCE, work).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(zbus::Error::MethodError(_, Some(why), _))) => {
            Err(format!("Your profile wasn't changed: {why}"))
        }
        Ok(Err(error)) => {
            tracing::warn!("{error}");
            Err("Your profile wasn't changed, because a part of Doma isn't running.".into())
        }
        Err(_) => Err("Your profile wasn't changed, because its service doesn't answer.".into()),
    }
}
