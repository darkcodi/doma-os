//! The passwords of apps, for everything that uses libsecret or speaks to a [Secret Service] itself: Chromium, Electron apps such as
//! Signal and VS Code, `gh`, Git.
//!
//! What another program has saved is there, but locked, in the words of that interface. Whoever wants it unlocked gets a prompt, and that is
//! the window where the owner says yes or no. [`doma_keys::apps::may`] decides whose something is.
//!
//! **While it is closed, or after a no, the answer is never that there is nothing.** An app that hears that makes a new key and writes it over
//! the old one. Chromium and Electron do that with the one for all their cookies. An error is bad enough: Chromium 159 then throws away the
//! cookies that it can't read, whatever the error is, and only the key stays. So everything in here waits as long as an app does.
//!
//! **It is no wall between two programs of the owner.** The bus belongs to them, too: whoever listens there sees what an app gets that asks for
//! no encryption, such as Chromium.
//!
//! [Secret Service]: https://specifications.freedesktop.org/secret-service/latest/

use crate::old::plain;
use crate::saved::{LONGEST, to_bytes, to_text};
use doma_keys::apps::{May, attributes, may, name, of};
use doma_keys::{
    Asker, Core, Details, Event, Id, Kind, NewEntry, OldFile, Refusal, Secret, Use, field, old,
};
use futures_util::StreamExt;
use jiff::Timestamp;
use oo7::Key;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use zbus::fdo::{DBusProxy, RequestNameFlags};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::wire::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};
use zbus::{Connection, ObjectServer};
use zeroize::{Zeroize, Zeroizing};

pub const NAME: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";
/// How long a program waits for a sign-in. After 25 seconds, most give up by themselves.
const CLOSED: Duration = Duration::from_secs(20);
/// After a yes, an app fetches what it got within a second. It doesn't hear a second question for that.
const GIVEN: Duration = Duration::from_secs(60);
/// Who a program is counts this long, because one start of an app makes many calls.
const KNOWN: Duration = Duration::from_secs(5);
/// Of one program at the same time. More are only made by one that wants to be in the way.
const MOST: usize = 64;
/// The number with which an app and this service agree on a key, and the one with which each message is sealed. **oo7's library takes others for
/// a mistake of its own and gives up,** and that would be the end of the whole service.
const LARGEST_NUMBER: usize = 128;
/// Of all files of oo7 together.
const MOST_OF_OO7: u64 = 4 * old::LONGEST;
const START: usize = 16;
const QUESTIONS: usize = 16;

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

pub struct Apps {
    core: Arc<dyn Core>,
    /// Whether passwords of apps are open.
    open: watch::Sender<bool>,
    /// How many desks have brought something of oo7 that isn't in here yet.
    comes: watch::Sender<usize>,
    patience: Duration,
    sessions: Mutex<HashMap<OwnedObjectPath, Arc<Session>>>,
    /// Which sessions and prompts each program has.
    left: Mutex<HashMap<String, Vec<OwnedObjectPath>>>,
    /// What the owner has just allowed a program, by its name on the bus.
    given: Mutex<HashMap<(String, Id), (Instant, Secret)>>,
    known: Mutex<HashMap<String, (Instant, Asker)>>,
    /// Whose question is open.
    asks: Mutex<Vec<String>>,
    numbers: AtomicU32,
}

struct Session {
    whose: String,
    key: Option<Key>,
}

/// Somebody at the other end of a call.
struct Caller {
    /// `:1.42`
    at: String,
    by: Asker,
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

fn item_path(id: &Id) -> OwnedObjectPath {
    path(format!("{LOGIN}/{id}"))
}

fn id_of(item: &OwnedObjectPath) -> Option<Id> {
    Id::parse(item.as_str().rsplit('/').next()?)
}

/// Each of them only once. Somebody could name the same one a million times.
fn once(mut paths: Vec<OwnedObjectPath>) -> Vec<OwnedObjectPath> {
    let mut known = HashSet::new();
    paths.retain(|path| known.insert(path.clone()));
    paths
}

fn has_ended(process: &OwnedFd) -> bool {
    use rustix::event::{PollFd, PollFlags, poll};
    let now = rustix::time::Timespec::default();
    let mut ends = [PollFd::new(process, PollFlags::IN)];
    poll(&mut ends, Some(&now)).is_ok_and(|ready| ready > 0)
}

fn sender(header: &Header<'_>) -> String {
    header
        .sender()
        .map_or_else(String::new, |name| name.to_string())
}

fn refused(why: Refusal) -> Error {
    match why {
        Refusal::NoSuchEntry => Error::NoSuchObject("It is gone.".into()),
        Refusal::Other(why) => Error::Bus(zbus::fdo::Error::Failed(why).into()),
        why => Error::IsLocked(why.to_string()),
    }
}

/// Everything in there may wait, for the disk or for the guard.
async fn beside<T: Send + 'static>(what: impl FnOnce() -> T + Send + 'static) -> Result<T, Error> {
    let done = tokio::task::spawn_blocking(what).await;
    done.map_err(|error| Error::Bus(zbus::Error::Failure(error.to_string())))
}

