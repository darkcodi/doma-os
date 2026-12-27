//! `org.freedesktop.impl.portal.Inhibit`: an app in a sandbox keeps the computer awake. The session manager decides what that
//! means, and answers apps outside of a sandbox itself, so this only passes it on (`services/session-manager/src/awake.rs`).

use std::sync::Arc;

use futures_util::StreamExt;
use tokio::sync::Notify;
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
