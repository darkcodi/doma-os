//! What plays right now, app by app.

use super::link::{Arrived, FIRST, Link, OWN_NAME};
use super::pipewire::{Refusal, percent};
use super::wire::{self, Reader, Writer, command};
use super::{SoundApp, SoundState};
use crate::text::shown;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

/// The list that everybody sees, and what a change of it needs to know.
#[derive(Debug, Default)]
pub(super) struct Apps {
    pub list: watch::Sender<Vec<SoundApp>>,
    streams: Mutex<HashMap<String, Vec<Stream>>>,
}

/// One of the sounds of an app: its number, and the volume of each of its channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stream {
    pub number: u32,
    pub volumes: Vec<u32>,
}

impl Apps {
    fn streams(&self) -> MutexGuard<'_, HashMap<String, Vec<Stream>>> {
        self.streams.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The sounds of an app. `None` if it is silent by now.
    pub fn of(&self, id: &str) -> Option<Vec<Stream>> {
        self.streams().get(id).cloned()
    }

    pub fn tell(&self, found: Vec<Found>) {
        let (list, streams) = join(found);
        *self.streams() = streams;
        self.list.send_if_modified(|now| {
            let changed = *now != list;
            *now = list;
            changed
        });
    }
}

const LISTEN: u32 = FIRST;
const LIST: u32 = FIRST + 1;

/// Keeps the list up to date until nobody needs it any more. `sound` says when PipeWire comes back.
pub(super) async fn follow(
    socket: PathBuf,
    mut sound: watch::Receiver<SoundState>,
    apps: Arc<Apps>,
) {
    loop {
        if sound.wait_for(|state| state.available).await.is_err() {
            return;
        }
        if let Err(why) = read(&socket, &apps).await {
            tracing::debug!("nobody says what plays any more: {why:?}");
        }
        apps.tell(Vec::new());
        if sound.changed().await.is_err() {
            return;
        }
    }
}

async fn read(socket: &std::path::Path, apps: &Apps) -> Result<(), Refusal> {
    let mut link = Link::open(socket).await?;
    let listen = Writer::default().number(wire::PLAYING);
    let list = Writer::default().message(command::GET_SINK_INPUTS, LIST);
    let first = [listen.message(command::SUBSCRIBE, LISTEN), list.clone()].concat();
    link.send(&first).await?;
    // The list is being read, and has to be read again after that. Many changes at once are one.
    let (mut reading, mut stale) = (true, false);
    loop {
        if let Arrived::Command {
            command,
            tag,
            values,
        } = link.next().await?
        {
            match (command, tag) {
                (command::EVENT, _) => stale = true,
                (command::REPLY, LIST) => {
                    reading = false;
                    apps.tell(streams(Reader::new(&values)));
                }
                (command::ERROR, _) => return Err(Refusal::Lost),
                _ => {}
            }
        }
        if stale && !reading {
            (stale, reading) = (false, true);
            link.send(&list).await?;
        }
    }
}

/// A stream as PipeWire describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Found {
    app: SoundApp,
    stream: Stream,
}

fn streams(mut values: Reader<'_>) -> Vec<Found> {
    let mut found = Vec::new();
    while !values.is_empty() {
        match stream(&mut values) {
            Some(stream) => found.extend(stream),
            None => {
                tracing::warn!("PipeWire describes a sound in a way that Doma can't read");
                break;
            }
        }
    }
    found
}

/// An app says what it wants about itself, as long as it wants. Nobody reads more letters than this.
const LONGEST: usize = 200;