/// Answers apps from now on, on each session bus that the desk brings, until the service ends.
pub fn serve(core: Arc<dyn Core>) -> io::Result<()> {
    serve_with(core, CLOSED)
}

/// `patience`: how long a program waits for a sign-in.
pub fn serve_with(core: Arc<dyn Core>, patience: Duration) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_name("apps")
        .max_blocking_threads(16)
        .build()?;
    let apps = Apps::new(core.clone(), patience);
    let (send, mut buses) = mpsc::unbounded_channel();
    thread::Builder::new()
        .name("next bus".into())
        .spawn(move || {
            while let Some(files) = core.next_bus() {
                if send.send(files).is_err() {
                    break;
                }
            }
        })?;
    runtime.block_on(async {
        let mut now: Option<Connection> = None;
        loop {
            let ended = async {
                match &now {
                    Some(bus) => bus.closed().await,
                    None => std::future::pending().await,
                }
            };
            let files = tokio::select! {
                files = buses.recv() => files,
                () = ended => {
                    now = None;
                    apps.forget();
                    continue;
                }
            };
            let Some(files) = files else {
                // Nobody brings another one. The last one still counts.
                if let Some(bus) = &now {
                    bus.closed().await;
                }
                return Ok(());
            };
            // Only one connection can have the name.
            if let Some(before) = now.take() {
                let _ = before.close().await;
                apps.forget();
            }
            match apps.answer(files).await {
                Ok(bus) => now = Some(bus),
                Err(why) => tracing::error!("Apps don't reach their passwords: {why}"),
            }
        }
    })
}

impl Apps {
    pub fn new(core: Arc<dyn Core>, patience: Duration) -> Arc<Apps> {
        let apps = Arc::new(Apps {
            patience,
            open: watch::Sender::new(core.status().apps_open),
            comes: watch::Sender::new(0),
            sessions: Mutex::default(),
            left: Mutex::default(),
            given: Mutex::default(),
            known: Mutex::default(),
            asks: Mutex::default(),
            numbers: AtomicU32::new(1),
            core: core.clone(),
        });
        let feed = core.watch();
        // It may have changed before anybody listened.
        apps.open.send_replace(core.status().apps_open);
        let weak = Arc::downgrade(&apps);
        thread::spawn(move || {
            while let Some(event) = feed.next() {
                let Some(apps) = weak.upgrade() else {
                    break;
                };
                if let Event::Status(status) = event {
                    if !status.apps_open {
                        lock(&apps.given).clear();
                    }
                    apps.open.send_if_modified(|open| {
                        std::mem::replace(open, status.apps_open) != status.apps_open
                    });
                }
            }
            feed.close();
        });
        apps
    }

    /// `files`: the open session bus, and then the files of oo7.
    async fn answer(self: &Arc<Self>, files: Vec<OwnedFd>) -> zbus::Result<Connection> {
        let mut files = files.into_iter();
        let missing = || zbus::Error::Failure("The desk has brought no session bus.".into());
        let bus = UnixStream::from(files.next().ok_or_else(missing)?);
        // Nobody hears anything before that is done. The desk can be here before somebody has signed in, and then it waits, too.
        self.comes.send_modify(|count| *count += 1);
        let apps = self.clone();
        tokio::spawn(async move {
            let opened = apps.open.subscribe().wait_for(|open| *open).await.is_ok();
            let core = apps.core.clone();
            if opened && let Err(why) = beside(move || core.take_old(read(files))).await {
                tracing::error!("What oo7 has isn't taken over: {why}");
            }
            apps.comes.send_modify(|count| *count -= 1);
        });

        // The bus belongs to the owner, and lets nobody else in. Whoever has opened this connection was the owner.
        let owner = rustix::net::sockopt::socket_peercred(&bus)
            .map_err(|error| zbus::Error::InputOutput(Arc::new(error.into())))?;
        let bus = zbus::connection::Builder::unix_stream(bus)
            .user_id(owner.uid.as_raw())
            .build()
            .await?;
        self.serve(&bus).await?;
        Ok(bus)
    }

    /// Answers on this bus from now on.
    pub async fn serve(self: &Arc<Self>, bus: &Connection) -> zbus::Result<()> {
        let objects = bus.object_server();
        objects.at(ROOT, Service(self.clone())).await?;
        for place in [LOGIN, DEFAULT] {
            objects.at(place, Collection(self.clone())).await?;
        }
        // An app that was there before this service still knows its entries by their paths.
        for entry in self.core.apps().unwrap_or_default() {
            self.show(objects, &entry.row.id).await?;
        }
        // In the session in which the update arrived, oo7 still has the name, and the apps use it. This one waits in line for it, and must not
        // take it away: it could still be closed.
        let flags = RequestNameFlags::empty();
        let got = bus.request_name_with_flags(NAME, flags).await?;
        tracing::info!("Has asked for {NAME}: {got}");
        Ok(())
    }

    /// Whoever was connected is gone.
    fn forget(&self) {
        lock(&self.sessions).clear();
        lock(&self.left).clear();
        lock(&self.given).clear();
        lock(&self.known).clear();
    }

