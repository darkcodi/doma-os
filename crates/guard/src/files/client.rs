//! Asking the guard about protected files, over the system bus.
//!
//! An older guard doesn't know this, and one that is gone doesn't answer. Both are errors. **They don't mean that nothing is protected:** the
//! kernel goes on without the guard. Nobody waits longer than [`PATIENCE`] for it, except where the owner is asked meanwhile.

use super::{
    InProfile, InRoom, Include, Included, PICKED_AT_ONCE, Refused, RoomSaid, Seen, Settled, State,
    Step,
};
use crate::Verdict;
use crate::client::{json, prove, read};
use crate::proof::Bus;
use doma_bus::{Error, GuardFilesProxy};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// So long a guard that hangs can hold up somebody else. It is gone for less than a second when it is replaced.
pub const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Files {
    proxy: GuardFilesProxy<'static>,
}

/// [`State::closed`], or `None` if the guard doesn't answer. For programs that ask this one thing and then go through all files of the owner.
pub async fn closed(home: &Path) -> Option<Vec<PathBuf>> {
    let state = async { Files::system().await?.state().await };
    let state = tokio::time::timeout(PATIENCE, state).await.ok()?;
    let state = state.map_err(|error| tracing::warn!("Nobody says what is protected: {error}"));
    Some(state.ok()?.closed(home))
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

async fn soon<T>(answer: impl Future<Output = zbus::Result<T>>) -> Result<T, Error> {
    match tokio::time::timeout(PATIENCE, answer).await {
        Ok(answer) => Ok(answer?),
        Err(_) => Err(Error::Timeout(
            "Doma's protection isn't answering. Try again in a moment.".into(),
        )),
    }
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

    /// A service that systemd has started has to prove that this connection is its own, or the guard believes nothing that only Doma may say.
    async fn prove(&self) {
        prove(self.proxy.inner().connection(), Bus::System).await;
    }

    /// For its signals: `receive_files_changed` for [`Files::state`], and `receive_refused_something` for [`Files::refused`].
    pub fn proxy(&self) -> &GuardFilesProxy<'static> {
        &self.proxy
    }

    pub async fn state(&self) -> Result<State, Error> {
        read(&soon(self.proxy.state()).await?)
    }

    /// Changes the list. From Control Panel and Explorer it counts at once. For everybody else, the guard asks the owner first, and this waits.
    pub async fn change(&self, step: &Step) -> Result<(), Error> {
        Ok(self.proxy.change(&json(step)?).await?)
    }

    /// What a program is, and whether it can be allowed for good. Takes its whole path, or `app:` and the ID of an app from Flathub or a
    /// download. A script that only starts an app stands for all programs of its package.
    pub async fn look(&self, program: &str) -> Result<Seen, Error> {
        read(&soon(self.proxy.look(program)).await?)
    }

    /// The programs that have something open in a folder right now. They would be refused the next time.
    pub async fn using(&self, folder: &Path) -> Result<Vec<Seen>, Error> {
        read(&soon(self.proxy.using(text(folder)?)).await?)
    }

    /// What was refused lately, the newest first.
    pub async fn refused(&self) -> Result<Vec<Refused>, Error> {
        read(&soon(self.proxy.refused()).await?)
    }

    /// **Allow** of the balloon: the guard asks how far that goes, in a window of its own, and does it. The same window offers what else this
    /// program was refused lately. Waits for the answer.
    pub async fn allow(&self, refused: u64) -> Result<Verdict, Error> {
        read(&self.proxy.allow(refused).await?)
    }

    /// Brings the list of the profile and this one together. Only for the profile service, at its start, when the file has changed and after
    /// `files_changed`. What opens nothing counts at once. For the rest the owner is asked, but **this never waits for that:** it says
    /// [`Settled::waits`], and `files_changed` comes when they have answered.
    ///
    /// If it doesn't wait, write what comes back into the profile. **Then call it once more,** but only if that was really written, so that the
    /// guard knows that the profile has it. Without that, the next look would take it for a wish of the profile.
    pub async fn settle(&self, profile: &InProfile) -> Result<Settled, Error> {
        self.prove().await;
        read(&soon(self.proxy.settle(&json(profile)?)).await?)
    }

    /// What the guard remembers about protected files in the owner's repository, after these changes of it. Without any, it only says it. Only for
    /// the profile service.
    pub async fn include(&self, changes: &[Include]) -> Result<Included, Error> {
        self.prove().await;
        read(&soon(self.proxy.include(&json(&changes)?)).await?)
    }

    /// Says what starts in a room, before the room is made. Only for `doma-room`, and also while nothing is protected: it can be turned on
    /// while the app runs. `services/room` says what to do without an answer.
    pub async fn room(&self, room: &InRoom) -> Result<RoomSaid, Error> {
        read(&soon(self.proxy.room(&json(room)?)).await?)
    }

    /// Says that a part of Doma is here that acts only for the owner: Explorer and the profile service. They may open everything from now on,
    /// and what they start may not.
    pub async fn here(&self) -> Result<(), Error> {
        self.prove().await;
        soon(self.proxy.here()).await
    }

    /// The owner has picked these files in Doma's file dialog, for this process. It may open them until it ends, and so may its room if it is
    /// in one. Only for `doma-portal`, before the app hears of them. Files that aren't there yet and folders are left out: for those, the app
    /// has to be on the list.
    ///
    /// However many there are, it says as many of them as it can. An error is about the first one that it couldn't.
    pub async fn picked(&self, files: &[PathBuf], who: impl AsFd) -> Result<(), Error> {
        self.prove().await;
        let mut done = Ok(());
        let mut names: Vec<&str> = Vec::new();
        for file in files {
            match text(file) {
                Ok(name) => names.push(name),
                Err(odd) => done = done.and(Err(odd)),
            }
        }
        for some in names.chunks(PICKED_AT_ONCE) {
            let said = soon(self.proxy.picked(&json(&some)?, who.as_fd().into())).await;
            done = done.and(said);
        }
        done
    }

    /// Something from a protected folder is in the Trash now, and stays protected there with the same list. `thing` is what
    /// [`super::Rules::thing_of`] said about its old place, and `item` its whole path in the Trash. Only for Explorer.
    pub async fn trashed(&self, thing: &str, item: &Path) -> Result<(), Error> {
        soon(self.proxy.trashed(thing, text(item)?)).await
    }

    /// The same for all that went there at once. Goes on after a problem, because that is no reason to leave the others open, and returns which
    /// ones it couldn't say.
    pub async fn all_trashed(&self, all: &[(String, PathBuf)]) -> Vec<(PathBuf, Error)> {
        let mut problems = Vec::new();
        for (thing, item) in all {
            if let Err(error) = self.trashed(thing, item).await {
                problems.push((item.clone(), error));
            }
        }
        problems
    }
}
