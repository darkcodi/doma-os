//! The passwords of apps, for everything that uses libsecret or speaks to a [Secret Service] itself: Chromium, Electron apps such as
//! Signal and VS Code, `gh`, Git.
//!
//! What another program has saved is there, but locked, in the words of that interface. Whoever wants it unlocked gets a prompt,
//! and that is the window where the owner says yes or no.
//!
//! **It is no wall between two programs of the owner.** The bus belongs to them, too: whoever listens there sees what an app
//! gets that asks for no encryption, such as Chromium.
//!
//! [Secret Service]: https://specifications.freedesktop.org/secret-service/latest/

use crate::vault::{Saved, State, Vault, now};
use oo7::Key;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::wire::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};
use zbus::{Connection, ObjectServer};
use zeroize::{Zeroize, Zeroizing};

pub const NAME: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";
/// How long a program waits for a vault that is closed. After 25 seconds, most give up by themselves.
const CLOSED: Duration = Duration::from_secs(20);

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.Secret.Error")]
pub enum Error {
    #[zbus(error)]
    Bus(zbus::Error),
    IsLocked(String),
    NoSession(String),
    NoSuchObject(String),
}

/// Session, parameters, value, content type.
type Wrapped = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// Whether the owner lets `by` have what `of` has saved. The window that asks takes its place.
pub type Ask = Box<dyn Fn(&str, &Saved) -> bool + Send + Sync>;

pub struct Apps {
    vault: Vault,
    ask: Ask,
    sessions: Mutex<HashMap<OwnedObjectPath, Arc<Session>>>,
    /// What programs may have besides their own.
    allowed: Mutex<HashSet<(String, String)>>,
    numbers: AtomicU32,
}

struct Session {
    whose: String,
    key: Option<Key>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

fn nothing() -> OwnedObjectPath {
    ObjectPath::try_from("/").expect("it is one").into()
}

fn path(text: String) -> OwnedObjectPath {
    OwnedObjectPath::try_from(text).expect("it has only letters, digits and lines")
}

fn item_path(name: &str) -> OwnedObjectPath {
    path(format!("{LOGIN}/{name}"))
}

fn sender(header: &Header<'_>) -> String {
    header
        .sender()
        .map_or_else(String::new, |name| name.to_string())
}

/// The name of the program that calls. `crates/who` takes its place, which knows more.
async fn program(bus: &Connection, header: &Header<'_>) -> String {
    let find = async {
        let sender = header.sender()?.to_owned();
        let driver = zbus::fdo::DBusProxy::new(bus).await.ok()?;
        let who = driver
            .get_connection_credentials(sender.into())
            .await
            .ok()?;
        let id = who.process_id()?;
        let of = |what: &str| format!("/proc/{id}/{what}");
        let exe = std::fs::read_link(of("exe"));
        let first = |what: &str| std::fs::read_to_string(of(what)).unwrap_or_default();
        let (command, group) = (
            first("comm").trim().to_owned(),
            first("cgroup").trim().to_owned(),
        );
        tracing::info!(
            "{command} ({id}) asks. Its process stays the same: {}. Its program: {exe:?}. Its group: {group}",
            who.process_fd().is_some_and(|fd| fd.as_raw_fd() >= 0),
        );
        Some(match exe {
            Ok(exe) => exe
                .file_name()?
                .to_string_lossy()
                .trim_start_matches('.')
                .trim_end_matches("-wrapped")
                .to_owned(),
            Err(_) => command,
        })
    };
    find.await
        .unwrap_or_else(|| "a program that is gone".into())
}

impl Apps {
    pub fn new(vault: Vault, ask: Ask) -> Arc<Apps> {
        Arc::new(Apps {
            vault,
            ask,
            sessions: Mutex::default(),
            allowed: Mutex::default(),
            numbers: AtomicU32::new(1),
        })
    }

