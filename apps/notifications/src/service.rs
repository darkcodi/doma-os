//! The notifications on the bus: the [standard interface](https://specifications.freedesktop.org/notification-spec/latest/) for
//! apps, and `os.doma.Notifications1` for the taskbar.
//!
//! Every call is passed on as a [`Call`], so that all state is in one place. The caller waits for the answer, and nobody else
//! does.

use crate::model::{Asked, Effect, Urgency};
use crate::picture;
use crate::refused::{self, Guard};
use crate::starts;
use doma_bus::{Error, NOTIFICATIONS, SessionProxy};
use doma_taskbar::installed::{AsOf, Places};
use doma_taskbar::model::apps::{Catalog, Icon};
use doma_taskbar::model::tray::Picture;
use doma_who::Reader;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use zbus::fdo::{DBusProxy, RequestNameFlags};
use zbus::message::{Header, Type};
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant};

const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";
/// The hint with an address such as `doma:explorer/show/~/Downloads/notes.txt`: a click leads there.
const ADDRESS: &str = "x-doma-address";
/// How long an app may take to open.
const PATIENCE: Duration = Duration::from_secs(20);
/// A sound that comes later than this belongs to nothing any more.
const SOON: Duration = Duration::from_secs(2);

/// Somebody wants something.
#[derive(Debug)]
pub enum Call {
    /// Answered with the number of the notification.
    Notify(Box<Asked>, oneshot::Sender<u32>),
    Close(u32),
    /// Answered with a list of `types::Missed` as JSON.
    Missed(oneshot::Sender<String>),
    Seen,
    MarkRead(Vec<u32>),
    /// Answered with whether it was still there.
    Answer(u32, String, oneshot::Sender<bool>),
    Forget(Vec<u32>),
    /// An app has left the bus.
    Left(String),
    /// The session was locked or opened.
    Locked(bool),
}

type Calls = mpsc::UnboundedSender<Call>;

/// Says which app a process belongs to, if that app is in a room of its own.
pub type Rooms = fn(u32) -> Option<String>;

/// Which apps there are and where their pictures are.
#[derive(Debug)]
pub struct Apps {
    places: Places,
    known: Mutex<(AsOf, Arc<Catalog>)>,
    rooms: Rooms,
    /// Who knows what was refused.
    guard: Arc<Guard>,
}

impl Default for Apps {
    fn default() -> Apps {
        Apps {
            places: Places::default(),
            known: Mutex::default(),
            rooms: |pid| doma_bus::scope::room_of(Path::new("/proc"), pid),
            guard: Arc::default(),
        }
    }
}

impl Apps {
    /// Reads the disk.
    pub fn read(places: Places) -> Apps {
        let apps = Apps {
            places,
            ..Apps::default()
        };
        apps.catalog();
        apps
    }

    pub fn with_guard(self, guard: Guard) -> Apps {
        Apps {
            guard: Arc::new(guard),
            ..self
        }
    }

    /// Another way to find out which app a process belongs to, for tests.
    pub fn with_rooms(self, rooms: Rooms) -> Apps {
        Apps { rooms, ..self }
    }

    /// The app in a room that has sent this.
    async fn room(&self, header: &Header<'_>, bus: &Connection) -> Option<String> {
        let sender = header.sender()?.to_owned();
        let known = DBusProxy::new(bus).await.ok()?;
        let known = known.get_connection_credentials(sender.into()).await;
        (self.rooms)(known.ok()?.process_id()?)
    }

    /// The apps as they are now. One that was installed a moment ago may have something to say already. Looks at the disk, and
    /// reads it only if something has changed there.
    fn catalog(&self) -> Arc<Catalog> {
        let now = self.places.as_of();
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if known.0 != now {
            *known = (now, Arc::new(self.places.read()));
        }
        Arc::clone(&known.1)
    }

    /// The picture of an app by its short name or the ID of its desktop file.
    pub fn picture(&self, entry: Option<&str>) -> Picture {
        let app = entry.and_then(|entry| self.catalog().find(entry));
        Picture::Icon(app.map_or_else(|| Icon::look("app"), |app| app.icon))
    }
}

/// Everything that the hints of a call say.
struct Hints(HashMap<String, OwnedVariant>);

impl Hints {
    fn yes(&self, name: &str) -> bool {
        match self.0.get(name).map(|value| &**value) {
            Some(Variant::Bool(yes)) => *yes,
            // Some libraries send a number.
            Some(Variant::U8(n)) => *n != 0,
            Some(Variant::I32(n)) => *n != 0,
            _ => false,
        }
    }

