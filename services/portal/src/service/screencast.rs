//! `org.freedesktop.impl.portal.ScreenCast`: sharing displays and windows in a call.
//!
//! An app makes a session, says what it would like, and starts it. Then the owner picks what the app sees, and only that
//! becomes a stream. It ends when the app ends the session, when the owner ends it in the taskbar, when the window is closed,
//! when the screen is locked, and when xdg-desktop-portal goes.
//!
//! If the app asked for it and the owner agreed, the choice is remembered. The next time, the same displays and windows are
//! shared without a question. If one of them isn't there, the owner is asked again.
//!
//! For an app in a room, what counts is in the permission service. With **Ask**, each time is a question. After **Always allow**, the app
//! gets the same again, or the whole screen, without one.

mod managed;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use tokio::sync::{Notify, oneshot};
use zbus::{
    OwnedObjectPath, OwnedVariant, Variant, fdo, message::Header, object_server::SignalEmitter,
};

use super::{
    Busy, Portal, Reply, asking, declined, ended, only_the_frontend,
    options::{self, Options},
    sharing::{Sharing, Told},
    value,
};
use crate::{
    cast::{self, Cast, Started},
    dialogs::{
        Answer, Request, ShareRequest,
        share::{Kind, Source},
    },
    rooms,
};
use doma_permissions::Level;

/// Kinds of sources, as the portal counts them.
const DISPLAYS: u32 = 1;
const WINDOWS: u32 = 2;

/// Whether the pointer is in the picture.
const HIDDEN: u32 = 1;
const EMBEDDED: u32 = 2;

/// The first two parts of what is remembered. The third one is ours.
const VENDOR: &str = "Doma";
const VERSION: u32 = 1;

/// What the app would like.
#[derive(Debug, Clone, Default)]
struct Wish {
    displays: bool,
    windows: bool,
    multiple: bool,
    cursor: bool,
    /// 0 is not at all, 1 for as long as the app runs, 2 until the owner takes it back.
    persist: u32,
    remembered: Vec<Known>,
}

/// A source, so that it can be found again. Windows have another ID each time, so they are known by app and title.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Known {
    display: bool,
    name: String,
    app: String,
}

impl Known {
    fn of(source: &Source) -> Known {
        match source.kind {
            Kind::Screen => Known {
                display: true,
                name: source.name.clone(),
                app: String::new(),
            },
            Kind::Window => Known {
                display: false,
                name: source.name.clone(),
                app: source.detail.clone(),
            },
        }
    }
}

type Raw = (String, u32, OwnedVariant);

fn remember(sources: &[Known]) -> OwnedVariant {
    let list: Vec<(bool, String, String)> = sources
        .iter()
        .map(|known| (known.display, known.name.clone(), known.app.clone()))
        .collect();
    value((VENDOR.to_owned(), VERSION, Variant::from(list)))
}

/// Whatever another desktop has stored there is as good as nothing.
fn recall(options: &Options) -> Vec<Known> {
    let Some((vendor, version, data)) = options::get::<Raw>(options, "restore_data") else {
        return Vec::new();
    };
    if vendor != VENDOR || version != VERSION {
        return Vec::new();
    }
    // It comes back with one more wrapping than it was sent with.
    let data = match Variant::from(data) {
        Variant::Variant(inner) => *inner,
        other => other,
    };
    let list = Vec::<(bool, String, String)>::try_from(data).unwrap_or_default();
    list.into_iter()
        .map(|(display, name, app)| Known { display, name, app })
        .collect()
}

/// The IDs of everything that was shared before, if all of it is there and the app may see that kind.
fn find(remembered: &[Known], there: &[Source], wish: &Wish) -> Option<Vec<String>> {
    if remembered.is_empty() || remembered.len() > 1 && !wish.multiple {
        return None;
    }
    let mut found: Vec<String> = Vec::new();
    for known in remembered {
        if known.display && !wish.displays || !known.display && !wish.windows {
            return None;
        }
        let source = there
            .iter()
            .find(|source| Known::of(source) == *known && !found.contains(&source.id))?;
        found.push(source.id.clone());
    }
    Some(found)
}

