//! Wakes the program with the balloons when something was refused that is protected (`docs/PROTECTED_FILES.md`).
//!
//! That program ends when nothing is on the screen, and the taskbar is always there. **It only says that there is something new.** The balloon
//! asks the guard itself what that is, so nobody can put words into it.

use doma_bus::GuardFilesProxy;
use futures_util::{Stream, StreamExt};
use std::collections::HashMap;
use zbus::{Connection, Variant};

/// `doma-notifications` knows it.
const HINT: &str = "x-doma-refused";

pub async fn follow(session: Connection) {
    let work = async {
        let refused = listen(&Connection::system().await?).await?;
        wake(&session, refused).await;
        zbus::Result::Ok(())
    };
    if let Err(e) = work.await {
        tracing::warn!("nobody says when something protected is refused: {e}");
    }
}

/// Hears each time that the owner should know of something. A guard that is replaced keeps its name.
pub async fn listen(
    system: &Connection,
) -> zbus::Result<impl Stream<Item = ()> + Unpin + Send + use<>> {
    let guard = GuardFilesProxy::builder(system)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    Ok(guard.receive_refused_something().await?.map(drop))
}

/// Goes on for as long as the bus is there.
pub async fn wake(session: &Connection, mut refused: impl Stream<Item = ()> + Unpin) {
    while refused.next().await.is_some() {
        let hints = HashMap::from([(HINT, Variant::from(true))]);
        let nothing: &[&str] = &[];
        let body = ("Doma", 0u32, "", "", "", nothing, hints, -1i32);
        let told = session.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &body,
        );
        if let Err(e) = told.await {
            tracing::warn!("nobody shows what was refused: {e}");
        }
    }
}