    fn text(&self, name: &str) -> Option<String> {
        match self.0.get(name).map(|value| &**value) {
            Some(Variant::Str(text)) if !text.is_empty() => Some(text.to_string()),
            _ => None,
        }
    }

    fn urgency(&self) -> Urgency {
        match self.0.get("urgency").map(|value| &**value) {
            Some(Variant::U8(n)) => Urgency::from_byte(*n),
            Some(Variant::I32(n)) => Urgency::from_byte(u8::try_from(*n).unwrap_or(1)),
            Some(Variant::U32(n)) => Urgency::from_byte(u8::try_from(*n).unwrap_or(1)),
            _ => Urgency::Normal,
        }
    }

    fn pixels(&mut self, names: &[&str]) -> Option<Picture> {
        let value = names.iter().find_map(|name| self.0.remove(*name))?;
        let Variant::Structure(data) = Variant::from(value) else {
            return None;
        };
        let data: picture::ImageData = data.try_into().ok()?;
        picture::read(data).map(|pixels| Picture::Pixels(Arc::new(pixels)))
    }
}

/// A picture by name, by path or by `file://` address.
fn by_name(name: &str, places: &Places) -> Option<Picture> {
    let name = match name.strip_prefix("file://") {
        // Everything that isn't plain is written as `%20`.
        Some(path) => decode(path)?,
        None => name.to_owned(),
    };
    if !name.starts_with('/') && doma_look_has(&name) {
        return Some(Picture::Icon(Icon::look(&name)));
    }
    places
        .icon(&name, None::<&Path>)
        .map(|file| Picture::Icon(Icon::File(file)))
}

fn doma_look_has(name: &str) -> bool {
    doma_look::icon_names().any(|icon| icon == name)
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        if first != b'%' {
            bytes.push(first);
            rest = after;
            continue;
        }
        let (code, after) = after.split_at_checked(2)?;
        bytes.push(u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok()?);
        rest = after;
    }
    String::from_utf8(bytes).ok()
}

struct Standard {
    calls: Calls,
    apps: Arc<Apps>,
}

impl Standard {
    /// Whoever sent the hint has nothing to say about what the balloon says. No number is for no balloon.
    async fn starts(&self) -> zbus::fdo::Result<u32> {
        let failed = |error: Error| zbus::fdo::Error::Failed(error.to_string());
        let Some((asked, ids)) = starts::balloon().await.map_err(failed)? else {
            return Ok(0);
        };
        let number = show(&self.calls, asked).await.ok_or_else(gone)?;
        if let Err(error) = starts::told(ids).await {
            tracing::warn!("This balloon comes again after the next sign-in: {error}");
        }
        Ok(number)
    }

    /// Something was refused. Whoever sent the hint has nothing to say about what the balloon says. No number is for no balloon.
    async fn refused(&self) -> zbus::fdo::Result<u32> {
        let balloon = self.apps.guard.balloon().await;
        match balloon.map_err(|error| zbus::fdo::Error::Failed(error.to_string()))? {
            Some(asked) => show(&self.calls, asked).await.ok_or_else(gone),
            None => Ok(0),
        }
    }
}

/// Shows a notification of this program itself, and returns its number.
async fn show(calls: &Calls, asked: Asked) -> Option<u32> {
    let (answer, number) = oneshot::channel();
    calls.send(Call::Notify(Box::new(asked), answer)).ok()?;
    number.await.ok()
}

