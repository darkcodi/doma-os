//! `os.doma.Guard1` on the system bus. Anybody can call it, so each method says who may.

use crate::guard::{Guard, describe, launch};

use crate::look;
use crate::people::Person;
use doma_bus::{Error, GUARD};
use doma_guard::proof::Connection;
use doma_guard::{Entry, Kind, Launch, Question};
use doma_starts::shells::sentence;
use std::os::fd::AsFd;
use std::sync::Arc;
use zbus::message::Header;
use zbus::names::BusName;
use zbus::object_server::SignalEmitter;

/// Longer than any question or entry of Doma.
const LONGEST: usize = 64 * 1024;

pub struct Interface {
    pub guard: Arc<Guard>,
    /// Who may ask and write: root, and the vault of Doma Keys.
    pub askers: Vec<u32>,
    /// Who may read: the owner.
    pub owner: Person,
    /// Whether other programs run as the owner, and not as whoever runs this.
    pub is_root: bool,
}

impl Interface {
    /// The user who sent this. The bus knows it from the kernel.
    async fn user(bus: &zbus::Connection, header: &Header<'_>) -> Result<u32, Error> {
        let unknown = || Error::Denied("The bus doesn't say who asks.".into());
        let sender = header.sender().ok_or_else(unknown)?.to_owned();
        let known = zbus::fdo::DBusProxy::new(bus).await?;
        let user = known.get_connection_unix_user(BusName::from(sender)).await;
        user.map_err(|_| unknown())
    }

    async fn is_asker(&self, bus: &zbus::Connection, header: &Header<'_>) -> Result<(), Error> {
        if self.askers.contains(&Self::user(bus, header).await?) {
            return Ok(());
        }
        Err(Error::Denied(
            "Only programs that run as root, and Doma Keys, ask here.".into(),
        ))
    }

    async fn is_reader(&self, bus: &zbus::Connection, header: &Header<'_>) -> Result<(), Error> {
        let user = Self::user(bus, header).await?;
        if user == self.owner.user || self.askers.contains(&user) {
            return Ok(());
        }
        Err(Error::Denied(
            "This computer belongs to somebody else.".into(),
        ))
    }

    /// Whether a real part of Doma has sent this, or `doma` that the owner has typed. Some lines are only for the owner, and not for each of
    /// their programs.
    async fn speaks_for_the_owner(&self, bus: &zbus::Connection, header: &Header<'_>) -> bool {
        let Some(sender) = header.sender() else {
            return false;
        };
        if Self::user(bus, header)
            .await
            .is_ok_and(|user| self.askers.contains(&user))
        {
            return true;
        }
        let caller = doma_guard::caller(bus, &self.guard.reader, sender).await;
        let Some((chain, _)) = caller else {
            return false;
        };
        chain.part_of_doma().is_some()
            || chain.typed_part_of_doma().is_some() && self.guard.changes(&chain).await.is_empty()
    }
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

#[zbus::interface(name = "os.doma.Guard1")]
impl Interface {
    async fn ask(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        question: &str,
        who: zbus::OwnedFd,
    ) -> Result<String, Error> {
        self.is_asker(bus, &header).await?;
        let question: Question = read(question)?;
        if let Some(Launch::Managed { user, .. }) = &question.launch
            && *user != self.owner.user
        {
            return Err(Error::Denied(
                "This computer belongs to somebody else.".into(),
            ));
        }
        json(&self.guard.ask_for(&question, who.into()).await)
    }

    async fn write(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        entry: &str,
    ) -> Result<(), Error> {
        self.is_asker(bus, &header).await?;
        let entry: Entry = read(entry)?;
        self.guard.write(entry);
        Ok(())
    }