    async fn show(self: &Arc<Self>, objects: &ObjectServer, id: &Id) -> zbus::Result<()> {
        let item = Item(self.clone(), id.clone());
        objects.at(item_path(id), item).await.map(drop)
    }

    async fn open(&self) -> Result<(), Error> {
        let (mut open, mut comes) = (self.open.subscribe(), self.comes.subscribe());
        let opens = async {
            open.wait_for(|open| *open).await?;
            comes.wait_for(|count| *count == 0).await.map(drop)
        };
        match tokio::time::timeout(self.patience, opens).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(Error::IsLocked("Doma Keys is locked.".into())),
        }
    }

    /// Who this is, once it is open. The guard finds out, and nobody can say it themselves.
    async fn caller(&self, bus: &Connection, header: &Header<'_>) -> Result<Caller, Error> {
        self.open().await?;
        self.who(bus, header).await
    }

    async fn who(&self, bus: &Connection, header: &Header<'_>) -> Result<Caller, Error> {
        let at = sender(header);
        let known = lock(&self.known).get(&at).cloned();
        if let Some((since, by)) = known
            && since.elapsed() < KNOWN
        {
            return Ok(Caller { at, by });
        }
        let gone = || Error::IsLocked("Nobody can say who has asked.".into());
        let name = header.sender().ok_or_else(gone)?.to_owned();
        let driver = DBusProxy::new(bus).await?;
        let who = driver.get_connection_credentials(name.into()).await;
        let who = who.map_err(|_| gone())?;
        let held = match who.process_fd() {
            Some(held) => held.as_fd().try_clone_to_owned().ok(),
            // An older message bus. The connection is still there, so its number belongs to nobody else.
            None => who
                .process_id()
                .and_then(|pid| rustix::process::Pid::from_raw(i32::try_from(pid).ok()?))
                .and_then(|pid| {
                    let flags = rustix::process::PidfdFlags::empty();
                    rustix::process::pidfd_open(pid, flags).ok()
                }),
        };
        let held = Arc::new(held.ok_or_else(gone)?);
        let since = Instant::now();
        let by = loop {
            let (core, process) = (self.core.clone(), held.clone());
            if let Some(by) = beside(move || core.who(process)).await? {
                break by;
            }
            // The guard starts again after an update, and an error is too much for a moment like that: Chromium throws its cookies away.
            if since.elapsed() > self.patience || has_ended(&held) {
                return Err(gone());
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        };
        let mut all = lock(&self.known);
        all.retain(|_, (since, _)| since.elapsed() < KNOWN);
        all.insert(at.clone(), (Instant::now(), by.clone()));
        Ok(Caller { at, by })
    }

    async fn all(&self) -> Result<Vec<Details>, Error> {
        let core = self.core.clone();
        let all = beside(move || core.apps()).await?.map_err(refused)?;
        let there = |entry: &Details| entry.row.deleted.is_none();
        Ok(all.into_iter().filter(there).collect())
    }

    async fn one(&self, item: &OwnedObjectPath) -> Result<Details, Error> {
        let gone = || Error::NoSuchObject("It is gone.".into());
        let id = id_of(item).ok_or_else(gone)?;
        let all = self.all().await?.into_iter();
        all.into_iter()
            .find(|entry| entry.row.id == id)
            .ok_or_else(gone)
    }

    fn may(&self, who: &Caller, entry: &Details) -> May {
        let id = &entry.row.id;
        match may(&who.by.who, entry, Timestamp::now()) {
            May::Ask if self.was_given(who, id).is_some() => May::Own,
            answer => answer,
        }
    }

    fn was_given(&self, who: &Caller, id: &Id) -> Option<Secret> {
        let mut given = lock(&self.given);
        given.retain(|_, (since, _)| since.elapsed() < GIVEN);
        let (_, secret) = given.get(&(who.at.clone(), id.clone()))?;
        Some(secret.clone())
    }

    /// What fits, first what `who` may have, and then the rest.
    async fn find(
        self: &Arc<Self>,
        bus: &Connection,
        who: &Caller,
        wanted: &BTreeMap<String, String>,
    ) -> Result<[Vec<OwnedObjectPath>; 2], Error> {
        let mut found = [Vec::new(), Vec::new()];
        let mut fitting = self.all().await?;
        fitting.retain(|entry| {
            let own = attributes(entry);
            plain(wanted)
                .iter()
                .all(|(name, value)| own.get(*name).is_some_and(|own| own == value))
        });
        // The newest first, because many apps take the first one.
        fitting.sort_by_key(|entry| std::cmp::Reverse(entry.row.changed));
        for entry in fitting {
            let id = &entry.row.id;
            self.show(bus.object_server(), id).await?;
            found[usize::from(self.may(who, &entry) == May::Ask)].push(item_path(id));
        }
        if found.iter().all(Vec::is_empty) {
            let core = self.core.clone();
            if beside(move || core.old_waits()).await? {
                let why = "It may be among the passwords from before Doma Keys, which another password opens.";
                return Err(Error::IsLocked(why.into()));
            }
        }
        Ok(found)
    }

    /// The password itself, for whoever may have it.
    async fn read(&self, who: &Caller, entry: &Details) -> Result<Secret, Error> {
        let id = entry.row.id.clone();
        if let Some(secret) = self.was_given(who, &id) {
            return Ok(secret);
        }
        let (core, by) = (self.core.clone(), who.by.clone());
        match may(&by.who, entry, Timestamp::now()) {
            May::Own => beside(move || core.own_app(&by, &id))
                .await?
                .map_err(refused),
            May::Fits => {
                let what = what(entry);
                let read = move || {
                    let mut values = core.click(&by, &id, &what, &[field::SAVED])?;
                    // From now on it is known whose it is, and not only for a month. With a full disk it isn't, and the app needs its
                    // password all the same.
                    if let Err(why) = core.give_to_app(&id, &name(&by.who)) {
                        tracing::warn!("Whose password this is can't be written down: {why}");
                    }
                    let value = values.pop().ok_or(Refusal::NoSuchEntry)?;
                    Ok(value.1)
                };
                beside(read).await?.map_err(refused)
            }
            May::Ask => Err(Error::IsLocked("Another program has saved it.".into())),
        }
    }

    fn session(&self, at: &OwnedObjectPath, whose: &str) -> Result<Arc<Session>, Error> {
        let session = lock(&self.sessions).get(at).cloned();
        session
            .filter(|session| session.whose == whose)
            .ok_or_else(|| Error::NoSession(format!("There is no {at}.")))
    }

    fn wrap(
        &self,
        secret: &Secret,
        entry: &Details,
        at: &OwnedObjectPath,
        whose: &str,
    ) -> Result<Wrapped, Error> {
        let session = self.session(at, whose)?;
        let gone = || Error::NoSuchObject("It isn't whole.".into());
        let secret = to_bytes(secret).ok_or_else(gone)?;
        let (more, value) = match &session.key {
            None => (Vec::new(), secret.to_vec()),
            Some(key) => {
                let broken = |e| Error::NoSession(format!("{e}"));
                let start = oo7::crypto::generate_iv().map_err(broken)?;
                let sealed = oo7::crypto::encrypt(&*secret, key, &start).map_err(broken)?;
                (start, sealed)
            }
        };
        let kind = plain_field(entry, field::CONTENT_TYPE);
        let kind = Some(kind).filter(|kind| !kind.is_empty());
        let kind = kind.unwrap_or_else(|| "text/plain".into());
        Ok((at.clone(), more, value, kind))
    }

    fn unwrap(&self, mut secret: Wrapped, whose: &str) -> Result<Secret, Error> {
        let session = self.session(&secret.0, whose)?;
        let value = Zeroizing::new(std::mem::take(&mut secret.2));
        if value.len() > LONGEST {
            return Err(too_much());
        }
        match &session.key {
            None => Ok(to_text(&value)),
            Some(_) if secret.1.len() != START => {
                Err(Error::NoSession("It isn't sealed as it has to be.".into()))
            }
            Some(key) => {
                let plain = oo7::crypto::decrypt(&*value, key, &secret.1);
                let mut plain = plain.map_err(|e| Error::NoSession(format!("{e}")))?;
                let text = to_text(&plain);
                plain.zeroize();
                Ok(text)
            }
        }
    }

    fn number(&self) -> u32 {
        self.numbers.fetch_add(1, Ordering::Relaxed)
    }

    /// Remembers whose this is, and takes it away once the program is gone. Nobody can have more than a few.
    fn is_of(
        self: &Arc<Self>,
        bus: &Connection,
        whose: &str,
        path: &OwnedObjectPath,
    ) -> Result<(), Error> {
        let mut left = lock(&self.left);
        let is_new = !left.contains_key(whose);
        let own = left.entry(whose.into()).or_default();
        if own.len() >= MOST {
            return Err(too_much());
        }
        own.push(path.clone());
        if is_new {
            let gone = self.clone().gone(bus.clone(), whose.into());
            tokio::spawn(async move {
                if let Err(why) = gone.await {
                    tracing::warn!("What a program has left behind stays: {why}");
                }
            });
        }
        Ok(())
    }

    fn is_over(&self, whose: &str, path: &OwnedObjectPath) {
        if let Some(own) = lock(&self.left).get_mut(whose) {
            own.retain(|one| one != path);
        }
    }

    async fn gone(self: Arc<Self>, bus: Connection, at: String) -> zbus::Result<()> {
        let driver = DBusProxy::new(&bus).await?;
        // Only about this one. The service sleeps when others come and go.
        let mut changes = driver
            .receive_name_owner_changed_with_args(&[(0, at.as_str())])
            .await?;
        let name = zbus::names::BusName::try_from(at.clone())?;
        if driver.name_has_owner(name).await? {
            changes.next().await;
        }
        lock(&self.given).retain(|(whose, _), _| *whose != at);
        lock(&self.known).remove(&at);
        let own = lock(&self.left).remove(&at).unwrap_or_default();
        for path in own {
            lock(&self.sessions).remove(&path);
            let objects = bus.object_server();
            if !objects.remove::<SessionEnd, _>(&path).await? {
                objects.remove::<Prompt, _>(&path).await?;
            }
        }
        Ok(())
    }
}