/// A session of an app.
pub(super) struct Shared {
    peer: Option<Arc<managed::Peer>>,
    /// Removing the session also cancels an open picker or a stream
    /// still waiting for PipeWire. Only one Start may be in flight.
    starting: Option<oneshot::Sender<()>>,
    wish: Wish,
    casts: Vec<Cast>,
    indicator: Option<Indicator>,
    /// Ends it when the owner takes the right away from an app in a room.
    _watch: Option<Indicator>,
    /// What the taskbar says about it.
    pub(super) told: Option<doma_bus::types::Shared>,
    /// For as long as something is shared, this program goes on.
    _busy: Option<Busy>,
    pub(super) over: Arc<Notify>,
}

impl Shared {
    fn check(
        &self,
        header: &Header<'_>,
        request: &str,
        session: &str,
        app: &str,
    ) -> fdo::Result<()> {
        if (self.peer.is_some() || doma_launch_proof::active())
            && !rooms::same_connection(request, session)
        {
            return Err(rooms::denied());
        }
        if let Some(peer) = &self.peer {
            peer.check(header, app)?;
        }
        Ok(())
    }

    fn starting(&self) -> bool {
        self.starting
            .as_ref()
            .is_some_and(|cancel| !cancel.is_closed())
    }
}

pub(super) type Sessions = Arc<Mutex<HashMap<OwnedObjectPath, Shared>>>;
/// One private connection per session. The compositor needs no bus access and knows no
/// session handles. Dropping it removes all this session's strips, even after a crash.
struct Indicator(tokio::task::AbortHandle);
impl Drop for Indicator {
    fn drop(&mut self) {
        self.0.abort();
    }
}
impl Indicator {
    fn show(
        places: &crate::cast::Places,
        app: String,
        sources: Vec<String>,
        over: Arc<Notify>,
    ) -> Option<Self> {
        use doma_desktop::{Client, ClientEvent, ToCompositor, ToProgram};
        use std::os::fd::AsFd;
        let connection = match &places.desktop {
            Some(shell) => Client::connect_to(
                &shell.with_file_name("desktop.sock"),
                "portal",
                env!("CARGO_PKG_VERSION"),
            )
            .map(Some),
            None => Client::connect("portal", env!("CARGO_PKG_VERSION")),
        };
        let mut client = match connection {
            Ok(client) => client?,
            Err(error) => {
                tracing::warn!("Only the taskbar will show sharing: {error}");
                return None;
            }
        };
        let fd = client.as_fd().try_clone_to_owned().ok()?;
        // SAFETY: AsyncFd owns this duplicate descriptor until it unregisters it.
        let ready = unsafe {
            tokio::io::unix::AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE)
        }
        .ok()?;
        client.send(&ToCompositor::Sharing { app, sources });
        Some(Self(
            tokio::spawn(async move {
                while let Ok(mut signal) = ready.readable().await {
                    signal.clear_ready();
                    for event in client.dispatch() {
                        match event {
                            ClientEvent::Line(ToProgram::StopSharing) => {
                                over.notify_one();
                                return;
                            }
                            ClientEvent::Gone => return,
                            ClientEvent::Line(
                                ToProgram::Sync { request }
                                | ToProgram::Idle { request }
                                | ToProgram::Save { request },
                            ) => client.answer(request, Ok(())),
                            ClientEvent::Line(line) => {
                                if let Some(request) = line.request() {
                                    client.answer(
                                        request,
                                        Err::<(), _>(doma_desktop::Refusal::new(
                                            doma_desktop::code::UNSUPPORTED,
                                            "This connection only stops sharing.",
                                        )),
                                    );
                                }
                            }
                        }
                    }
                }
            })
            .abort_handle(),
        ))
    }
}

