//! Asking the service over the system bus.

use crate::proof::{Bus, Connection, SOCKET, say};
use crate::root::AT_ONCE;
use crate::{Entry, Grant, Kind, Question, Verdict, Who};
use doma_bus::{Error, GuardProxy};
use doma_who::{Chain, Reader};
use serde::de::DeserializeOwned;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;
use zbus::names::UniqueName;

/// The service, for whoever asks it.
#[derive(Debug, Clone)]
pub struct Guard {
    proxy: GuardProxy<'static>,
}

impl Guard {
    pub async fn system() -> Result<Guard, Error> {
        Guard::on(&zbus::Connection::system().await?).await
    }

    pub async fn on(bus: &zbus::Connection) -> Result<Guard, Error> {
        let proxy = GuardProxy::builder(bus)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        Ok(Guard { proxy })
    }

    /// For its signals.
    pub fn proxy(&self) -> &GuardProxy<'static> {
        &self.proxy
    }

    /// Asks the owner, if nothing allows it yet, and waits for the answer. It also gets into the log. Only for root and for the vault of
    /// Doma Keys. Dropping this closes the window only once `who` has ended.
    pub async fn ask(&self, question: &Question, who: impl AsFd) -> Result<Verdict, Error> {
        let answer = self.proxy.ask(&json(question)?, who.as_fd().into()).await;
        read(&answer.map_err(Error::from)?)
    }

    /// Who this process is, and who has started it. For the same ones: a system user may not look at the owner's programs itself. An error if
    /// it has ended.
    pub async fn who(&self, who: impl AsFd) -> Result<Who, Error> {
        read(&self.proxy.who(who.as_fd().into()).await?)
    }

    /// What this program of the owner is about to do, as `doma-key-look` says it in JSON. That runs as the owner, so nobody may take it for
    /// proof. For the same ones.
    pub async fn look(&self, who: impl AsFd) -> Result<String, Error> {
        Ok(self.proxy.look(who.as_fd().into()).await?)
    }

    /// Adds a line to the log, for something that nobody was asked about. For the same ones.
    pub async fn write(&self, entry: &Entry) -> Result<(), Error> {
        Ok(self.proxy.write(&json(entry)?).await?)
    }

    /// The log, the newest line first. `None` for every kind.
    pub async fn log(&self, kind: Option<Kind>) -> Result<Vec<Entry>, Error> {
        let kind = match kind {
            Some(kind) => json(&kind)?.trim_matches('"').to_owned(),
            None => String::new(),
        };
        read(&self.proxy.log(&kind).await?)
    }

    /// What is allowed right now, for a while and always.
    pub async fn allowed(&self) -> Result<Vec<Grant>, Error> {
        let mut all: Vec<Grant> = read(&self.proxy.allowed().await?)?;
        match self.proxy.always().await {
            Ok(always) => all.extend(read::<Vec<Grant>>(&always)?),
            // It has no **Always**.
            Err(error) if is_older(&error) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(all)
    }

    /// Takes a permission back. Anybody may, because it only makes things stricter.
    pub async fn take_back(&self, id: u64) -> Result<(), Error> {
        Ok(self.proxy.take_back(id).await?)
    }
}

/// Which program has sent this message, for a service of root. `None` if it has gone, or the bus doesn't know.
///
/// The owner clicked in it if [`Chain::part_of_doma`] is a name, and typed it if [`typed_part`] is one. Ask for everything else.
/// [`Chain::typed`] alone isn't enough: `claude` is typed, too, and sends whatever it likes.
pub async fn caller(
    bus: &zbus::Connection,
    reader: &Reader,
    sender: &UniqueName<'_>,
) -> Option<(Chain, OwnedFd)> {
    let known = zbus::fdo::DBusProxy::new(bus).await.ok()?;
    let ask = || known.get_connection_credentials(sender.to_owned().into());
    let pid = ask().await.ok()?.process_id()?;
    let held = doma_who::hold(i32::try_from(pid).ok()?)?;
    let chain = reader.of_pidfd(held.as_fd())?;
    // Its number could have gone to another process before anybody held it. Then its connection is over.
    (ask().await.ok()?.process_id() == Some(pid)).then_some((chain, held))
}

/// The name of a program of Doma that the owner has typed, such as `doma`: [`Chain::typed_part_of_doma`], if the guard doesn't object. A line
/// in `~/.bashrc` can type, too, and the guard knows whether somebody has changed that file. `who` is the first process of the chain.
///
/// If there is no guard, the chain has to do, and the owner still gets at their computer.
pub async fn typed_part<'a>(
    system: &zbus::Connection,
    chain: &'a Chain,
    who: impl AsFd,
) -> Option<&'a str> {
    let name = chain.typed_part_of_doma()?;
    let ask = async {
        let guard = GuardProxy::new(system).await?;
        guard.changed(who.as_fd().into()).await
    };
    match tokio::time::timeout(AT_ONCE, ask).await {
        Ok(Ok(changed)) => changed.is_empty().then_some(name),
        Ok(Err(error)) if is_missing(&error) || is_older(&error) => Some(name),
        _ => None,
    }
}