fn too_much() -> Error {
    let why = "That is more than an app can save here.";
    Error::Bus(zbus::fdo::Error::LimitsExceeded(why.into()).into())
}

/// The files of oo7. They lie in memory, so not more than the service has room for: every program can put something there.
fn read(files: impl Iterator<Item = OwnedFd>) -> Vec<OldFile> {
    let mut left = MOST_OF_OO7;
    let mut read = Vec::new();
    for file in files.map(File::from) {
        // The desk names it. Nothing hangs on that, but it is the name under which it goes back.
        let place = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()));
        let place = place.unwrap_or_default();
        let name = place.file_name().unwrap_or_default().to_string_lossy();
        // oo7 has written a new one meanwhile, and that one comes with the next desk.
        let name = name.strip_suffix(" (deleted)").unwrap_or(&name).to_owned();
        if !name.ends_with(".keyring") {
            continue;
        }
        let most = left.min(old::LONGEST);
        let mut bytes = Vec::new();
        match file.take(most + 1).read_to_end(&mut bytes) {
            Ok(length) if length as u64 > most => {
                tracing::error!("{name} of oo7 is too large, so it isn't taken over.");
            }
            Ok(length) => {
                left -= length as u64;
                read.push(OldFile { name, bytes });
            }
            Err(why) => tracing::warn!("{name} of oo7 can't be read: {why}"),
        }
    }
    read
}