fn gone() -> zbus::fdo::Error {
    zbus::fdo::Error::Failed("Doma's notifications are about to end.".into())
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Standard {
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> zbus::fdo::Result<u32> {
        let mut hints = Hints(hints);
        if hints.yes(starts::HINT) && self.apps.room(&header, bus).await.is_none() {
            return self.starts().await;
        }
        // The owner has let no such app speak for another one, or for Doma. So it neither chooses its name nor leads into Doma's windows.
        let room = self.apps.room(&header, bus).await;
        let is_free = room.is_none();
        if is_free && hints.yes(refused::HINT) {
            return self.refused().await;
        }
        let app_name = room.clone().unwrap_or(app_name);
        let entry = room.or_else(|| hints.text("desktop-entry"));
        let apps = Arc::clone(&self.apps);
        let catalog = tokio::task::spawn_blocking(move || apps.catalog());
        let catalog = catalog.await.unwrap_or_default();
        let known = entry
            .as_deref()
            .and_then(|entry| catalog.find(entry))
            // Many old apps say only their name.
            .or_else(|| catalog.find(&app_name));
        let picture = hints
            .pixels(&["image-data", "image_data"])
            .or_else(|| {
                let path = hints
                    .text("image-path")
                    .or_else(|| hints.text("image_path"));
                by_name(&path?, &self.apps.places)
            })
            .or_else(|| by_name(&app_icon, &self.apps.places))
            .or_else(|| known.as_ref().map(|app| Picture::Icon(app.icon.clone())))
            .or_else(|| hints.pixels(&["icon_data"]))
            // Doma itself, and apps that say only their name.
            .or_else(|| {
                let name = app_name.to_lowercase();
                doma_look_has(&name).then(|| Picture::Icon(Icon::look(&name)))
            });
        let asked = Asked {
            sender: header.sender().map(|s| s.to_string()).unwrap_or_default(),
            app: known.as_ref().map_or(app_name, |app| app.name.clone()),
            app_icon: known.as_ref().map(|app| app.icon.clone()),
            entry: known.map(|app| app.id).or(entry),
            address: hints.text(ADDRESS).filter(|_| is_free),
            replaces: replaces_id,
            title: summary,
            text: body,
            actions: actions
                .as_chunks::<2>()
                .0
                .iter()
                // The key of a button can be such an address, too.
                .filter(|pair| is_free || !pair[0].starts_with("doma:"))
                .filter(|pair| !refused::is_button(&pair[0]))
                .map(|pair| (pair[0].clone(), pair[1].clone()))
                .collect(),
            urgency: hints.urgency(),
            transient: hints.yes("transient"),
            resident: hints.yes("resident"),
            picture,
            timeout: expire_timeout,
            // Doma doesn't offer to play what an app names there, so the app does that by itself.
            silent: hints.yes("suppress-sound")
                || hints.text("sound-name").is_some()
                || hints.text("sound-file").is_some(),
            allows: Vec::new(),
        };
        let (answer, number) = oneshot::channel();
        self.calls
            .send(Call::Notify(Box::new(asked), answer))
            .map_err(|_| gone())?;
        number.await.map_err(|_| gone())
    }

    fn close_notification(&self, id: u32) -> zbus::fdo::Result<()> {
        self.calls.send(Call::Close(id)).map_err(|_| gone())
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec![
            "actions",
            "body",
            "body-markup",
            "icon-static",
            "persistence",
        ]
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("Doma", "Doma OS", env!("CARGO_PKG_VERSION"), "1.3")
    }

    // For the description of the interface. They are sent to one app alone, see `Service::perform`.
    #[zbus(signal)]
    async fn notification_closed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn action_invoked(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn activation_token(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        activation_token: &str,
    ) -> zbus::Result<()>;
}

struct ForTaskbar {
    calls: Calls,
}

fn ending() -> Error {
    Error::Unavailable("Doma's notifications are about to end.".into())
}

#[zbus::interface(name = "os.doma.Notifications1")]
impl ForTaskbar {
    async fn missed(&self) -> Result<String, Error> {
        let (answer, list) = oneshot::channel();
        self.calls
            .send(Call::Missed(answer))
            .map_err(|_| ending())?;
        list.await.map_err(|_| ending())
    }

    fn seen(&self) -> Result<(), Error> {
        self.calls.send(Call::Seen).map_err(|_| ending())
    }

    fn mark_read(&self, ids: Vec<u32>) -> Result<(), Error> {
        self.calls.send(Call::MarkRead(ids)).map_err(|_| ending())
    }

    async fn answer(
        &self,
        id: u32,
        action: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        if action == starts::ALLOW {
            // A click in the list of the taskbar, or a program that says so?
            let sender = header.sender().map(|sender| sender.to_owned());
            let judged = match &sender {
                Some(sender) => doma_guard::caller(bus, &Reader::default(), sender).await,
                None => None,
            };
            let part = judged.as_ref().and_then(|(chain, _)| chain.part_of_doma());
            if part != Some("doma-taskbar") {
                return Err(Error::Denied("Only a click can allow that.".into()));
            }
        }
        let (answer, there) = oneshot::channel();
        self.calls
            .send(Call::Answer(id, action, answer))
            .map_err(|_| ending())?;
        match there.await.map_err(|_| ending())? {
            true => Ok(()),
            false => Err(Error::NotFound(
                "The app has taken this notification back.".into(),
            )),
        }
    }

    fn forget(&self, ids: Vec<u32>) -> Result<(), Error> {
        self.calls.send(Call::Forget(ids)).map_err(|_| ending())
    }

    #[zbus(signal)]
    pub async fn missed_changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::Result<()>;
}

/// The connection of the notifications to the bus.
#[derive(Debug)]
pub struct Service {
    guard: Arc<Guard>,
    connection: Connection,
    calls: Calls,
    /// One for each app that may still get an answer.
    watched: HashMap<String, JoinHandle<()>>,
    lock: JoinHandle<()>,
}

impl Drop for Service {
    fn drop(&mut self) {
        self.lock.abort();
        self.watched.values().for_each(JoinHandle::abort);
    }
}

/// Another program shows the notifications already.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("Another program shows the notifications of this session already.")]
    Taken,
    #[error("The session bus can't be used: {0}")]
    Bus(#[from] zbus::Error),
}

impl Service {
    /// Takes the name on the bus. From then on, `calls` gets everything that anybody wants.
    pub async fn start(
        connection: Connection,
        apps: Arc<Apps>,
        calls: Calls,
    ) -> Result<Service, StartError> {
        let guard = apps.guard.clone();
        let standard = Standard {
            calls: calls.clone(),
            apps,
        };
        let for_taskbar = ForTaskbar {
            calls: calls.clone(),
        };
        let objects = connection.object_server();
        objects.at(PATH, standard).await?;
        objects.at(NOTIFICATIONS.path, for_taskbar).await?;
        // Before the name, so that nothing shows on a locked screen.
        let lock = follow_lock(&connection, calls.clone()).await;
        let service = Service {
            guard,
            connection,
            calls,
            watched: HashMap::new(),
            lock,
        };
        service.claim().await?;
        service.say_what_is_protected();
        Ok(service)
    }

    /// After the update that brought it, once.
    fn say_what_is_protected(&self) {
        let (guard, calls) = (self.guard.clone(), self.calls.clone());
        tokio::spawn(async move {
            if let Some(asked) = guard.beginning().await
                && show(&calls, asked).await.is_some()
            {
                guard.knows();
            }
        });
    }

    /// Takes the name, or takes it back after [`release`](Service::release).
    pub async fn claim(&self) -> Result<(), StartError> {
        let flags = RequestNameFlags::DO_NOT_QUEUE;
        match self
            .connection
            .request_name_with_flags(INTERFACE, flags)
            .await
        {
            Ok(_) => Ok(()),
            Err(zbus::Error::NameTaken) => Err(StartError::Taken),
            Err(e) => Err(StartError::Bus(e)),
        }
    }

    /// Gives the name back, to end. Calls that were on their way still arrive. Later ones start the program again.
    pub async fn release(&self) {
        if let Err(e) = self.connection.release_name(INTERFACE).await {
            tracing::warn!("the name on the bus can't be given back: {e}");
        }
    }

    /// Tells everybody what follows from a click or from time. Opening an app can take a while, and nobody waits for it.
    pub async fn perform(&self, effects: Vec<Effect>, token: &str) {
        for effect in effects {
            let result = match &effect {
                Effect::Closed { sender, id, reason } => {
                    self.tell(sender, "NotificationClosed", &(*id, *reason as u32))
                        .await
                }
                Effect::Chosen { sender, id, key } => {
                    let token = match token {
                        "" => Ok(()),
                        token => self.tell(sender, "ActivationToken", &(*id, token)).await,
                    };
                    match token {
                        Ok(()) => {
                            self.tell(sender, "ActionInvoked", &(*id, key.as_str()))
                                .await
                        }
                        Err(e) => Err(e),
                    }
                }
                Effect::Open { app, files } => {
                    let (connection, app, token) =
                        (self.connection.clone(), app.clone(), token.to_owned());
                    let files = files.clone();
                    tokio::spawn(async move {
                        if let Err(e) = open(&connection, &app, &files, &token).await {
                            tracing::warn!("{app} can't be opened: {e}");
                        }
                    });
                    Ok(())
                }
                Effect::AllowStart(ids) => {
                    let (ids, calls) = (ids.clone(), self.calls.clone());
                    tokio::spawn(async move {
                        if let Err(error) = starts::allow(ids).await {
                            tracing::warn!("Nothing came back: {error}");
                            show(&calls, starts::failure(&error)).await;
                        }
                    });
                    Ok(())
                }
                Effect::AllowFile(number) => {
                    let (guard, calls, number) = (self.guard.clone(), self.calls.clone(), *number);
                    tokio::spawn(async move {
                        if let Some(asked) = guard.allow(number).await {
                            show(&calls, asked).await;
                        }
                    });
                    Ok(())
                }
                Effect::Sound => {
                    let connection = self.connection.clone();
                    tokio::spawn(async move {
                        let tell = async {
                            let session = SessionProxy::new(&connection).await?;
                            session.sound("notification").await
                        };
                        match tokio::time::timeout(SOON, tell).await {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => tracing::debug!("no sound: {e}"),
                            Err(_) => tracing::debug!("no sound: the session doesn't answer"),
                        }
                    });
                    Ok(())
                }
                Effect::Missed => {
                    let objects = self.connection.object_server();
                    match objects.interface::<_, ForTaskbar>(NOTIFICATIONS.path).await {
                        Ok(interface) => {
                            ForTaskbar::missed_changed(interface.signal_emitter()).await
                        }
                        Err(e) => Err(e),
                    }
                }
            };
            if let Err(e) = result {
                tracing::warn!("nobody was told about {effect:?}: {e}");
            }
        }
    }

    /// Only the app that a notification came from hears about it.
    async fn tell<B>(&self, sender: &str, signal: &str, body: &B) -> zbus::Result<()>
    where
        B: serde::Serialize + zbus::DynamicType + Sync,
    {
        self.connection
            .emit_signal(Some(sender), PATH, INTERFACE, signal, body)
            .await
    }

    /// Says when one of these leaves the bus, and forgets about all others.
    pub async fn watch(&mut self, senders: Vec<String>) {
        self.watched.retain(|sender, task| {
            let stays = senders.contains(sender);
            if !stays {
                task.abort();
            }
            stays
        });
        for sender in senders {
            if !self.watched.contains_key(&sender) {
                let work =
                    wait_for_end(self.connection.clone(), sender.clone(), self.calls.clone());
                self.watched.insert(sender, tokio::spawn(work));
            }
        }
    }
}

async fn open(
    connection: &Connection,
    app: &str,
    files: &[String],
    token: &str,
) -> Result<(), String> {
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let work = async {
        let session = SessionProxy::new(connection).await?;
        session.open(app, &files, token).await
    };
    match tokio::time::timeout(PATIENCE, work).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("the session manager doesn't answer".into()),
    }
}

async fn wait_for_end(connection: Connection, sender: String, calls: Calls) {
    let work = async {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")
            .interface("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .arg(0, sender.as_str())
            .build()?;
        let mut changes = MessageStream::for_match_rule(rule, &connection, None).await?;
        let bus = DBusProxy::new(&connection).await?;
        // It may have gone before anybody listened, as `notify-send` always does.
        let name = zbus::names::BusName::try_from(sender.as_str())?;
        if !bus.name_has_owner(name).await? {
            return Ok(());
        }
        // The only change there can be for a unique name is its end.
        changes.next().await;
        zbus::Result::Ok(())
    };
    if let Err(e) = work.await {
        tracing::debug!("{sender} can't be watched: {e}");
    }
    let _ = calls.send(Call::Left(sender));
}

/// Passes on whether the session is locked, first of all how it is now.
async fn follow_lock(connection: &Connection, calls: Calls) -> JoinHandle<()> {
    let session = async {
        let session = SessionProxy::new(connection).await?;
        let changes = session.receive_locked_changed().await;
        let locked = tokio::time::timeout(Duration::from_secs(2), session.locked()).await;
        zbus::Result::Ok((changes, matches!(locked, Ok(Ok(true)))))
    };
    match session.await {
        Ok((mut changes, locked)) => {
            let _ = calls.send(Call::Locked(locked));
            tokio::spawn(async move {
                while let Some(change) = changes.next().await {
                    if let Ok(locked) = change.get().await
                        && calls.send(Call::Locked(locked)).is_err()
                    {
                        break;
                    }
                }
            })
        }
        Err(e) => {
            tracing::warn!("nobody says whether the session is locked: {e}");
            tokio::spawn(async {})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_files_are_read() {
        assert_eq!(decode("/a%20b/%C3%A4.png").as_deref(), Some("/a b/ä.png"));
        for bad in ["%", "%2", "%zz", "%ff"] {
            assert_eq!(decode(bad), None);
        }
        let places = Places::default();
        assert_eq!(by_name("file:///no/such/file.png", &places), None);
        assert_eq!(by_name("", &places), None);
        assert_eq!(
            by_name("warn", &places),
            Some(Picture::Icon(Icon::look("warn")))
        );
    }
}