/// `Some(None)` for what isn't an app, or is silent because it waits.
fn stream(values: &mut Reader<'_>) -> Option<Option<Found>> {
    let number = values.number()?;
    let called = values.text()?;
    // Module, client, device, samples and channels
    values.skip(5)?;
    let volumes = values.volumes()?;
    // Two delays, resampling and driver
    values.skip(4)?;
    let muted = values.flag()?;
    let [name, binary, icon, flatpak, title] = values.properties([
        "application.name",
        "application.process.binary",
        "application.icon_name",
        "pipewire.access.portal.app_id",
        "media.name",
    ])?;
    let paused = values.flag()?;
    // Whether there is a volume and whether it can be changed, and the format
    values.skip(3)?;

    let words = |bytes: Option<&[u8]>| {
        let words: String = bytes.map(shown)?.trim().chars().take(LONGEST).collect();
        (!words.is_empty()).then_some(words)
    };
    let binary = words(binary);
    let binary = binary.map(|path| path.rsplit('/').next().unwrap_or_default().to_owned());
    let called_itself = words(name);
    if paused || volumes.is_empty() || called_itself.as_deref() == Some(OWN_NAME) {
        return Some(None);
    }
    let Some(name) = name_of(called_itself.as_deref(), binary.as_deref()) else {
        // A piece of PipeWire itself, such as a filter.
        return Some(None);
    };
    let icons = [words(icon), words(flatpak), binary.clone()];
    let icons = icons.into_iter().flatten().chain([name.to_lowercase()]);
    let loudest = volumes.iter().copied().max().unwrap_or(0);
    let title = words(title).or_else(|| words(called));
    Some(Some(Found {
        app: SoundApp {
            id: format!("{}/{name}", binary.unwrap_or_default()),
            title: title.filter(|title| says_something(title, &name)),
            name,
            icons: icons.collect(),
            percent: percent(loudest),
            muted,
        },
        stream: Stream { number, volumes },
    }))
}

/// What people call an app. Many are a browser inside, or speak through a library, and give the name of that.
fn name_of(name: Option<&str>, binary: Option<&str>) -> Option<String> {
    let inside = |name: &str| {
        let within = name.strip_prefix("PipeWire ALSA [")?;
        Some(within.strip_suffix(']').unwrap_or(within).to_owned())
    };
    let is_library =
        |name: &str| matches!(name, "Chromium" | "WEBRTC VoiceEngine" | "ALSA plug-in");
    let name = name.map(|name| inside(name).unwrap_or_else(|| name.to_owned()));
    match (name, binary) {
        (Some(name), Some(binary))
            if is_library(&name) && !binary.to_lowercase().contains("chrom") =>
        {
            let binary = binary.trim_start_matches('.').trim_end_matches("-wrapped");
            Some(first_letter_large(binary))
        }
        (Some(name), _) => Some(name),
        (None, binary) => binary.map(first_letter_large),
    }
}

fn first_letter_large(name: &str) -> String {
    let mut letters = name.chars();
    let first = letters.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(letters).collect()
}

/// Most apps give their sound a name that only says that it is a sound.
fn says_something(title: &str, name: &str) -> bool {
    const NOTHING: [&str; 9] = [
        "playback",
        "playback stream",
        "audio stream",
        "audiostream",
        "audio-src",
        "alsa playback",
        "playstream",
        "output",
        "(null)",
    ];
    let title = title.to_lowercase();
    !NOTHING.contains(&title.as_str()) && title != name.to_lowercase()
}

/// Puts the streams of an app together. The app that began first comes first.
fn join(mut found: Vec<Found>) -> (Vec<SoundApp>, HashMap<String, Vec<Stream>>) {
    found.sort_by_key(|found| found.stream.number);
    let mut list: Vec<SoundApp> = Vec::new();
    let mut streams: HashMap<String, Vec<Stream>> = HashMap::new();
    for Found { app, stream } in found {
        match list.iter_mut().find(|other| other.id == app.id) {
            Some(other) => {
                other.percent = other.percent.max(app.percent);
                other.muted &= app.muted;
                // Of several, none is the one.
                if other.title != app.title {
                    other.title = None;
                }
            }
            None => list.push(app.clone()),
        }
        streams.entry(app.id).or_default().push(stream);
    }
    (list, streams)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_has_the_name_that_people_know() {
        for (name, binary, wanted) in [
            (Some("Firefox"), Some("firefox"), Some("Firefox")),
            (Some("Chromium"), Some("chromium"), Some("Chromium")),
            (Some("Chromium"), Some(".slack-wrapped"), Some("Slack")),
            (Some("WEBRTC VoiceEngine"), Some("Discord"), Some("Discord")),
            (Some("PipeWire ALSA [mpv]"), Some("mpv"), Some("mpv")),
            (None, Some("game"), Some("Game")),
            (None, None, None),
        ] {
            assert_eq!(name_of(name, binary).as_deref(), wanted);
        }
    }

    #[test]
    fn a_title_that_says_nothing_isnt_shown() {
        assert!(says_something("Harbor.flac", "Audacity"));
        assert!(!says_something("Playback", "Chromium"));
        assert!(!says_something("firefox", "Firefox"));
    }
}
