//! `org.freedesktop.impl.portal.Inhibit`: an app in a sandbox keeps the computer awake. The session manager decides what that
//! means, and answers apps outside of a sandbox itself, so this only passes it on (`services/session-manager/src/awake.rs`).
//! A session monitor also tells the requesting portal when Doma locks or unlocks.

use std::sync::Arc;

use futures_util::StreamExt;
use tokio::sync::Notify;
use zbus::object_server::{ResponseDispatchNotifier, SignalEmitter};
use zbus::{Connection, OwnedObjectPath, fdo, message::Header};

use super::{Portal, only_the_frontend, options::Options, request::Request};
use crate::apps;

/// The computer doesn't sleep.
const SUSPEND: u32 = 4;
/// And the displays stay on.
const IDLE: u32 = 8;

/// Where the session manager takes it: name, place and interface.
type Place = (&'static str, &'static str, &'static str);
const EVERYTHING: Place = (
    "org.freedesktop.ScreenSaver",
    "/org/freedesktop/ScreenSaver",
    "org.freedesktop.ScreenSaver",
);
const SLEEP: Place = (
    "org.freedesktop.PowerManagement",
    "/org/freedesktop/PowerManagement/Inhibit",
    "org.freedesktop.PowerManagement.Inhibit",
);

pub struct Inhibit(pub(super) Portal);

#[zbus::interface(name = "org.freedesktop.impl.portal.Inhibit")]
impl Inhibit {
    #[allow(clippy::too_many_arguments)]
    async fn create_monitor(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: &str,
        window: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<ResponseDispatchNotifier<u32>> {
        // No question stays open at handle. The session alone lives beyond this call.
        let _ = (handle, app_id, window);
        only_the_frontend(&header, bus).await?;
        let frontend = header
            .sender()
            .ok_or_else(|| fdo::Error::AccessDenied("No sender.".into()))?
            .to_owned();
        let emitter = emitter.to_owned().set_destination(frontend.clone().into());
        let closed = Arc::new(Notify::new());
        let monitor = Monitor {
            frontend: frontend.to_string(),
            closed: closed.clone(),
        };
        let twice = bus.object_server().at(&session_handle, monitor).await?;
        if twice.is_some() {
            return Ok(ResponseDispatchNotifier::new(super::ENDED).0);
        }
        let (reply, sent) = ResponseDispatchNotifier::new(0);
        let (bus, busy) = (bus.clone(), self.0.busy());
        tokio::spawn(async move {
            let _busy = busy;
            sent.await;
            tokio::select! {
                () = closed.notified() => {}
                () = gone(&bus, frontend.as_str()) => {}
                result = follow(&emitter, &session_handle) => {
                    if let Err(error) = result {
                        tracing::warn!("Can't follow the session: {error}");
                    }
                    let at = SignalEmitter::from_parts(bus.clone(), session_handle.clone().into())
                        .set_destination(frontend.into());
                    if let Err(error) = Monitor::closed(&at).await {
                        tracing::warn!("Can't say that the monitor ended: {error}");
                    }
                }
            }
            if let Err(error) = bus
                .object_server()
                .remove::<Monitor, _>(&session_handle)
                .await
            {
                tracing::warn!("Can't remove the session monitor: {error}");
            }
        });
        Ok(reply)
    }

    #[zbus(signal)]
    async fn state_changed(
        emitter: &SignalEmitter<'_>,
        session_handle: &OwnedObjectPath,
        state: Options,
    ) -> zbus::Result<()>;

    // Doma doesn't ask apps to vote on signing out, so there is no vote to count.
    async fn query_end_response(
        &self,
        session_handle: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> fdo::Result<()> {
        only_the_frontend(&header, bus).await?;
        let monitor = bus
            .object_server()
            .interface::<_, Monitor>(&session_handle)
            .await
            .map_err(|_| fdo::Error::UnknownObject(session_handle.to_string()))?;
        monitor.get().await.check(&header)
    }

    #[allow(clippy::too_many_arguments)]
    async fn inhibit(
        &self,
        handle: OwnedObjectPath,
        app_id: &str,
        window: &str,
        flags: u32,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> fdo::Result<()> {
        let _ = window;
        only_the_frontend(&header, bus).await?;
        let place = match flags {
            // Signing out and changing to another person ask the apps themselves.
            flags if flags & (SUSPEND | IDLE) == 0 => return Ok(()),
            flags if flags & IDLE != 0 => EVERYTHING,
            _ => SLEEP,
        };
        let why: String = super::options::get(&options, "reason").unwrap_or_default();
        let (name, path, interface) = place;
        let app = apps::called(app_id);
        let answer = bus
            .call_method(Some(name), path, Some(interface), "Inhibit", &(app, why))
            .await?;
        let cookie: u32 = answer.body().deserialize()?;

        // It lasts until the app takes it back or ends. xdg-desktop-portal says both in the same way.
        let closed = Arc::new(Notify::new());
        let request = Request::new(closed.clone());
        bus.object_server().at(&handle, request).await?;
        let frontend = header.sender().map(ToString::to_string).unwrap_or_default();
        let (bus, busy) = (bus.clone(), self.0.busy());
        tokio::spawn(async move {
            let _busy = busy;
            tokio::select! {
                () = closed.notified() => {}
                () = gone(&bus, &frontend) => {}
            }
            let back = bus
                .call_method(Some(name), path, Some(interface), "UnInhibit", &(cookie,))
                .await;
            if let Err(error) = back {
                tracing::warn!("The computer may stay awake for nothing: {error}");
            }
            let _ = bus.object_server().remove::<Request, _>(&handle).await;
        });
        Ok(())
    }
}

/// Returns once this one has left the bus. If nobody can say so, never.
async fn gone(bus: &Connection, who: &str) {
    let watch = async {
        let dbus = fdo::DBusProxy::new(bus).await?;
        let mut changes = dbus
            .receive_name_owner_changed_with_args(&[(0, who)])
            .await?;
        while dbus.name_has_owner(who.try_into()?).await? {
            if changes.next().await.is_none() {
                break;
            }
        }
        zbus::Result::Ok(())
    };
    if let Err(error) = watch.await {
        tracing::debug!("nobody says when xdg-desktop-portal ends: {error}");
        std::future::pending::<()>().await;
    }
}

struct Monitor {
    frontend: String,
    closed: Arc<Notify>,
}

impl Monitor {
    fn check(&self, header: &Header<'_>) -> fdo::Result<()> {
        if header
            .sender()
            .is_some_and(|name| name.as_str() == self.frontend)
        {
            Ok(())
        } else {
            Err(fdo::Error::AccessDenied("This isn't your session.".into()))
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl Monitor {
    fn close(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.check(&header)?;
        self.closed.notify_one();
        Ok(())
    }

    #[zbus(signal)]
    async fn closed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

async fn follow(emitter: &SignalEmitter<'_>, handle: &OwnedObjectPath) -> zbus::Result<()> {
    let session = doma_bus::SessionProxy::new(emitter.connection()).await?;
    let mut changes = session.receive_locked_changed().await;
    let mut locked = session.locked().await?;
    loop {
        let state = Options::from([
            ("session-state".into(), super::value(1_u32)),
            ("screensaver-active".into(), super::value(locked)),
        ]);
        Inhibit::state_changed(emitter, handle, state).await?;
        // The stream may start with the value we just read.
        let previous = locked;
        while locked == previous {
            let Some(change) = changes.next().await else {
                return Ok(());
            };
            locked = change.get().await?;
        }
    }
}
