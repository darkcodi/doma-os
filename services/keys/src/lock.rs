//! When Doma Keys closes: the screen is locked, the desk is gone for 10 seconds, or the last session of the owner has ended.
//!
//! logind says it on the system bus, where no program of the owner can be in between. The session manager says it on the session bus, in case
//! logind hasn't heard of it. **Only a yes counts.** Nothing that somebody says here opens anything.

use crate::service::Service;
use futures_util::StreamExt;
use jiff::Timestamp;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;
use zbus::OwnedObjectPath;
use zbus::{Connection, MatchRule, MessageStream, message};

#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Manager {
    #[allow(clippy::type_complexity)]
    fn list_sessions(&self) -> zbus::Result<Vec<(String, u32, String, String, OwnedObjectPath)>>;
    #[zbus(signal)]
    fn session_new(&self, id: String, path: OwnedObjectPath) -> zbus::Result<()>;
    #[zbus(signal)]
    fn session_removed(&self, id: String, path: OwnedObjectPath) -> zbus::Result<()>;
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Session",
    default_service = "org.freedesktop.login1"
)]
trait Session {
    #[zbus(property(emits_changed_signal = "false"))]
    fn class(&self) -> zbus::Result<String>;
    #[zbus(property(emits_changed_signal = "false"))]
    fn state(&self) -> zbus::Result<String>;
    #[zbus(property(emits_changed_signal = "false"))]
    fn locked_hint(&self) -> zbus::Result<bool>;
    #[zbus(property(emits_changed_signal = "false"))]
    fn idle_hint(&self) -> zbus::Result<bool>;
}

/// The sessions of the owner in which somebody works, on the screen or over SSH.
async fn sessions(bus: &Connection, owner: u32) -> zbus::Result<Vec<OwnedObjectPath>> {
    let mut own = Vec::new();
    for (_, user, _, _, path) in ManagerProxy::new(bus).await?.list_sessions().await? {
        if user != owner {
            continue;
        }
        let session = SessionProxy::builder(bus)
            .path(path.clone())
            .build()
            .await?;
        // It can end while we ask.
        let (Ok(class), Ok(state)) = (session.class().await, session.state().await) else {
            continue;
        };
        // The systemd of the owner has a session, too, and one that has ended stays for as long as something in it runs.
        if class.starts_with("user") && state != "closing" {
            own.push(path);
        }
    }
    Ok(own)
}

async fn is_locked(bus: &Connection, session: &OwnedObjectPath) -> bool {
    let session = async {
        let session = SessionProxy::builder(bus).path(session.clone());
        session.build().await?.locked_hint().await
    };
    session.await.unwrap_or(false)
}

/// Whether anybody uses one of these. **If nobody says so, somebody does.**
async fn is_somebody_there(bus: &Connection, own: &[OwnedObjectPath]) -> bool {
    for session in own {
        let is_idle = async {
            let session = SessionProxy::builder(bus).path(session.clone());
            session.build().await?.idle_hint().await
        };
        if !is_idle.await.unwrap_or(false) && !is_locked(bus, session).await {
            return true;
        }
    }
    own.is_empty()
}

/// Whether each of these has a locked screen. One over SSH has none, so somebody is there.
async fn are_locked(bus: &Connection, sessions: &[OwnedObjectPath]) -> bool {
    for session in sessions {
        if !is_locked(bus, session).await {
            return false;
        }
    }
    !sessions.is_empty()
}

/// Closing takes a second, and nothing here may stand still for that.
fn lock(service: &Arc<Service>) {
    let service = service.clone();
    tokio::task::spawn_blocking(move || service.screen_is_locked());
}

/// Whether logind says that a session has just been locked, and which one.
fn has_locked(message: &message::Message) -> Option<OwnedObjectPath> {
    let changed = zbus::fdo::PropertiesChanged::from_message(message.clone())?;
    let changed = changed.args().ok()?;
    let is_locked = changed.changed_properties.get("LockedHint")?;
    let path = message.header().path()?.to_owned();
    bool::try_from(is_locked).ok()?.then(|| path.into())
}

/// Whether a session says something else about who is there.
fn is_about_somebody(message: &message::Message) -> bool {
    let changed = zbus::fdo::PropertiesChanged::from_message(message.clone());
    let changed = changed.as_ref().and_then(|changed| changed.args().ok());
    changed.is_some_and(|changed| {
        let is_new = |name| {
            changed.changed_properties.contains_key(name)
                || changed.invalidated_properties.contains(&name)
        };
        is_new("IdleHint") || is_new("LockedHint")
    })
}