/// `org.freedesktop.impl.portal.Session`.
struct Session {
    path: OwnedObjectPath,
    sessions: Sessions,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl Session {
    fn close(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        if let Some(shared) = lock(&self.sessions).get(&self.path) {
            if let Some(peer) = &shared.peer {
                peer.check(&header, "")?;
            }
            shared.over.notify_one();
        }
        Ok(())
    }

    #[zbus(signal)]
    async fn closed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

pub(super) fn lock(
    sessions: &Sessions,
) -> std::sync::MutexGuard<'_, HashMap<OwnedObjectPath, Shared>> {
    // Nothing in here can stop in the middle of a change.
    sessions.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct ScreenCast {
    portal: Portal,
    sessions: Sessions,
    told: Told,
}

/// What the app gets for one stream.
fn describe(started: &Started) -> (u32, HashMap<String, Variant<'static>>) {
    let mut about: HashMap<String, Variant<'static>> = HashMap::new();
    let (width, height) = started.size;
    let mut size = (width as i32, height as i32);
    if let Some(display) = &started.display {
        size = display.size;
        about.insert("position".into(), Variant::from(display.at));
        about.insert("source_type".into(), Variant::from(DISPLAYS));
    } else {
        about.insert("source_type".into(), Variant::from(WINDOWS));
    }
    about.insert("size".into(), Variant::from(size));
    if let Some(serial) = started.serial {
        about.insert("pipewire-serial".into(), Variant::from(serial));
    }
    (started.node, about)
}

impl ScreenCast {
    pub(super) fn new(portal: Portal, bus: zbus::Connection) -> Self {
        let sessions = Sessions::default();
        ScreenCast {
            portal,
            told: Told::new(bus, sessions.clone()),
            sessions,
        }
    }

    pub(super) fn sharing(&self) -> Sharing {
        Sharing::new(self.sessions.clone())
    }

    /// Everything that can be shared right now.
    async fn there_is(&self) -> Vec<Source> {
        let places = self.portal.places.clone();
        let sources = tokio::task::spawn_blocking(move || places.screen()?.sources()).await;
        match sources {
            Ok(Ok(sources)) => sources,
            Ok(Err(error)) => {
                tracing::warn!("Nothing can be shared: {error}");
                Vec::new()
            }
            Err(error) => {
                tracing::error!("Looking for something to share crashed: {error}");
                Vec::new()
            }
        }
    }

    /// Asks the owner, unless everything from the last time is there.
    async fn pick(
        &self,
        bus: &zbus::Connection,
        caller: &rooms::Caller,
        grant: Option<&managed::Grant>,
        app: &str,
        window: &str,
        wish: &Wish,
    ) -> Result<(Vec<String>, bool), Reply> {
        let room = caller.app();
        let level = match (grant, room) {
            (Some(grant), _) => Some(grant.initial),
            (None, Some(room)) => {
                Some(rooms::level(bus, room, doma_permissions::Kind::Screen, false).await)
            }
            (None, None) => None,
        };
        match level {
            Some(Level::No) => return Err(declined()),
            // Whatever the app remembers, each recording is a question.
            Some(Level::Ask) => {}
            Some(Level::Yes) => {
                let there = self.there_is().await;
                let screen = |source: &&Source| source.kind == Kind::Screen && wish.displays;
                let whole = || Some(vec![there.iter().find(screen)?.id.clone()]);
                if let Some(found) = find(&wish.remembered, &there, wish).or_else(whole) {
                    return Ok((found, true));
                }
            }
            None => {
                if !wish.remembered.is_empty()
                    && let Some(found) = find(&wish.remembered, &self.there_is().await, wish)
                {
                    return Ok((found, true));
                }
            }
        }
        let request = ShareRequest {
            picture: false,
            asking: asking(app, window),
            screens: wish.displays,
            windows: wish.windows,
            multiple: wish.multiple,
            remember: wish.persist > 0 && level.is_none(),
            always: level == Some(Level::Ask),
        };
        match self
            .portal
            .ask_about_screen(room, Request::Share(request))
            .await
        {
            Some(Answer::Shared {
                mut sources,
                remember,
            }) if !sources.is_empty() => {
                if !wish.multiple {
                    sources.truncate(1);
                }
                if let Some(room) = room
                    && remember
                {
                    if let Some(grant) = grant {
                        if !grant.valid().await || !caller.live() {
                            return Err(ended());
                        }
                        rooms::save_screen(&grant.service, room).await;
                    } else {
                        rooms::always_screen(bus, room).await;
                    }
                }
                Ok((sources, remember && wish.persist > 0))
            }
            Some(Answer::No) => Err(declined()),
            _ => Err(ended()),
        }
    }

    async fn begin(
        &self,
        bus: &zbus::Connection,
        session: &OwnedObjectPath,
        peer: Option<Arc<managed::Peer>>,
        over: Arc<Notify>,
        app: &str,
        window: &str,
    ) -> Reply {
        let Some(wish) = lock(&self.sessions)
            .get(session)
            .filter(|shared| Arc::ptr_eq(&shared.over, &over))
            .map(|shared| shared.wish.clone())
        else {
            return ended();
        };
        let legacy;
        let caller = if let Some(peer) = &peer {
            &peer.caller
        } else {
            let Ok(found) = self.portal.caller(bus, session.as_str(), app).await else {
                return ended();
            };
            // A newly managed caller needs its own pinned session.
            if found.managed() {
                return ended();
            }
            legacy = found;
            &legacy
        };
        let app = caller.app().unwrap_or(app);
        let (grant, watch) = if let Some(peer) = peer.clone() {
            let Ok((grant, lost)) =
                managed::Grant::watch(bus, app, move || peer.caller.live()).await
            else {
                return ended();
            };
            let stop = over.clone();
            let watch = tokio::spawn(async move {
                lost.await;
                stop.notify_one();
            });
            (Some(grant), Some(Indicator(watch.abort_handle())))
        } else {
            (None, None)
        };
        let picked = self
            .pick(bus, caller, grant.as_ref(), app, window, &wish)
            .await;
        // Something was recorded, or an old no stands in the way. After a no in the window, everybody knows.
        if let Some(grant) = &grant {
            rooms::note_use(&grant.service, app, doma_permissions::Request::Screen).await;
        } else if let Some(room) = caller.app() {
            rooms::used(bus, room, doma_permissions::Request::Screen).await;
        }
        let (sources, remembers) = match picked {
            Ok(picked) => picked,
            Err(reply) => return reply,
        };
        // Before they begin, because titles change.
        let mut there = self.there_is().await;
        there.retain(|source| sources.contains(&source.id));
        let known: Vec<Known> = match remembers {
            true => there.iter().map(Known::of).collect(),
            false => Vec::new(),
        };
        let told = doma_bus::types::Shared {
            id: session.to_string(),
            app: match asking(app, window).name {
                name if name.is_empty() => app.to_owned(),
                name => name,
            },
            sees: there.into_iter().map(|source| source.name).collect(),
        };
        let indicator = Indicator::show(
            &self.portal.places,
            asking(app, window).called(),
            sources.clone(),
            over.clone(),
        );
        let mut casts = Vec::new();
        let mut streams = Vec::new();
        for source in sources {
            let places = self.portal.places.clone();
            let over = over.clone();
            match cast::prepare(places, source, wish.cursor, move || over.notify_one()).await {
                Ok((cast, started)) => {
                    casts.push(cast);
                    streams.push(describe(&started));
                }
                Err(error) => {
                    tracing::warn!("A screen can't be shared: {error}");
                    return ended();
                }
            }
        }
        // No prepared source can deliver its first picture until every
        // source is ready and the same grant is still in force.
        if let Some(grant) = &grant
            && !grant.valid().await
        {
            return ended();
        }
        if !caller.live() {
            return ended();
        }
        match lock(&self.sessions).get_mut(session) {
            Some(shared) if Arc::ptr_eq(&shared.over, &over) => {
                for cast in &casts {
                    cast.allow();
                }
                shared.casts = casts;
                shared.indicator = indicator;
                shared._watch = watch.or_else(|| {
                    caller.app().map(|room| {
                        let ends = ends_with_the_right(bus.clone(), room.to_owned(), over.clone());
                        Indicator(tokio::spawn(ends).abort_handle())
                    })
                });
                shared.told = Some(told);
                shared._busy = Some(self.portal.busy());
            }
            // The app has ended it meanwhile. Dropping the streams stops them.
            _ => return ended(),
        }
        // The app gets nothing before the owner can see it.
        self.told.tell().await;
        let mut results = HashMap::from([("streams".to_owned(), value(streams))]);
        let persist = if known.is_empty() { 0 } else { wish.persist };
        results.insert("persist_mode".into(), value(persist));
        if persist > 0 {
            results.insert("restore_data".into(), remember(&known));
        }
        (0, results)
    }
}

/// Ends a recording as soon as the owner doesn't want this app to see the screen any more.
async fn ends_with_the_right(bus: zbus::Connection, app: String, over: Arc<Notify>) {
    use futures_util::StreamExt;
    let watched = async {
        let service = doma_bus::PermissionsProxy::new(&bus).await?;
        service.receive_permissions_changed().await
    };
    let mut changes = match watched.await {
        Ok(changes) => changes,
        Err(error) => return tracing::warn!("Only the taskbar can end this recording: {error}"),
    };
    let refused = || async {
        rooms::level(&bus, &app, doma_permissions::Kind::Screen, false).await == Level::No
    };
    while let Some(change) = changes.next().await {
        if change
            .args()
            .is_ok_and(|change| change.app == app || change.app.is_empty())
            && refused().await
        {
            return over.notify_one();
        }
    }
}

/// Waits for the end of a session, whoever ends it, and takes everything away.
async fn watch_over(
    bus: zbus::Connection,
    path: OwnedObjectPath,
    sessions: Sessions,
    over: Arc<Notify>,
    told: Told,
    lost: managed::Lifetime,
) {
    tokio::select! {
        () = over.notified() => {}
        () = lost => {}
    }
    // Dropping them ends the streams.
    drop(lock(&sessions).remove(&path));
    told.tell().await;
    let told = async {
        Session::closed(&SignalEmitter::new(&bus, &path)?).await?;
        bus.object_server().remove::<Session, _>(&path).await
    };
    if let Err(error) = told.await {
        tracing::debug!("Nobody heard that a session is over: {error}");
    }
}

/// Returns when xdg-desktop-portal has gone. Nobody could end the session any more.
async fn frontend_goes(bus: &zbus::Connection) {
    use futures_util::StreamExt;
    let watched = async {
        let proxy = fdo::DBusProxy::new(bus).await?;
        let changes = proxy.receive_name_owner_changed_with_args(&[(0, super::FRONTEND)]);
        changes.await
    };
    match watched.await {
        Ok(mut changes) => {
            // Any change means that it isn't the one that asked.
            changes.next().await;
        }
        Err(error) => {
            tracing::warn!("Nobody will notice when xdg-desktop-portal goes: {error}");
            std::future::pending::<()>().await;
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCast {
    async fn create_session(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: &str,
        _options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let (peer, lost) = managed::pin(
            &self.portal,
            bus,
            &header,
            handle.as_str(),
            session_handle.as_str(),
            app_id,
        )
        .await?;
        let session = Session {
            path: session_handle.clone(),
            sessions: self.sessions.clone(),
        };
        // It hands the object back if there is one of this name already.
        let twice = bus.object_server().at(&session_handle, session).await?;
        if twice.is_some() {
            return Ok(ended());
        }
        let over = Arc::new(Notify::new());
        let shared = Shared {
            peer,
            starting: None,
            wish: Wish::default(),
            casts: Vec::new(),
            indicator: None,
            _watch: None,
            told: None,
            // Also before anything is shared, or the session would be lost with the program.
            _busy: Some(self.portal.busy()),
            over: over.clone(),
        };
        lock(&self.sessions).insert(session_handle.clone(), shared);
        let id = session_handle
            .as_str()
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let results = HashMap::from([("session_id".to_owned(), value(id))]);
        tokio::spawn(watch_over(
            bus.clone(),
            session_handle.clone(),
            self.sessions.clone(),
            over,
            self.told.clone(),
            lost,
        ));
        Ok((0, results))
    }

    async fn select_sources(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let kinds = options::get(&options, "types").unwrap_or(DISPLAYS);
        let wish = Wish {
            displays: kinds & DISPLAYS != 0,
            windows: kinds & WINDOWS != 0,
            multiple: options::is_on(&options, "multiple"),
            cursor: options::get(&options, "cursor_mode").unwrap_or(HIDDEN) == EMBEDDED,
            persist: options::get(&options, "persist_mode").unwrap_or(0).min(2),
            remembered: recall(&options),
        };
        if !wish.displays && !wish.windows {
            return Ok(ended());
        }
        match lock(&self.sessions).get_mut(&session_handle) {
            Some(shared) => {
                shared.check(&header, handle.as_str(), session_handle.as_str(), app_id)?;
                if shared.starting() || !shared.casts.is_empty() {
                    return Ok(ended());
                }
                shared.wish = wish;
            }
            None => return Ok(ended()),
        }
        Ok((0, HashMap::new()))
    }

    #[allow(clippy::too_many_arguments)]
    async fn start(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: &str,
        parent_window: &str,
        _options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let (cancel, cancelled) = oneshot::channel();
        let (peer, over) = {
            let mut sessions = lock(&self.sessions);
            let Some(shared) = sessions.get_mut(&session_handle) else {
                return Ok(ended());
            };
            shared.check(&header, handle.as_str(), session_handle.as_str(), app_id)?;
            if shared.starting() || !shared.casts.is_empty() {
                return Ok(ended());
            }
            shared.starting = Some(cancel);
            (shared.peer.clone(), shared.over.clone())
        };
        let work = async {
            tokio::select! {
                biased;
                _ = cancelled => ended(),
                reply = self.begin(bus, &session_handle, peer, over, app_id, parent_window) => reply,
            }
        };
        Ok(self.portal.answer(bus, handle, work).await)
    }

    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        DISPLAYS | WINDOWS
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        HIDDEN | EMBEDDED
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        6
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sharing_strip_reports_the_sources_and_stops_the_group() {
        use doma_desktop::{Server, ServerEvent, ToCompositor, ToProgram};
        use std::os::unix::net::UnixListener;
        let folder = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(folder.path().join("desktop.sock")).unwrap();
        let places = cast::Places {
            desktop: Some(folder.path().join("wayland-shell")),
            ..Default::default()
        };
        let over = Arc::new(Notify::new());
        let ids = vec!["window-7".to_owned(), "window-8".to_owned()];
        let _indicator =
            Indicator::show(&places, "Firefox".into(), ids.clone(), over.clone()).unwrap();
        let mut server = Server::new().unwrap();
        listener.set_nonblocking(true).unwrap();
        let id = server.add(listener.accept().unwrap().0).unwrap();
        assert!(server.dispatch().contains(&ServerEvent::Line(
            id,
            ToCompositor::Sharing {
                app: "Firefox".into(),
                sources: ids
            }
        )));
        server.send(id, &ToProgram::StopSharing);
        tokio::time::timeout(std::time::Duration::from_secs(5), over.notified())
            .await
            .unwrap();
    }

    fn source(id: &str, kind: Kind, name: &str, detail: &str) -> Source {
        Source {
            id: id.into(),
            kind,
            name: name.into(),
            detail: detail.into(),
        }
    }

    #[test]
    fn what_was_shared_before_is_found_again_or_the_owner_is_asked() {
        let there = [
            source("screen-DP-1", Kind::Screen, "DP-1", "2560 × 1440"),
            source("window-7", Kind::Window, "Notes", "editor"),
            source("window-8", Kind::Window, "Notes", "editor"),
        ];
        let known = |index: usize| Known::of(&there[index]);
        let all = Wish {
            displays: true,
            windows: true,
            multiple: true,
            ..Wish::default()
        };
        let found = |known: &[Known], wish: &Wish| find(known, &there, wish);
        assert_eq!(found(&[known(0)], &all), Some(vec!["screen-DP-1".into()]));
        let two = found(&[known(1), known(2)], &all).unwrap();
        assert_eq!(
            two,
            ["window-7", "window-8"],
            "two windows with the same name"
        );
        assert_eq!(found(&[], &all), None);
        assert_eq!(found(&[known(1), known(1), known(1)], &all), None);
        let one = Wish {
            multiple: false,
            ..all.clone()
        };
        assert_eq!(found(&[known(0), known(1)], &one), None);
        let only_windows = Wish {
            displays: false,
            ..all
        };
        assert_eq!(
            found(&[known(0)], &only_windows),
            None,
            "it may not see displays now"
        );
    }

    #[test]
    fn what_is_remembered_survives_the_store_and_strange_data_is_nothing() {
        let known = [Known {
            display: false,
            name: "Notes".into(),
            app: "editor".into(),
        }];
        let kept = |data: OwnedVariant| Options::from([("restore_data".to_owned(), data)]);
        assert_eq!(recall(&kept(remember(&known))), known);
        let other = value(("GNOME".to_owned(), 1_u32, Variant::from(3_u32)));
        assert_eq!(recall(&kept(other)), []);
        let broken = value((VENDOR.to_owned(), VERSION, Variant::from("?")));
        assert_eq!(recall(&kept(broken)), []);
        assert_eq!(recall(&kept(value(1_u32))), []);
    }

    #[test]
    fn an_app_learns_where_the_display_stands_in_logical_pixels() {
        let started = Started {
            node: 42,
            serial: Some(1234),
            size: (3840, 2160),
            display: Some(crate::screen::Display {
                name: "DP-1".into(),
                at: (100, 0),
                size: (1920, 1080),
            }),
        };
        let (node, about) = describe(&started);
        assert_eq!(node, 42);
        assert_eq!(about["size"], Variant::from((1920, 1080)));
        assert_eq!(about["position"], Variant::from((100, 0)));
        assert_eq!(about["pipewire-serial"], Variant::from(1234_u64));
    }
}
