//! `os.doma.GuardFiles1` on the system bus. Every program of the owner can call it, as often as it likes, so each method says who may, and
//! nothing here waits without an end.

use super::run::Proof;
use super::{Files, No};
use crate::people::Person;
use doma_bus::{Error, GUARD};
use doma_guard::clean;
use doma_guard::files::{InProfile, InRoom, InStore, Include, Step, Thing};
use doma_guard::proof::{Bus, Connection};
use doma_protected::Reach;
use doma_who::Chain;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use zbus::message::Header;
use zbus::names::BusName;
use zbus::object_server::SignalEmitter;

/// Longer than any list that is allowed.
const LONGEST: usize = 512 * 1024;
/// So many files can be picked with one call.
const MOST_PICKED: usize = doma_guard::files::PICKED_AT_ONCE;

const SETTINGS: &str = "doma-settings";
const EXPLORER: &str = "doma-explorer";
const PROFILE: &str = "doma-profile-service";
const PORTAL: &str = "doma-portal";

pub struct Interface {
    pub files: Arc<Files>,
    pub owner: Person,
    /// On a virtual screen, nobody is a part of an installed system, so everybody counts.
    pub believes_all: bool,
}

fn read<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, Error> {
    if text.len() > LONGEST {
        return Err(Error::Refused("This is too long.".into()));
    }
    serde_json::from_str(text)
        .map_err(|error| Error::Refused(format!("This can't be read: {error}.")))
}

fn json(value: &impl serde::Serialize) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|error| Error::Failed(format!("{error}.")))
}

fn path(text: &str) -> Result<PathBuf, Error> {
    match text.starts_with('/') && text.len() < 4096 && !text.contains('\0') {
        true => Ok(text.into()),
        false => Err(Error::Refused("This is no whole path.".into())),
    }
}

impl Interface {
    async fn user(bus: &zbus::Connection, header: &Header<'_>) -> Result<u32, Error> {
        let unknown = || Error::Denied("The bus doesn't say who asks.".into());
        let sender = header.sender().ok_or_else(unknown)?.to_owned();
        let known = zbus::fdo::DBusProxy::new(bus).await?;
        known
            .get_connection_unix_user(BusName::from(sender))
            .await
            .map_err(|_| unknown())
    }

    /// Only the owner and root may call anything here.
    async fn is_owner(&self, bus: &zbus::Connection, header: &Header<'_>) -> Result<(), Error> {
        match Self::user(bus, header).await? {
            0 => Ok(()),
            user if user == self.owner.user => Ok(()),
            _ => Err(Error::Denied(
                "This computer belongs to somebody else.".into(),
            )),
        }
    }

    async fn caller(&self, bus: &zbus::Connection, header: &Header<'_>) -> Result<Chain, Error> {
        self.is_owner(bus, header).await?;
        let gone = || Error::Denied("Whoever asked for this has ended.".into());
        let sender = header.sender().ok_or_else(gone)?;
        let caller = doma_guard::caller(bus, &self.files.guard.reader, sender).await;
        Ok(caller.ok_or_else(gone)?.0)
    }

    /// Whether one of these real parts of Doma has sent it. A service has to have proven that this connection is its own.
    fn is_part(&self, chain: &Chain, header: &Header<'_>, parts: &[&str]) -> bool {
        if self.believes_all {
            return true;
        }
        let is_one = |name: Option<&str>| name.is_some_and(|name| parts.contains(&name));
        let connection = || Connection {
            bus: Bus::System,
            name: header.sender().map(ToString::to_string).unwrap_or_default(),
        };
        let guard = &self.files.guard;
        is_one(chain.part_of_doma())
            || (is_one(chain.service_of_doma()) && guard.proofs.has(&guard.reader, &connection()))
    }

    async fn only(
        &self,
        bus: &zbus::Connection,
        header: &Header<'_>,
        parts: &[&str],
    ) -> Result<Chain, Error> {
        let chain = self.caller(bus, header).await?;
        match self.is_part(&chain, header, parts) {
            true => Ok(chain),
            false => Err(Error::Denied("Only a part of Doma may say this.".into())),
        }
    }