/// Until the system bus is gone. Then the service has to start again, and systemd has the key.
pub async fn watch_logind(service: Arc<Service>, bus: Connection) -> zbus::Result<()> {
    let owner = service.setup.owner_id;
    let manager = ManagerProxy::new(&bus).await?;
    let mut removed = manager.receive_session_removed().await?;
    let mut new = manager.receive_session_new().await?;
    let mut sleeps = manager.receive_prepare_for_sleep().await?;
    let changes = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender("org.freedesktop.login1")
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .path_namespace("/org/freedesktop/login1/session")
        .build()?;
    let mut changes = MessageStream::for_match_rule(changes, &bus, None).await?;

    let mut own = sessions(&bus, owner).await?;
    // It could have been locked while no service was there.
    for session in &own {
        if is_locked(&bus, session).await {
            lock(&service);
        }
    }
    let one_password = &service.one_password;
    one_password.somebody_is_there(is_somebody_there(&bus, &own).await);
    let mut had_session = !own.is_empty();
    let mut opened = service.times_opened();
    let mut until = None;
    loop {
        if service.times_opened() != opened {
            // Sessions from before that have nothing to do with it. The next one is on its way.
            opened = service.times_opened();
            had_session = !own.is_empty();
            until = None;
        }
        // As long as something is open, somebody has to be there.
        until = match service.has_something_open() && own.is_empty() {
            true => until.or_else(|| {
                let times = &service.setup.times;
                let left = match had_session {
                    true => times.ended,
                    false => times.no_session,
                };
                Some(Instant::now() + left)
            }),
            false => None,
        };
        let is_over = async {
            match until {
                Some(until) => tokio::time::sleep_until(until).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            Some(_) = removed.next() => {}
            Some(_) = new.next() => {}
            Some(sleeps) = sleeps.next() => {
                if sleeps.args().is_ok_and(|sleeps| !sleeps.start) {
                    one_password.wakes_up();
                }
                continue;
            }
            Some(message) = changes.next() => {
                let message = message.ok();
                match message.as_ref().and_then(has_locked) {
                    Some(session) if own.contains(&session) => lock(&service),
                    // A session that was too new for the list.
                    Some(_) => {}
                    None if message.as_ref().is_some_and(is_about_somebody) => {}
                    None => continue,
                }
            }
            // Somebody has opened it, or the desk is gone.
            () = service.news.notified() => {}
            () = is_over => {
                // Its session can have come in this very moment.
                own = sessions(&bus, owner).await?;
                if own.is_empty() && service.times_opened() == opened {
                    service.signed_out();
                    had_session = false;
                }
                until = None;
                continue;
            }
            () = bus.closed() => return Err(zbus::Error::InputOutput(
                std::sync::Arc::new(std::io::ErrorKind::ConnectionReset.into()),
            )),
        }
        let before = std::mem::replace(&mut own, sessions(&bus, owner).await?);
        had_session |= !own.is_empty();
        // Whoever has opened it in that session, such as over SSH, isn't there any more. The screen here can have been locked all the time.
        if before.iter().any(|session| !own.contains(session)) && are_locked(&bus, &own).await {
            lock(&service);
        }
        one_password.somebody_is_there(is_somebody_there(&bus, &own).await);
    }
}

/// While something is allowed behind a locked screen: lets go of it as soon as it isn't any more.
pub async fn watch_permissions(service: Arc<Service>) {
    loop {
        service.covers.notified().await;
        if service.next_end().is_none() {
            continue;
        }
        let news = async {
            let guard = service.guard.guard().await.ok()?;
            guard.proxy().receive_guard_changed().await.ok()
        };
        let mut news = news.await;
        loop {
            // First after it listens, because somebody could have taken it back in between.
            let looks = service.clone();
            let _ = tokio::task::spawn_blocking(move || looks.look_at_permissions()).await;
            let Some(end) = service.next_end() else {
                break;
            };
            let left = Timestamp::now().duration_until(end);
            // A moment later, so that the guard has let go of it before us.
            let left = Duration::try_from(left).unwrap_or_default() + Duration::from_millis(500);
            let changed = async {
                match &mut news {
                    Some(news) => news.next().await.is_some(),
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = tokio::time::sleep(left) => {}
                true = changed => {}
                () = service.covers.notified() => {}
            }
        }
    }
}

/// The session buses that desks have brought, each until its session ends.
pub async fn watch_sessions(service: Arc<Service>, mut buses: UnboundedReceiver<OwnedFd>) {
    while let Some(bus) = buses.recv().await {
        let service = service.clone();
        tokio::spawn(async move {
            if let Err(e) = watch_session(&service, bus).await {
                tracing::warn!("The session manager can't be heard: {e}");
            }
            service.news.notify_one();
        });
    }
}

async fn watch_session(service: &Arc<Service>, bus: OwnedFd) -> zbus::Result<()> {
    let bus = std::os::unix::net::UnixStream::from(bus);
    let bus = zbus::connection::Builder::unix_stream(bus)
        // The desk has opened it, so for the bus it belongs to the owner.
        .user_id(service.setup.owner_id)
        .build()
        .await?;
    let session = doma_bus::SessionProxy::new(&bus).await?;
    let mut changes = session.receive_locked_changed().await;
    if !is_session_manager(service, &bus).await {
        tracing::warn!(
            "Another program has the name of the session manager. logind says when the screen is locked."
        );
    }
    loop {
        tokio::select! {
            // The first one says how it is now.
            Some(change) = changes.next() => {
                if change.get().await.unwrap_or(false) {
                    lock(service);
                }
            }
            () = bus.closed() => return Ok(()),
        }
    }
}

/// Another one could keep it to itself that the screen is locked.
async fn is_session_manager(service: &Arc<Service>, bus: &Connection) -> bool {
    let held = async {
        let known = zbus::fdo::DBusProxy::new(bus).await?;
        let name = doma_bus::SESSION.bus.try_into()?;
        let who = known.get_connection_credentials(name).await?;
        let process = who.process_id().and_then(|pid| i32::try_from(pid).ok());
        zbus::Result::Ok(process.and_then(doma_who::hold))
    };
    let Ok(Some(process)) = held.await else {
        return false;
    };
    let service = service.clone();
    let who = tokio::task::spawn_blocking(move || service.guard.who(&Arc::new(process)));
    let who = who.await.ok().flatten();
    who.is_some_and(|who| who.part == "doma-session-manager")
}
