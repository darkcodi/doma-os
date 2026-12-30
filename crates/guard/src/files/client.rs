//! Asking the guard about protected files, over the system bus.
//!
//! An older guard doesn't know this, and one that is gone doesn't answer. Both are errors, and then nothing is protected.

use super::{InRoom, Refused, RoomSaid, Rules, Seen, Settled, State, Step};
use crate::Verdict;
use crate::client::{json, read};
use doma_bus::{Error, GuardFilesProxy};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct Files {
    proxy: GuardFilesProxy<'static>,
}

fn text(path: &Path) -> Result<&str, Error> {
    let odd = || {
        Error::Refused(format!(
            "{} has letters that Doma can't read.",
            path.display()
        ))
    };
    path.to_str().ok_or_else(odd)
}

impl Files {
    pub async fn system() -> Result<Files, Error> {
        Files::on(&zbus::Connection::system().await?).await
    }

    pub async fn on(bus: &zbus::Connection) -> Result<Files, Error> {
        let proxy = GuardFilesProxy::builder(bus)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        Ok(Files { proxy })
    }

    /// For its signals: `receive_files_changed` for [`Files::state`], and `receive_refused_something` for [`Files::refused`].
    pub fn proxy(&self) -> &GuardFilesProxy<'static> {
        &self.proxy
    }

    pub async fn state(&self) -> Result<State, Error> {
        read(&self.proxy.state().await?)
    }

    /// Changes the list. From Control Panel and Explorer it counts at once. For everybody else, the guard asks the owner first.
    pub async fn change(&self, step: &Step) -> Result<(), Error> {
        Ok(self.proxy.change(&json(step)?).await?)
    }

    /// What a program is, and whether it can be allowed for good. Takes its whole path, or `app:` and the ID of an app from Flathub or a
    /// download. A script that only starts an app stands for all programs of its package.
    pub async fn look(&self, program: &str) -> Result<Seen, Error> {
        read(&self.proxy.look(program).await?)
    }

    /// The programs that have something open in a folder right now. They would be refused the next time.
    pub async fn using(&self, folder: &Path) -> Result<Vec<Seen>, Error> {
        read(&self.proxy.using(text(folder)?).await?)
    }

    /// What was refused lately, the newest first.
    pub async fn refused(&self) -> Result<Vec<Refused>, Error> {
        read(&self.proxy.refused().await?)
    }

    /// **Allow** of the balloon: the guard asks how far that goes, in a window of its own, and does it. Waits for the answer.
    pub async fn allow(&self, refused: u64) -> Result<Verdict, Error> {
        read(&self.proxy.allow(refused).await?)
    }

    /// Brings the list of the profile and this one together. Only for the profile service, at its start, when the profile has changed and
    /// after `files_changed`. What opens nothing counts at once, and for the rest the owner is asked while this waits.
    ///
    /// Unless the answer still [waits](Settled::waits), the profile gets what comes back. **Then call it once more,** so that the guard knows
    /// that the profile has it. Without that, the next look would take it for a wish of the profile.
    pub async fn settle(&self, profile: &Rules) -> Result<Settled, Error> {
        read(&self.proxy.settle(&json(profile)?).await?)
    }

    /// Says what starts in a room, before the room is made. Only for `doma-room`.
    pub async fn room(&self, room: &InRoom) -> Result<RoomSaid, Error> {
        read(&self.proxy.room(&json(room)?).await?)
    }

    /// Says that a part of Doma is here that acts only for the owner: Explorer and the profile service. They may open everything from now on,
    /// and what they start may not.
    pub async fn here(&self) -> Result<(), Error> {
        Ok(self.proxy.here().await?)
    }
}
