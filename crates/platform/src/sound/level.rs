//! How loud it is at a microphone right now. The microphone is on for as long as this runs.

use super::link::{Arrived, FIRST, Link};
use super::pipewire::Refusal;
use super::wire::{self, ONE, Samples, Writer, command};
use std::path::Path;
use tokio::sync::watch;

const LISTEN: u32 = FIRST;

/// How often the level comes, each second. PipeWire only sends the loudest moment since the last one, and no sound.
pub const TIMES: u32 = 12;

/// Listens until PipeWire or the microphone goes, or nobody wants to know any more.
pub(super) async fn listen(
    socket: &Path,
    id: &str,
    tell: &watch::Sender<Option<u8>>,
) -> Result<(), Refusal> {
    let mut link = Link::open(socket).await?;
    link.send(&request(id).message(command::CREATE_RECORD_STREAM, LISTEN))
        .await?;
    link.answer(LISTEN).await?;
    loop {
        match link.next().await? {
            Arrived::Sound(samples) => {
                let level = Some(level(&samples));
                tell.send_if_modified(|now| std::mem::replace(now, level) != level);
            }
            Arrived::Command { command, .. } if command == command::RECORD_STREAM_KILLED => {
                return Err(Refusal::Lost);
            }
            Arrived::Command { .. } => {}
        }
    }
}

fn request(id: &str) -> Writer {
    let sample = size_of::<f32>() as u32;
    let writer = Writer::default()
        .samples(Samples::Float, TIMES, ONE)
        .number(wire::NONE)
        .text(id)
        // As much room as it likes. Nothing waits, and each sample comes by itself.
        .number(wire::NONE)
        .flag(false)
        .number(sample);
    // Channels stay as they are, format, rate and channels may not change to those of the device, it doesn't move to another
    // device, and its rate stays.
    let writer = [false, false, false, false, false, true, false]
        .into_iter()
        .fold(writer, Writer::flag);
    writer
        // Only the loudest moments, and soon
        .flag(true)
        .flag(true)
        .properties(&[("media.name", "Level of the microphone")])
        // Not what a single app plays
        .number(wire::NONE)
        // Early requests, keeping the device awake, and failing if it sleeps
        .flag(false)
        .flag(false)
        .flag(false)
        // No other formats, and no volume of its own: that and mute, whether they count, relative, and passed through
        .small(0)
        .volumes(&[wire::NORMAL])
        .flag(false)
        .flag(false)
        .flag(false)
        .flag(false)
        .flag(false)
}

/// From 0 to 100, in steps that sound alike. A voice is a small part of what a microphone can take, and is in the middle here.
fn level(samples: &[u8]) -> u8 {
    let samples = samples.as_chunks::<4>().0.iter();
    let loudest = samples
        .map(|bytes| f32::from_le_bytes(*bytes).abs())
        .filter(|sample| sample.is_finite())
        .fold(0.0, f32::max);
    (loudest.min(1.0).cbrt() * 100.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_is_in_the_middle() {
        let of = |samples: &[f32]| {
            let bytes: Vec<u8> = samples.iter().flat_map(|one| one.to_le_bytes()).collect();
            level(&bytes)
        };
        assert_eq!(of(&[]), 0);
        assert_eq!(of(&[0.0, f32::NAN]), 0);
        assert_eq!(of(&[0.01, -0.125]), 50);
        assert_eq!(of(&[1.0]), 100);
        assert_eq!(of(&[-3.0]), 100);
    }
}
