//! Keeps the computer from falling asleep by itself while an app of Doma has something to finish, such as a large copy.
//!
//! The session manager hears it on the session bus, as from Chromium during a download. Only the sleep waits that nobody has asked
//! for: the picture, the password and the dark display still come, and whoever closes the lid or chooses **Sleep** gets it.

use std::time::Duration;
use tokio::sync::watch;
use zbus::Connection;

/// Most work is over sooner, and nobody has to hear of that.
const SOON: Duration = Duration::from_secs(10);

/// Says so whenever something is `going_on`, which counts what is. Ends when whoever counts is gone.
pub async fn while_going_on(going_on: watch::Receiver<usize>, app: &str, why: &str) {
    while_going_on_at(going_on, app, why, SOON, None).await;
}

/// The same on the bus with this address, after any time. For tests.
#[doc(hidden)]
pub async fn while_going_on_at(
    mut going_on: watch::Receiver<usize>,
    app: &str,
    why: &str,
    soon: Duration,
    address: Option<&str>,
) {
    while going_on.wait_for(|going_on| *going_on > 0).await.is_ok() {
        let is_over = going_on.wait_for(|going_on| *going_on == 0);
        match tokio::time::timeout(soon, is_over).await {
            Ok(Ok(_)) => continue,
            Ok(Err(_)) => return,
            Err(_) => {}
        }
        let asked = ask(app, why, address).await;
        if let Err(error) = &asked {
            tracing::warn!("The computer may fall asleep before {app} is done: {error}");
        }
        let _ = going_on.wait_for(|going_on| *going_on == 0).await;
        if let Ok((bus, cookie)) = asked {
            // If this doesn't arrive, the end of the connection says the same.
            let _ = call(&bus, "UnInhibit", &cookie).await;
        }
    }
}

async fn ask(app: &str, why: &str, address: Option<&str>) -> zbus::Result<(Connection, u32)> {
    let bus = match address {
        Some(address) => zbus::connection::Builder::address(address),
        None => zbus::connection::Builder::session(),
    };
    let bus = bus.build().await?;
    let answer = call(&bus, "Inhibit", &(app, why)).await?;
    let cookie = answer.body().deserialize()?;
    Ok((bus, cookie))
}

async fn call(
    bus: &Connection,
    method: &str,
    body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
) -> zbus::Result<zbus::Message> {
    const NAME: &str = "org.freedesktop.PowerManagement";
    const PATH: &str = "/org/freedesktop/PowerManagement/Inhibit";
    const INTERFACE: &str = "org.freedesktop.PowerManagement.Inhibit";
    bus.call_method(Some(NAME), PATH, Some(INTERFACE), method, body)
        .await
}