    /// Answers on this bus from now on.
    pub async fn serve(self: &Arc<Self>, bus: &Connection) -> zbus::Result<()> {
        let objects = bus.object_server();
        objects.at(ROOT, Service(self.clone())).await?;
        for place in [LOGIN, DEFAULT] {
            objects.at(place, Collection(self.clone())).await?;
        }
        self.show(objects).await?;
        bus.request_name(NAME).await
    }

    /// Everything that is in the vault, once it is open.
    pub async fn show(self: &Arc<Self>, objects: &ObjectServer) -> zbus::Result<()> {
        for (name, _) in self.vault.saved() {
            let item = Item(self.clone(), name.clone());
            objects.at(item_path(&name), item).await?;
        }
        Ok(())
    }

    /// Whoever hears "there is nothing" makes a new key and writes it over the old one. Chromium and Electron do that with the
    /// one for all their cookies. So a closed vault never says that: it lets them wait, and then it is an error.
    async fn open(&self) -> Result<(), Error> {
        let opens = async {
            while self.vault.settled().await != State::Open {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        let waited = tokio::time::timeout(CLOSED, opens).await;
        waited.map_err(|_| Error::IsLocked("Doma Keys is closed.".into()))
    }

    fn may(&self, who: &str, name: &str, saved: &Saved) -> bool {
        saved.by.as_deref() == Some(who)
            // It came from oo7. Whoever used it there finds it here, and nobody is asked about dozens of old things.
            || saved.by.is_none()
            || lock(&self.allowed).contains(&(who.to_owned(), name.to_owned()))
    }

    /// What fits, first what `who` may have, and then the rest.
    fn find(&self, who: &str, attributes: &BTreeMap<String, String>) -> [Vec<OwnedObjectPath>; 2] {
        let mut found = [Vec::new(), Vec::new()];
        for (name, saved) in self.vault.saved() {
            let same = |(key, value)| {
                key == oo7::CONTENT_TYPE_ATTRIBUTE || saved.attributes.get(key) == Some(value)
            };
            if attributes.iter().all(same) {
                found[usize::from(!self.may(who, &name, &saved))].push(item_path(&name));
            }
        }
        found
    }

    fn session(&self, at: &OwnedObjectPath, whose: &str) -> Result<Arc<Session>, Error> {
        let session = lock(&self.sessions).get(at).cloned();
        session
            .filter(|session| session.whose == whose)
            .ok_or_else(|| Error::NoSession(format!("There is no {at}.")))
    }

    fn wrap(&self, saved: &Saved, at: &OwnedObjectPath, whose: &str) -> Result<Wrapped, Error> {
        let session = self.session(at, whose)?;
        let (more, value) = match &session.key {
            None => (Vec::new(), saved.secret.to_vec()),
            Some(key) => {
                let broken = |e| Error::NoSession(format!("{e}"));
                let start = oo7::crypto::generate_iv().map_err(broken)?;
                let sealed = oo7::crypto::encrypt(&saved.secret, key, &start).map_err(broken)?;
                (start, sealed)
            }
        };
        Ok((at.clone(), more, value, saved.kind.clone()))
    }

    fn unwrap(&self, mut secret: Wrapped, whose: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
        let session = self.session(&secret.0, whose)?;
        let plain = match &session.key {
            None => return Ok(Zeroizing::new(std::mem::take(&mut secret.2))),
            Some(key) => oo7::crypto::decrypt(&secret.2, key, &secret.1),
        };
        secret.2.zeroize();
        plain.map_err(|e| Error::NoSession(format!("{e}")))
    }

    fn number(&self) -> u32 {
        self.numbers.fetch_add(1, Ordering::Relaxed)
    }

    fn name_of(&self, at: &OwnedObjectPath) -> Option<String> {
        let name = at.as_str().rsplit('/').next()?;
        self.vault.one(name).map(|_| name.to_owned())
    }
}

struct Service(Arc<Apps>);

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    #[zbus(out_args("output", "result"))]
    async fn open_session(
        &self,
        algorithm: &str,
        input: Variant<'_>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] objects: &ObjectServer,
    ) -> Result<(OwnedVariant, OwnedObjectPath), Error> {
        let (public, key) = match algorithm {
            "plain" => (Vec::new(), None),
            "dh-ietf1024-sha256-aes128-cbc-pkcs7" => {
                let broken = |e: &dyn std::fmt::Display| Error::NoSession(e.to_string());
                let theirs = Key::try_from(input).map_err(|e| broken(&e))?;
                let ours = Key::generate_private_key().map_err(|e| broken(&e))?;
                let public = Key::generate_public_key(&ours).map_err(|e| broken(&e))?;
                let key = Key::generate_aes_key(&ours, &theirs).map_err(|e| broken(&e))?;
                (public.as_ref().to_vec(), Some(key))
            }
            other => {
                let text = format!("Nobody here knows {other}.");
                return Err(Error::Bus(zbus::fdo::Error::NotSupported(text).into()));
            }
        };
        // Chromium takes an empty text for the plain one, and others an empty list.
        let output = match key {
            None => Variant::from(""),
            Some(_) => Variant::from(public),
        };
        let output = output.try_into_owned().map_err(zbus::Error::from)?;
        let at = path(format!("{ROOT}/session/s{}", self.0.number()));
        let session = Session {
            whose: sender(&header),
            key,
        };
        lock(&self.0.sessions).insert(at.clone(), Arc::new(session));
        let end = SessionEnd(self.0.clone(), at.clone());
        objects.at(&at, end).await?;
        Ok((output, at))
    }

    #[zbus(out_args("collection", "prompt"))]
    async fn create_collection(
        &self,
        _properties: HashMap<String, OwnedVariant>,
        _alias: &str,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        (path(LOGIN.into()), nothing())
    }

    #[zbus(out_args("unlocked", "locked"))]
    async fn search_items(
        &self,
        attributes: BTreeMap<String, String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>), Error> {
        self.0.open().await?;
        let who = program(bus, &header).await;
        let [may, others] = self.0.find(&who, &attributes);
        Ok((may, others))
    }

    #[zbus(out_args("unlocked", "prompt"))]
    async fn unlock(
        &self,
        objects: Vec<OwnedObjectPath>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(Vec<OwnedObjectPath>, OwnedObjectPath), Error> {
        self.0.open().await?;
        let who = program(bus, &header).await;
        let (mut may, mut wants) = (Vec::new(), Vec::new());
        for object in objects {
            let name = self.0.name_of(&object);
            let one = name.and_then(|name| Some((self.0.vault.one(&name)?, name)));
            match one {
                Some((saved, name)) if !self.0.may(&who, &name, &saved) => wants.push(object),
                // The place itself is open as long as the vault is.
                _ => may.push(object),
            }
        }
        if wants.is_empty() {
            return Ok((may, nothing()));
        }
        let at = path(format!("{ROOT}/prompt/p{}", self.0.number()));
        let prompt = Prompt {
            apps: self.0.clone(),
            whose: sender(&header),
            who,
            wants,
        };
        bus.object_server().at(&at, prompt).await?;
        Ok((may, at))
    }

    /// The screen locks, and not an app.
    #[zbus(out_args("locked", "prompt"))]
    async fn lock(
        &self,
        _objects: Vec<OwnedObjectPath>,
    ) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        (Vec::new(), nothing())
    }

    #[zbus(out_args("secrets"))]
    async fn get_secrets(
        &self,
        items: Vec<OwnedObjectPath>,
        session: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<HashMap<OwnedObjectPath, Wrapped>, Error> {
        self.0.open().await?;
        let (who, whose) = (program(bus, &header).await, sender(&header));
        let mut secrets = HashMap::new();
        for item in items {
            let Some(name) = self.0.name_of(&item) else {
                continue;
            };
            let Some(saved) = self.0.vault.one(&name) else {
                continue;
            };
            if self.0.may(&who, &name, &saved) {
                secrets.insert(item, self.0.wrap(&saved, &session, &whose)?);
            }
        }
        Ok(secrets)
    }

    #[zbus(out_args("collection"))]
    async fn read_alias(&self, name: &str) -> OwnedObjectPath {
        match name {
            "default" | "login" | "session" => path(LOGIN.into()),
            _ => nothing(),
        }
    }

    async fn set_alias(&self, _name: &str, _collection: OwnedObjectPath) {}

    #[zbus(property)]
    async fn collections(&self) -> Vec<OwnedObjectPath> {
        vec![path(LOGIN.into())]
    }
}

struct SessionEnd(Arc<Apps>, OwnedObjectPath);

#[zbus::interface(name = "org.freedesktop.Secret.Session")]
impl SessionEnd {
    async fn close(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        self.0.session(&self.1, &sender(&header))?;
        lock(&self.0.sessions).remove(&self.1);
        let (bus, at) = (bus.clone(), self.1.clone());
        // Not from within its own call.
        tokio::spawn(async move { bus.object_server().remove::<SessionEnd, _>(&at).await });
        Ok(())
    }
}

struct Collection(Arc<Apps>);

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    async fn delete(&self) -> OwnedObjectPath {
        nothing()
    }

    #[zbus(out_args("results"))]
    async fn search_items(
        &self,
        attributes: BTreeMap<String, String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<Vec<OwnedObjectPath>, Error> {
        self.0.open().await?;
        let who = program(bus, &header).await;
        let [mut may, others] = self.0.find(&who, &attributes);
        may.extend(others);
        Ok(may)
    }

    #[zbus(out_args("item", "prompt"))]
    async fn create_item(
        &self,
        properties: HashMap<String, OwnedVariant>,
        secret: Wrapped,
        replace: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
        #[zbus(signal_emitter)] signals: SignalEmitter<'_>,
    ) -> Result<(OwnedObjectPath, OwnedObjectPath), Error> {
        self.0.open().await?;
        let who = program(bus, &header).await;
        let part = |name: &str| {
            let part = properties.get(&format!("org.freedesktop.Secret.Item.{name}"))?;
            part.try_clone().ok()
        };
        let label = part("Label").and_then(|label| String::try_from(label).ok());
        let attributes = part("Attributes");
        let attributes = attributes.and_then(|all| HashMap::<String, String>::try_from(all).ok());
        let attributes: BTreeMap<_, _> = attributes.unwrap_or_default().into_iter().collect();
        let kind = secret.3.clone();
        let saved = Saved {
            label: label.unwrap_or_default(),
            secret: self.0.unwrap(secret, &sender(&header))?,
            kind,
            created: now(),
            modified: now(),
            by: Some(who.clone()),
            attributes,
        };
        // What another program has saved stays as it is, and this one gets an entry of its own.
        let same = self.0.vault.saved().into_iter().find(|(name, one)| {
            replace && one.attributes == saved.attributes && self.0.may(&who, name, one)
        });
        let kept = self
            .0
            .vault
            .save(same.as_ref().map(|(name, _)| name.as_str()), saved);
        let name = kept.map_err(|e| Error::NoSuchObject(e.to_string()))?;
        let at = item_path(&name);
        if same.is_none() {
            let item = Item(self.0.clone(), name);
            bus.object_server().at(&at, item).await?;
            Self::item_created(&signals, &at).await?;
        }
        Ok((at, nothing()))
    }

    #[zbus(property)]
    async fn items(&self) -> Vec<OwnedObjectPath> {
        let saved = self.0.vault.saved();
        saved.iter().map(|(name, _)| item_path(name)).collect()
    }

    #[zbus(property)]
    async fn label(&self) -> String {
        "Login".into()
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        self.0.vault.settled().await != State::Open
    }

    #[zbus(property)]
    async fn created(&self) -> u64 {
        0
    }

    #[zbus(property)]
    async fn modified(&self) -> u64 {
        let saved = self.0.vault.saved();
        saved.iter().map(|(_, one)| one.modified).max().unwrap_or(0)
    }

    #[zbus(signal)]
    async fn item_created(signals: &SignalEmitter<'_>, item: &OwnedObjectPath) -> zbus::Result<()>;
}

struct Item(Arc<Apps>, String);

impl Item {
    fn saved(&self) -> Result<Saved, Error> {
        let gone = || Error::NoSuchObject("It is gone.".into());
        self.0.vault.one(&self.1).ok_or_else(gone)
    }

    async fn mine(&self, header: &Header<'_>, bus: &Connection) -> Result<Saved, Error> {
        self.0.open().await?;
        let who = program(bus, header).await;
        let saved = self.saved()?;
        match self.0.may(&who, &self.1, &saved) {
            true => Ok(saved),
            false => Err(Error::IsLocked("Another program has saved it.".into())),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    async fn delete(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, Error> {
        self.mine(&header, bus).await?;
        let gone = |e: std::io::Error| Error::NoSuchObject(e.to_string());
        self.0.vault.delete(&self.1).map_err(gone)?;
        let (bus, at) = (bus.clone(), item_path(&self.1));
        tokio::spawn(async move { bus.object_server().remove::<Item, _>(&at).await });
        Ok(nothing())
    }

    async fn get_secret(
        &self,
        session: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(Wrapped,), Error> {
        let saved = self.mine(&header, bus).await?;
        Ok((self.0.wrap(&saved, &session, &sender(&header))?,))
    }

    async fn set_secret(
        &self,
        secret: Wrapped,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        let mut saved = self.mine(&header, bus).await?;
        saved.kind = secret.3.clone();
        saved.secret = self.0.unwrap(secret, &sender(&header))?;
        saved.modified = now();
        let kept = self.0.vault.save(Some(&self.1), saved);
        kept.map(drop)
            .map_err(|e| Error::NoSuchObject(e.to_string()))
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        self.saved().is_err()
    }

    #[zbus(property)]
    async fn attributes(&self) -> HashMap<String, String> {
        let saved = self.saved().map(|saved| saved.attributes);
        saved.unwrap_or_default().into_iter().collect()
    }

    #[zbus(property)]
    async fn label(&self) -> String {
        self.saved().map(|saved| saved.label).unwrap_or_default()
    }

    #[zbus(property)]
    async fn created(&self) -> u64 {
        self.saved().map_or(0, |saved| saved.created)
    }

    #[zbus(property)]
    async fn modified(&self) -> u64 {
        self.saved().map_or(0, |saved| saved.modified)
    }
}

struct Prompt {
    apps: Arc<Apps>,
    whose: String,
    who: String,
    wants: Vec<OwnedObjectPath>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    /// The answer comes as a signal, so that nobody's patience ends while the owner still reads.
    async fn prompt(
        &self,
        _window: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] signals: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        if sender(&header) != self.whose {
            return Err(Error::NoSuchObject("It is somebody else's.".into()));
        }
        let mut given = Vec::new();
        for item in &self.wants {
            let name = self.apps.name_of(item);
            let Some((saved, name)) =
                name.and_then(|name| Some((self.apps.vault.one(&name)?, name)))
            else {
                continue;
            };
            if (self.apps.ask)(&self.who, &saved) {
                lock(&self.apps.allowed).insert((self.who.clone(), name));
                given.push(item.clone());
            }
        }
        let dismissed = given.is_empty();
        let result = Variant::from(given);
        let to = header.sender().map(|sender| sender.to_owned());
        let signals = signals.to_owned();
        tokio::spawn(async move {
            let signals = match to {
                Some(to) => signals.set_destination(to.into()),
                None => signals,
            };
            Self::completed(&signals, dismissed, result).await
        });
        Ok(())
    }

    async fn dismiss(&self) {}

    #[zbus(signal)]
    async fn completed(
        signals: &SignalEmitter<'_>,
        dismissed: bool,
        result: Variant<'_>,
    ) -> zbus::Result<()>;
}
