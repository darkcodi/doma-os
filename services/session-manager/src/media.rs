//! The keys for play, pause and what is beside them, for whatever plays music or a video. Such apps can be controlled over MPRIS
//! (`org.mpris.MediaPlayer2`): Firefox, Spotify, VLC and most others.

use doma_platform::drives::{Drives, Sort, UDisks};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::Connection;
use zbus::fdo::{DBusProxy, PropertiesProxy};

const PLAYERS: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// An app that hangs doesn't keep the others from playing.
const PATIENCE: Duration = Duration::from_millis(500);

/// The player that a key was for the last time.
pub type Last = Arc<Mutex<Option<String>>>;

/// How far one press goes in a song or a film, in microseconds. A key that is held goes on.
const STEP: i64 = 5_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Call(&'static str),
    /// Forward, or back if it is less than 0.
    Seek(i64),
}

/// What a player calls what a key does.
pub fn order(action: &str) -> Option<Order> {
    Some(match action {
        "play" => Order::Call("PlayPause"),
        "pause" => Order::Call("Pause"),
        "stop" => Order::Call("Stop"),
        "next-track" => Order::Call("Next"),
        "previous-track" => Order::Call("Previous"),
        "fast-forward" => Order::Seek(STEP),
        "rewind" => Order::Seek(-STEP),
        _ => return None,
    })
}

/// Tells one player: the one that is playing, else the last one, else one that is paused, else any.
pub async fn tell(bus: Connection, order: Order, last: Last) -> zbus::Result<()> {
    let names = DBusProxy::new(&bus).await?.list_names().await?;
    let before = last.lock().ok().and_then(|last| last.clone());
    let mut best = None;
    for name in names.iter().map(|name| name.as_str()) {
        if !name.starts_with(PLAYERS) {
            continue;
        }
        let status = tokio::time::timeout(PATIENCE, status(&bus, name)).await;
        let Ok(Ok(status)) = status else {
            continue;
        };
        let worth = match status.as_str() {
            "Playing" => 3,
            _ if before.as_deref() == Some(name) => 2,
            "Paused" => 1,
            _ => 0,
        };
        if best.as_ref().is_none_or(|(most, _)| worth > *most) {
            best = Some((worth, name.to_owned()));
        }
    }
    let Some((_, name)) = best else {
        return Ok(());
    };
    if let Ok(mut last) = last.lock() {
        *last = Some(name.clone());
    }
    let player = Some(name.as_str());
    match order {
        Order::Call(method) => {
            bus.call_method(player, PATH, Some(PLAYER), method, &())
                .await?
        }
        Order::Seek(by) => {
            bus.call_method(player, PATH, Some(PLAYER), "Seek", &(by,))
                .await?
        }
    };
    Ok(())
}

async fn status(bus: &Connection, name: &str) -> zbus::Result<String> {
    let player = PropertiesProxy::builder(bus)
        .destination(name)
        .path(PATH)
        .build()
        .await?;
    let status = player.get(PLAYER.try_into()?, "PlaybackStatus").await?;
    status.try_into()
}

/// Opens the first drive with a disc in it. Without one, nothing happens. Drives and cards that are plugged in are taken out in
/// Explorer, where the person sees which one it is.
pub async fn eject_disc() -> Result<(), String> {
    let Ok(bus) = crate::surroundings::system_bus().await else {
        return Ok(());
    };
    let drives = UDisks::start(&bus).await;
    let discs = drives.state().borrow().drives.clone();
    match discs.iter().find(|drive| drive.sort == Sort::Disc) {
        Some(disc) => drives.eject(&disc.id).await.map_err(|e| e.to_string()),
        None => Ok(()),
    }
}