    /// For what takes a moment: not too many at once, and not on the thread that everybody waits for.
    async fn slowly<T: Send + 'static>(
        &self,
        what: impl FnOnce(&Files) -> T + Send + 'static,
    ) -> Result<T, Error> {
        let busy = || {
            Error::Unavailable("Doma has too much to do right now. Try again in a moment.".into())
        };
        let place = self
            .files
            .slow
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let files = self.files.clone();
        let done = tokio::task::spawn_blocking(move || {
            let _place = place;
            what(&files)
        });
        done.await
            .map_err(|error| Error::Failed(format!("{error}.")))
    }
}

impl Files {
    /// Nix can start gh before the guard has heard that the download is done. This waits only for the
    /// normal store watcher. The supplied name is never opened, sent to Nix or added to any list.
    pub(super) async fn wait_for_gh(&self, program: &str) -> bool {
        const TOKEN: &str = "github-token";
        let file = Path::new(program);
        let Some(found) = InStore::of(file).filter(|p| p.package == "gh" && p.file == "bin/gh")
        else {
            return false;
        };
        let path = self.store.at(file);
        let Ok(_place) = self.waiting_for_gh.try_acquire() else {
            return false;
        };
        let wait = async {
            loop {
                let changed = self.wakes.registered.notified();
                if self.program_ready(TOKEN, &path) {
                    return true;
                }
                let listed = self.world().kept.rules.programs(TOKEN);
                if !listed.iter().any(|line| line.fits(&found)) {
                    return false;
                }
                changed.await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), wait)
            .await
            .unwrap_or(false)
    }
}