    async fn who(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        who: zbus::OwnedFd,
    ) -> Result<String, Error> {
        self.is_asker(bus, &header).await?;
        let reader = &self.guard.reader;
        let chain = reader.of_pidfd(who.as_fd());
        let chain = chain.ok_or_else(|| Error::NotFound("This program has ended.".into()))?;
        let launch = launch(who.as_fd(), &chain)
            .ok_or_else(|| Error::Denied("The launch couldn't be verified.".into()))?;
        if matches!(&launch, Launch::Managed { user, .. } if *user != self.owner.user) {
            return Err(Error::Denied(
                "This computer belongs to somebody else.".into(),
            ));
        }
        let unit = reader.unit(chain.first().pid);
        let mut who = describe(&chain, unit);
        who.launched(launch);
        if matches!(who.launch, Some(Launch::Managed { .. })) {
            return json(&who);
        }
        let changes = self.guard.changes(&chain).await;
        if !changes.is_empty() {
            who.has_changed(sentence(&changes));
        }
        json(&who)
    }

    async fn changed(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        who: zbus::OwnedFd,
    ) -> Result<String, Error> {
        self.is_reader(bus, &header).await?;
        let chain = self.guard.reader.of_pidfd(who.as_fd());
        let chain = chain.ok_or_else(|| Error::NotFound("This program has ended.".into()))?;
        Ok(sentence(&self.guard.changes(&chain).await))
    }

    async fn proven(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        connection: &str,
    ) -> Result<bool, Error> {
        self.is_reader(bus, &header).await?;
        let connection: Connection = read(connection)?;
        Ok(self.guard.proofs.has(&self.guard.reader, &connection))
    }

    async fn look(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        who: zbus::OwnedFd,
    ) -> Result<String, Error> {
        self.is_asker(bus, &header).await?;
        // The helper runs outside the caller's restrictions and reads its
        // Git and SSH settings. Never start it for a managed caller.
        if !matches!(doma_launch_proof::registered(who.as_fd()), Ok(None)) {
            return Err(Error::Denied("This program can't ask for a lookup.".into()));
        }
        let program = doma_beside::program().map_err(|error| Error::Failed(format!("{error}.")))?;
        let program = program.with_file_name(look::PROGRAM);
        let owner = self.is_root.then_some(&self.owner);
        let said = look::look(&program, owner, who.as_fd()).await;
        said.map_err(Error::Unavailable)
    }

    async fn log(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        kind: &str,
    ) -> Result<String, Error> {
        self.is_reader(bus, &header).await?;
        let kind: Option<Kind> = match kind {
            "" => None,
            kind => Some(read(&format!("{kind:?}"))?),
        };
        let guard = self.guard.clone();
        let owner = self.speaks_for_the_owner(bus, &header).await;
        let read = tokio::task::spawn_blocking(move || guard.log.for_reader(kind, owner)).await;
        let read = read.map_err(|error| Error::Failed(format!("{error}.")))?;
        let read =
            read.map_err(|error| Error::Failed(format!("The log can't be read: {error}.")))?;
        json(&read)
    }

    async fn allowed(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<String, Error> {
        self.is_reader(bus, &header).await?;
        let mut list = self.guard.grants.list();
        if !self.speaks_for_the_owner(bus, &header).await {
            list.retain(|grant| !grant.private);
        }
        json(&list)
    }

    async fn always(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<String, Error> {
        self.is_reader(bus, &header).await?;
        let mut list = self.guard.always.list();
        if !self.speaks_for_the_owner(bus, &header).await {
            list.retain(|grant| !grant.private);
        }
        json(&list)
    }

    async fn take_back(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        id: u64,
    ) -> Result<(), Error> {
        self.is_reader(bus, &header).await?;
        self.guard.grants.take_back(id);
        let guard = self.guard.clone();
        let done = tokio::task::spawn_blocking(move || guard.always.take_back(id)).await;
        let done = done.map_err(std::io::Error::other).flatten();
        done.map_err(|error| Error::Failed(format!("This can come back after a restart: {error}.")))
    }

    /// It says only that there is something new, because everybody on the bus hears it.
    #[zbus(signal)]
    async fn guard_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Passes on that something has changed, for as long as the bus is there.
pub async fn tell(bus: zbus::Connection, guard: Arc<Guard>) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(&bus, GUARD.path)?;
    let mut news = guard.changed.listen();
    while news.changed().await.is_ok() {
        Interface::guard_changed(&emitter).await?;
    }
    Ok(())
}
