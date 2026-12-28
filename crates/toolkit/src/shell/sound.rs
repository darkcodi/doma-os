//! Tells the session what has happened, for its sounds. No program of Doma plays anything itself: the session manager knows what
//! the owner has chosen, and when it is better to stay silent.

use crate::app::runtime;
use std::time::Duration;

/// A sound that comes later than this belongs to nothing any more.
const SOON: Duration = Duration::from_secs(2);

pub(super) fn tell(event: &'static str) {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return;
    }
    runtime().spawn(async move {
        let tell = async {
            let bus = zbus::Connection::session().await?;
            let (to, path, interface) = ("os.doma.Session", "/os/doma/Session", "os.doma.Session1");
            bus.call_method(Some(to), path, Some(interface), "Sound", &event)
                .await
        };
        match tokio::time::timeout(SOON, tell).await {
            Ok(Ok(_)) => {}
            // Such as before the sign-in.
            Ok(Err(e)) => tracing::debug!("no sound for {event}: {e}"),
            Err(_) => tracing::debug!("no sound for {event}: nobody answers"),
        }
    });
}