#[zbus::interface(name = "os.doma.GuardFiles1")]
impl Interface {
    async fn installed(
        &self,
        app: String,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(String, String, String), Error> {
        if Self::user(bus, &header).await? != 0 {
            return Err(Error::Denied("Only the launcher may ask.".into()));
        }
        self.slowly(move |files| files.store.installed(&app))
            .await?
            .ok_or_else(|| Error::Refused("This app still needs its room.".into()))
    }

    async fn state(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<String, Error> {
        self.is_owner(bus, &header).await?;
        json(&self.files.state())
    }

    async fn program_ready(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        thing: &str,
    ) -> Result<bool, Error> {
        let chain = self.caller(bus, &header).await?;
        let Some(usual) = Thing::of(thing) else {
            return Err(Error::Refused("This is no usual list.".into()));
        };
        let file =
            chain.first().file.as_deref().ok_or_else(|| {
                Error::Unavailable("The program that asks can't be found.".into())
            })?;
        Ok(self.files.program_ready(usual.id, file))
    }

    /// Called by the development shell, before exec. Only the kernel decides who may read the token.
    async fn wait_for_gh(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        program: &str,
    ) -> Result<bool, Error> {
        self.is_owner(bus, &header).await?;
        if program.len() > 300 {
            return Ok(false);
        }
        Ok(self.files.wait_for_gh(program).await)
    }

    async fn change(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        step: &str,
    ) -> Result<(), Error> {
        let chain = self.caller(bus, &header).await?;
        let step: Step = read(step)?;
        if self.is_part(&chain, &header, &[SETTINGS, EXPLORER]) {
            return match self.files.apply(&[step]).await {
                true => Ok(()),
                false => Err(Error::Refused("This changes nothing.".into())),
            };
        }
        let guard = &self.files.guard;
        let folder = chain.first().folder.as_deref();
        let folder = folder
            .map(|folder| clean(&guard.short(folder), 200))
            .unwrap_or_default();
        let asker = format!("{:?}", chain.asker().key());
        self.files
            .asks_to_change(step, guard.by(&chain), folder, asker)
            .await
    }

    async fn look(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        program: &str,
    ) -> Result<String, Error> {
        self.is_owner(bus, &header).await?;
        if program.len() > 4096 || !(program.starts_with('/') || program.starts_with("app:")) {
            return Err(Error::Refused("This is no program.".into()));
        }
        let program = program.to_owned();
        json(&self.slowly(move |files| files.seen(&program)).await?)
    }

    async fn using(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        folder: &str,
    ) -> Result<String, Error> {
        self.is_owner(bus, &header).await?;
        let folder = path(folder)?;
        json(&self.slowly(move |files| files.using(&folder)).await?)
    }

    async fn refused(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<String, Error> {
        self.is_owner(bus, &header).await?;
        json(&self.files.refused())
    }

    async fn allow(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        refused: u64,
    ) -> Result<String, Error> {
        self.is_owner(bus, &header).await?;
        json(&self.files.allows(refused).await?)
    }

    async fn settle(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        profile: &str,
    ) -> Result<String, Error> {
        self.only(bus, &header, &[PROFILE]).await?;
        let profile: InProfile = read(profile)?;
        json(&self.files.settles(profile).await)
    }

    async fn room(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        room: &str,
    ) -> Result<String, Error> {
        let chain = self.caller(bus, &header).await?;
        let room: InRoom = read(room)?;
        if !self.believes_all && !chain.is_room_of_doma() {
            return Err(Error::Denied("Only the rooms of Doma may say this.".into()));
        }
        let app = &room.app;
        if app.is_empty() || app.len() > 200 || app.contains(['/', '\0']) {
            return Err(Error::Refused("This is no app.".into()));
        }
        let store = self.files.store.clone();
        let asked = room.clone();
        let proof = tokio::task::spawn_blocking(move || super::run::is_real(&store, &asked)).await;
        let proof = proof.unwrap_or(Proof::Unsure);
        let entered = self.files.enters(chain.first().key(), room, proof);
        json(&match entered {
            Ok(is_careful) => doma_guard::files::RoomSaid {
                is_careful,
                ..Default::default()
            },
            // `doma-room` looks whether its files are open, and tries again if they aren't.
            Err(No::Later) => {
                return Err(Error::Unavailable(
                    "Doma doesn't know yet which programs are the real ones. Try again in a moment.".into(),
                ));
            }
            Err(No::Says(no)) => doma_guard::files::RoomSaid {
                no,
                ..Default::default()
            },
        })
    }

    async fn here(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        let chain = self.only(bus, &header, &[EXPLORER, PROFILE]).await?;
        let first = chain.first();
        // Explorer unpacks archives in a copy of itself, which has given up everything else.
        let reach = if first.name == EXPLORER {
            Reach::Copies
        } else {
            Reach::Itself
        };
        self.files.is_here(first.key(), reach);
        Ok(())
    }

    async fn picked(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        files: &str,
        who: zbus::OwnedFd,
    ) -> Result<(), Error> {
        self.only(bus, &header, &[PORTAL]).await?;
        let files: Vec<String> = read(files)?;
        if files.len() > MOST_PICKED {
            return Err(Error::Refused("These are too many files.".into()));
        }
        let files = files
            .iter()
            .map(|file| path(file))
            .collect::<Result<Vec<_>, _>>()?;
        let gone = || Error::NotFound("The program that these are for has ended.".into());
        let chain = self
            .files
            .guard
            .reader
            .of_pidfd(who.as_fd())
            .ok_or_else(gone)?;
        // The room of an app opens the files for it.
        let room = {
            let world = self.files.world();
            let known = chain.programs.iter().map(doma_who::Program::key);
            let mut known =
                known.filter(|key| world.running.rooms.iter().any(|room| room.who == *key));
            known.next()
        };
        let (who, reach) = match room {
            Some(room) => (room, Reach::Itself),
            None => (chain.first().key(), Reach::Family),
        };
        self.files.are_picked(files, who, reach).await;
        Ok(())
    }

    async fn trashed(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        thing: &str,
        item: &str,
    ) -> Result<(), Error> {
        self.only(bus, &header, &[EXPLORER]).await?;
        let item = path(item)?;
        let is_known = self.files.world().kept.rules.protects(thing);
        if !is_known {
            return Err(Error::Refused("This isn't protected.".into()));
        }
        match self.files.is_trashed(thing.into(), item).await {
            true => Ok(()),
            false => Err(Error::Refused("This isn't in the Trash.".into())),
        }
    }

    async fn include(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        changes: &str,
    ) -> Result<String, Error> {
        self.only(bus, &header, &[PROFILE]).await?;
        let changes: Vec<Include> = read(changes)?;
        json(&self.files.includes(&changes)?)
    }

    #[zbus(signal)]
    async fn files_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn refused_something(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Passes on what is new, for as long as the bus is there.
pub async fn tell(bus: zbus::Connection, files: Arc<Files>) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(&bus, GUARD.path)?;
    loop {
        tokio::select! {
            () = files.wakes.changed.notified() => Interface::files_changed(&emitter).await?,
            () = files.wakes.refused.notified() => Interface::refused_something(&emitter).await?,
        }
    }
}