fn plain_field(entry: &Details, name: &str) -> String {
    let mut fields = entry.fields.iter();
    let field = fields.find(|field| field.name == name);
    field
        .and_then(|field| field.value.clone())
        .unwrap_or_default()
}

fn what(entry: &Details) -> Use {
    Use::AppPassword {
        of: of(entry),
        label: entry.row.title.clone(),
        stays: plain_field(entry, field::APP).is_empty(),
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
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(OwnedVariant, OwnedObjectPath), Error> {
        let (public, key) = match algorithm {
            "plain" => (Vec::new(), None),
            "dh-ietf1024-sha256-aes128-cbc-pkcs7" => {
                let broken = |e: &dyn std::fmt::Display| Error::NoSession(e.to_string());
                let theirs = Key::try_from(input).map_err(|e| broken(&e))?;
                // libsecret writes a zero in front of every second one, so that nobody takes the number for a negative one.
                let mut number = theirs.as_ref();
                while let [0, rest @ ..] = number {
                    number = rest;
                }
                if !(1..=LARGEST_NUMBER).contains(&number.len()) {
                    return Err(broken(&"That is no number for a key."));
                }
                let theirs = Key::new(number.to_vec());
                let ours = Key::generate_private_key().map_err(|e| broken(&e))?;
                let public = Key::generate_public_key(&ours).map_err(|e| broken(&e))?;
                let key = Key::generate_aes_key(&ours, &theirs).map_err(|e| broken(&e))?;
                (public.as_ref().to_vec(), Some(key))
            }
            other => {
                let text = format!("Nobody here knows {}.", doma_guard::clean(other, 60));
                return Err(Error::Bus(zbus::fdo::Error::NotSupported(text).into()));
            }
        };
        // Chromium takes an empty text for the plain one, and others an empty list.
        let output = match key {
            None => Variant::from(""),
            Some(_) => Variant::from(public),
        };
        let output = output.try_into_owned()?;
        let at = path(format!("{ROOT}/session/s{}", self.0.number()));
        let whose = sender(&header);
        self.0.is_of(bus, &whose, &at)?;
        lock(&self.0.sessions).insert(at.clone(), Arc::new(Session { whose, key }));
        let end = SessionEnd(self.0.clone(), at.clone());
        bus.object_server().at(&at, end).await?;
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
        let who = self.0.caller(bus, &header).await?;
        let [may, others] = self.0.find(bus, &who, &attributes).await?;
        Ok((may, others))
    }

    #[zbus(out_args("unlocked", "prompt"))]
    async fn unlock(
        &self,
        objects: Vec<OwnedObjectPath>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(Vec<OwnedObjectPath>, OwnedObjectPath), Error> {
        let who = self.0.caller(bus, &header).await?;
        let all = self.0.all().await?;
        let (mut may, mut wants) = (Vec::new(), Vec::new());
        for object in once(objects) {
            let id = id_of(&object);
            let entry = all.iter().find(|entry| Some(&entry.row.id) == id.as_ref());
            match entry {
                Some(entry) if self.0.may(&who, entry) == May::Ask => wants.push(entry.clone()),
                // The place itself is open as long as Doma Keys is.
                _ => may.push(object),
            }
        }
        if wants.is_empty() {
            return Ok((may, nothing()));
        }
        let at = path(format!("{ROOT}/prompt/p{}", self.0.number()));
        self.0.is_of(bus, &who.at, &at)?;
        let prompt = Prompt {
            apps: self.0.clone(),
            who,
            wants,
            at: at.clone(),
            over: Arc::default(),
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
        let who = self.0.caller(bus, &header).await?;
        let all = self.0.all().await?;
        let mut secrets = HashMap::new();
        for item in once(items) {
            let id = id_of(&item);
            let entry = all.iter().find(|entry| Some(&entry.row.id) == id.as_ref());
            // What is locked is left out, as this interface wants it.
            let Some(entry) = entry.filter(|entry| self.0.may(&who, entry) != May::Ask) else {
                continue;
            };
            let secret = self.0.read(&who, entry).await?;
            let wrapped = self.0.wrap(&secret, entry, &session, &who.at)?;
            secrets.insert(item, wrapped);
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
        let whose = sender(&header);
        self.0.session(&self.1, &whose)?;
        lock(&self.0.sessions).remove(&self.1);
        self.0.is_over(&whose, &self.1);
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
        let who = self.0.caller(bus, &header).await?;
        let [mut may, others] = self.0.find(bus, &who, &attributes).await?;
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
        let who = self.0.caller(bus, &header).await?;
        let part = |name: &str| {
            let part = properties.get(&format!("org.freedesktop.Secret.Item.{name}"))?;
            part.try_clone().ok()
        };
        let label = part("Label").and_then(|label| String::try_from(label).ok());
        let label = label.unwrap_or_default();
        let attributes = part("Attributes");
        let attributes = attributes.and_then(|all| HashMap::<String, String>::try_from(all).ok());
        let attributes: BTreeMap<_, _> = attributes.unwrap_or_default().into_iter().collect();
        let kind = secret.3.clone();
        let value = self.0.unwrap(secret, &who.at)?;
        let text = serde_json::to_string(&attributes);
        let text = text.map_err(|e| Error::Bus(zbus::Error::Failure(e.to_string())))?;
        if label.len() + kind.len() + text.len() > LONGEST / 16 {
            return Err(too_much());
        }
        // What another program has saved stays as it is, and this one gets an entry of its own.
        let all = self.0.all().await?;
        let same = all.into_iter().find(|entry| {
            let own = doma_keys::apps::attributes(entry);
            replace
                && plain(&own) == plain(&attributes)
                && may(&who.by.who, entry, Timestamp::now()) != May::Ask
        });
        let (core, by) = (self.0.core.clone(), who.by.clone());
        let app = name(&by.who);
        let id = same.as_ref().map(|entry| entry.row.id.clone());
        let fields = vec![
            (field::TITLE.to_owned(), Secret::new(label.as_str())),
            (field::APP.to_owned(), Secret::new(app)),
            (field::ATTRIBUTES.to_owned(), Secret::new(text)),
            (field::CONTENT_TYPE.to_owned(), Secret::new(kind)),
            (field::SAVED.to_owned(), value),
        ];
        let names = vec![field::SAVED.to_owned()];
        let kept = beside(move || match id {
            Some(id) => {
                let fields = fields.into_iter();
                let fields = fields.map(|(name, value)| (name, Some(value))).collect();
                core.change(&by, &id, fields, &Use::Change { fields: names })?;
                Ok(id)
            }
            None => {
                let new = NewEntry {
                    fields,
                    ..NewEntry::new(Kind::App, "")
                };
                let what = Use::Keep {
                    fields: names,
                    changes: false,
                };
                core.keep(&by, new, false, &what, None).map(|kept| kept.id)
            }
        });
        let id = kept.await?.map_err(refused)?;
        let at = item_path(&id);
        self.0.show(bus.object_server(), &id).await?;
        match same {
            Some(_) => Self::item_changed(&signals, &at).await?,
            None => Self::item_created(&signals, &at).await?,
        }
        Ok((at, nothing()))
    }

    #[zbus(property)]
    async fn items(&self) -> Vec<OwnedObjectPath> {
        let all = self.0.all().await.unwrap_or_default();
        all.iter().map(|entry| item_path(&entry.row.id)).collect()
    }

    #[zbus(property)]
    async fn label(&self) -> String {
        "Login".into()
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        !*self.0.open.borrow()
    }

    #[zbus(property)]
    async fn created(&self) -> u64 {
        0
    }

    #[zbus(property)]
    async fn modified(&self) -> u64 {
        let all = self.0.all().await.unwrap_or_default();
        let newest = all.iter().map(|entry| seconds(entry.row.changed)).max();
        newest.unwrap_or(0)
    }

    #[zbus(signal)]
    async fn item_created(signals: &SignalEmitter<'_>, item: &OwnedObjectPath) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn item_changed(signals: &SignalEmitter<'_>, item: &OwnedObjectPath) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn item_deleted(signals: &SignalEmitter<'_>, item: &OwnedObjectPath) -> zbus::Result<()>;
}

fn seconds(at: Timestamp) -> u64 {
    u64::try_from(at.as_second()).unwrap_or(0)
}

struct Item(Arc<Apps>, Id);

impl Item {
    async fn entry(&self) -> Result<Details, Error> {
        self.0.one(&item_path(&self.1)).await
    }

    /// The entry, for whoever may have it.
    async fn mine(
        &self,
        header: &Header<'_>,
        bus: &Connection,
    ) -> Result<(Caller, Details), Error> {
        let who = self.0.caller(bus, header).await?;
        let entry = self.entry().await?;
        match self.0.may(&who, &entry) {
            May::Ask => Err(Error::IsLocked("Another program has saved it.".into())),
            _ => Ok((who, entry)),
        }
    }

    async fn set(
        &self,
        name: &str,
        text: String,
        header: Option<Header<'_>>,
        bus: &Connection,
    ) -> zbus::fdo::Result<()> {
        let denied = |why: Error| zbus::fdo::Error::AccessDenied(why.to_string());
        let header = header.ok_or_else(|| zbus::fdo::Error::AccessDenied("Who asks?".into()))?;
        if text.len() > LONGEST / 16 {
            return Err(denied(too_much()));
        }
        let (who, entry) = self.mine(&header, bus).await.map_err(denied)?;
        let fields = vec![(name.to_owned(), Some(Secret::new(text)))];
        self.change(who, &entry, fields).await.map_err(denied)
    }

    /// Changes it for the one that it belongs to. A yes for reading is none for this.
    async fn change(
        &self,
        who: Caller,
        entry: &Details,
        mut fields: Vec<(String, Option<Secret>)>,
    ) -> Result<(), Error> {
        if may(&who.by.who, entry, Timestamp::now()) == May::Ask {
            return Err(Error::IsLocked("Another program has saved it.".into()));
        }
        let app = Secret::new(name(&who.by.who));
        fields.push((field::APP.into(), Some(app)));
        let what = Use::Change {
            fields: vec![field::SAVED.into()],
        };
        let (core, id) = (self.0.core.clone(), self.1.clone());
        let changed = beside(move || core.change(&who.by, &id, fields, &what)).await?;
        changed.map_err(refused)
    }
}

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    async fn delete(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, Error> {
        let (who, entry) = self.mine(&header, bus).await?;
        if may(&who.by.who, &entry, Timestamp::now()) == May::Ask {
            return Err(Error::IsLocked("Another program has saved it.".into()));
        }
        let (core, id) = (self.0.core.clone(), self.1.clone());
        let deleted = beside(move || core.delete(&who.by, &[id])).await?;
        deleted.map_err(refused)?;
        let (bus, at) = (bus.clone(), item_path(&self.1));
        tokio::spawn(async move {
            bus.object_server().remove::<Item, _>(&at).await?;
            let signals = SignalEmitter::new(&bus, LOGIN)?;
            Collection::item_deleted(&signals, &at).await
        });
        Ok(nothing())
    }

    async fn get_secret(
        &self,
        session: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(Wrapped,), Error> {
        let (who, entry) = self.mine(&header, bus).await?;
        let secret = self.0.read(&who, &entry).await?;
        Ok((self.0.wrap(&secret, &entry, &session, &who.at)?,))
    }

    async fn set_secret(
        &self,
        secret: Wrapped,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        let (who, entry) = self.mine(&header, bus).await?;
        let kind = Secret::new(secret.3.as_str());
        let value = self.0.unwrap(secret, &who.at)?;
        let fields = vec![
            (field::CONTENT_TYPE.to_owned(), Some(kind)),
            (field::SAVED.to_owned(), Some(value)),
        ];
        self.change(who, &entry, fields).await
    }

    /// For whoever asks. Without that, an app would wait for a password that it can have with a click.
    #[zbus(property)]
    async fn locked(
        &self,
        #[zbus(header)] header: Option<Header<'_>>,
        #[zbus(connection)] bus: &Connection,
    ) -> bool {
        let (Some(header), true) = (header, *self.0.open.borrow()) else {
            return true;
        };
        let who = self.0.who(bus, &header).await;
        let (Ok(who), Ok(entry)) = (who, self.entry().await) else {
            return true;
        };
        self.0.may(&who, &entry) == May::Ask
    }

    #[zbus(property)]
    async fn attributes(&self) -> HashMap<String, String> {
        let entry = self.entry().await;
        let own = entry.map(|entry| attributes(&entry)).unwrap_or_default();
        own.into_iter().collect()
    }

    #[zbus(property)]
    async fn set_attributes(
        &self,
        own: HashMap<String, String>,
        #[zbus(header)] header: Option<Header<'_>>,
        #[zbus(connection)] bus: &Connection,
    ) -> zbus::fdo::Result<()> {
        let own: BTreeMap<_, _> = own.into_iter().collect();
        let own = serde_json::to_string(&own);
        let own = own.map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        self.set(field::ATTRIBUTES, own, header, bus).await
    }

    #[zbus(property)]
    async fn label(&self) -> String {
        let entry = self.entry().await;
        entry.map(|entry| entry.row.title).unwrap_or_default()
    }

    #[zbus(property)]
    async fn set_label(
        &self,
        label: String,
        #[zbus(header)] header: Option<Header<'_>>,
        #[zbus(connection)] bus: &Connection,
    ) -> zbus::fdo::Result<()> {
        self.set(field::TITLE, label, header, bus).await
    }

    #[zbus(property)]
    async fn created(&self) -> u64 {
        let entry = self.entry().await;
        entry.map_or(0, |entry| seconds(entry.row.made))
    }

    #[zbus(property)]
    async fn modified(&self) -> u64 {
        let entry = self.entry().await;
        entry.map_or(0, |entry| seconds(entry.row.changed))
    }
}

struct Prompt {
    apps: Arc<Apps>,
    who: Caller,
    wants: Vec<Details>,
    at: OwnedObjectPath,
    /// The program doesn't want it any more.
    over: Arc<tokio::sync::Notify>,
}

/// The place of a question among those that are open.
struct Place(Arc<Apps>, String);

impl Place {
    fn take(apps: &Arc<Apps>, whose: &str) -> Option<Place> {
        let mut asks = lock(&apps.asks);
        let is_free = asks.len() < QUESTIONS && !asks.iter().any(|one| one == whose);
        is_free.then(|| {
            asks.push(whose.into());
            Place(apps.clone(), whose.into())
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        lock(&self.0.asks).retain(|one| *one != self.1);
    }
}

/// One question for each app whose passwords these are, until somebody says no. Returns what the owner has allowed.
fn ask(core: &dyn Core, by: &Asker, wants: &[Details]) -> Vec<(Id, Secret)> {
    let mut of: BTreeMap<String, Vec<&Details>> = BTreeMap::new();
    for entry in wants {
        // What nobody knows is asked about one by one.
        let whose = match doma_keys::apps::of(entry) {
            nobody if nobody.is_empty() => format!("?{}", entry.row.id),
            app => app,
        };
        of.entry(whose).or_default().push(entry);
    }
    let mut given = Vec::new();
    for entries in of.into_values() {
        let mut what = what(entries[0]);
        if let Use::AppPassword { stays, .. } = &mut what {
            *stays = entries
                .iter()
                .all(|entry| plain_field(entry, field::APP).is_empty());
        }
        let ids: Vec<Id> = entries.iter().map(|entry| entry.row.id.clone()).collect();
        match core.use_apps(by, &ids, &what) {
            Ok(secrets) => {
                for (id, secret) in secrets {
                    if let Use::AppPassword { stays: true, .. } = what
                        && let Err(why) = core.give_to_app(&id, &name(&by.who))
                    {
                        tracing::warn!("The next time, this app is asked about again: {why}");
                    }
                    given.push((id, secret));
                }
            }
            Err(why) => {
                tracing::info!("An app didn't get a password: {why}");
                break;
            }
        }
    }
    given
}

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    /// The answer comes as a signal, so that nobody's patience ends while the owner still reads.
    async fn prompt(
        &self,
        _window: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
        #[zbus(signal_emitter)] signals: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        if sender(&header) != self.who.at {
            return Err(Error::NoSuchObject("It is somebody else's.".into()));
        }
        let place = Place::take(&self.apps, &self.who.at);
        let (apps, wants) = (self.apps.clone(), self.wants.clone());
        let (by, at) = (self.who.by.clone(), self.who.at.clone());
        let (send, answer) = tokio::sync::oneshot::channel();
        let is_free = place.is_some();
        if is_free {
            // It can take minutes, and must not take the place of what is quick.
            let core = apps.core.clone();
            thread::spawn(move || {
                let _ = send.send(ask(&*core, &by, &wants));
                drop(place);
            });
        }
        let to = header.sender().map(|sender| sender.to_owned());
        let signals = signals.to_owned();
        let (bus, own, over) = (bus.clone(), self.at.clone(), self.over.clone());
        tokio::spawn(async move {
            let given = tokio::select! {
                given = answer => given.unwrap_or_default(),
                // The window stays until the owner answers, and this program gets nothing from that any more.
                () = over.notified() => Vec::new(),
            };
            let allowed: Vec<_> = given.iter().map(|(id, _)| item_path(id)).collect();
            let since = Instant::now();
            let given = given.into_iter();
            let given = given.map(|(id, secret)| ((at.clone(), id), (since, secret)));
            // It may have been locked while the window was open.
            if *apps.open.borrow() {
                lock(&apps.given).extend(given);
            }
            let dismissed = allowed.is_empty();
            let result = Variant::from(allowed);
            let signals = match to {
                Some(to) => signals.set_destination(to.into()),
                None => signals,
            };
            let told = Self::completed(&signals, dismissed, result).await;
            apps.is_over(&at, &own);
            let _ = bus.object_server().remove::<Prompt, _>(&own).await;
            // Nobody who has asked once keeps a password in here.
            tokio::time::sleep(GIVEN).await;
            lock(&apps.given).retain(|_, (since, _)| since.elapsed() < GIVEN);
            told
        });
        Ok(())
    }

    async fn dismiss(&self, #[zbus(header)] header: Header<'_>) {
        if sender(&header) == self.who.at {
            self.over.notify_one();
        }
    }

    #[zbus(signal)]
    async fn completed(
        signals: &SignalEmitter<'_>,
        dismissed: bool,
        result: Variant<'_>,
    ) -> zbus::Result<()>;
}
