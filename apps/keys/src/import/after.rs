//! What is left to do after an import: the file with all the passwords in it, and two add-ons in Firefox.

use super::files::{self, Same};
use doma_bus::ProfileProxy;
use doma_profile::{Change, Computers};
use std::path::PathBuf;
use std::time::Duration;
use zbus::Connection;

const SOON: Duration = Duration::from_secs(20);

/// Each `Err` is a sentence.
pub struct Finished {
    pub file: Result<(), String>,
    pub setting: Result<(), String>,
}

/// Deletes the file if there is one, and keeps Doma Keys out of Firefox if somebody wants that for now.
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
        ProfileProxy::new(&bus).await?.apply(&changes).await
    };
    match tokio::time::timeout(SOON, work).await {
        Ok(Ok(_)) => Ok(()),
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
