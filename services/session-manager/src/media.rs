//! The keys for play and pause, for whatever plays music or a video. Such apps can be controlled over MPRIS
//! (`org.mpris.MediaPlayer2`): Firefox, Spotify, VLC and most others.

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

/// What a player calls what a key does.
pub fn method(action: &str) -> Option<&'static str> {
    Some(match action {
        "play" => "PlayPause",
        "pause" => "Pause",
        "stop" => "Stop",
        "next-track" => "Next",
        "previous-track" => "Previous",
        _ => return None,
    })
}

/// Tells one player: the one that is playing, else the last one, else one that is paused, else any.
pub async fn tell(bus: Connection, method: &'static str, last: Last) -> zbus::Result<()> {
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
    bus.call_method(Some(name.as_str()), PATH, Some(PLAYER), method, &())
        .await?;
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