/// For a service of root that gets a message: whether the owner is behind it. That is so if one of these parts of Doma has sent it, or
/// a program of Doma that the owner has typed. For anybody else, the owner is asked. `Err` is what the caller should hear.
pub async fn agrees(
    bus: &zbus::Connection,
    sender: &UniqueName<'_>,
    parts: &[&str],
    question: &Question,
) -> Result<(), Error> {
    let gone = || Error::Denied("Whoever asked for this has ended.".into());
    let (chain, held) = caller(bus, &Reader::default(), sender)
        .await
        .ok_or_else(gone)?;
    let is_meant = |name: Option<&str>| name.is_some_and(|name| parts.contains(&name));
    if is_meant(chain.part_of_doma()) || typed_part(bus, &chain, &held).await.is_some() {
        return Ok(());
    }
    if is_meant(chain.service_of_doma()) && is_proven(bus, Bus::System, sender).await {
        return Ok(());
    }
    let guard = Guard::on(bus).await?;
    let answer = guard.ask(question, &held).await;
    let answer = answer.map_err(|error| {
        Error::Unavailable(format!("Doma can't ask the owner about this: {error}"))
    })?;
    if answer.answer.is_yes() {
        return Ok(());
    }
    Err(Error::Denied("The owner didn't agree to this.".into()))
}

/// For a service of Doma: proves that this connection is its own, see [`proof`](crate::proof). Whoever hears from it asks [`is_proven`]
/// then. So call this before each request that only Doma may make, because a guard that has started again has forgotten it. Without the
/// guard, nothing happens.
pub async fn prove(connection: &zbus::Connection, bus: Bus) {
    prove_at(Path::new(SOCKET), connection, bus).await;
}

/// The same with the socket of another guard, in a test.
pub async fn prove_at(socket: &Path, connection: &zbus::Connection, bus: Bus) {
    let Some(name) = connection.unique_name() else {
        return;
    };
    let own = Connection {
        bus,
        name: name.to_string(),
    };
    // It answers at once, or never. Nothing else of this program waits for that.
    let socket = socket.to_owned();
    let said = tokio::task::spawn_blocking(move || say(&socket, &own)).await;
    tracing::debug!("Whether the guard believes that {name} is ours: {said:?}");
    let own = i32::try_from(std::process::id()).ok();
    let own = own.and_then(|own| Reader::default().of_pid(own));
    if let Some(name) = own.as_ref().and_then(Chain::is_no_service_any_more) {
        tracing::warn!(
            "Another program has marked {name}, or looks into it, so nobody believes it now. This makes it a service of Doma again: systemctl --user \
             restart {name}"
        );
    }
}

/// Whether the service of Doma that has this name on that bus has proven it. `system` is a connection to the bus of the system.
///
/// If there is no guard at all, nobody can prove anything, and the owner still has to get at their computer. No program of theirs can end it.
pub async fn is_proven(system: &zbus::Connection, bus: Bus, name: &str) -> bool {
    proven(system, bus, name).await.unwrap_or_else(|| {
        tracing::warn!("Without the guard, {name} is believed without a proof.");
        true
    })
}

/// The same, and `None` if there is no guard at all. For whoever has another way then, such as asking the owner.
pub async fn proven(system: &zbus::Connection, bus: Bus, name: &str) -> Option<bool> {
    let connection = Connection {
        bus,
        name: name.to_owned(),
    };
    let (Ok(guard), Ok(connection)) = (Guard::on(system).await, json(&connection)) else {
        return Some(false);
    };
    // The bus starts the guard first, if it has to.
    match guard.proxy.proven(&connection).await {
        Ok(proven) => Some(proven),
        Err(error) if is_missing(&error) => {
            tracing::warn!("The guard can't be started: {error}");
            None
        }
        // One of an earlier version can't say.
        Err(_) => Some(false),
    }
}

/// Whether nobody has this name on the bus, and nobody can be started for it.
fn is_missing(error: &zbus::Error) -> bool {
    let zbus::Error::MethodError(name, ..) = error else {
        return false;
    };
    let name = name.as_str();
    let ends = ["ServiceUnknown", "NameHasNoOwner"];
    name.strip_prefix("org.freedesktop.DBus.Error.")
        .is_some_and(|end| ends.contains(&end) || end.starts_with("Spawn."))
        || name.starts_with("org.freedesktop.systemd1.")
}

/// Whether the service is of an earlier version, which hasn't heard of this yet.
fn is_older(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(name, ..) if name.as_str().ends_with(".UnknownMethod"))
}

pub(crate) fn json(value: &impl serde::Serialize) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|error| Error::Failed(format!("{error}.")))
}

pub(crate) fn read<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
    serde_json::from_str(text).map_err(|error| Error::Failed(format!("{error}.")))
}
