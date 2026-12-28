//! A short sound to try a loudspeaker with: a bell at the left, then a higher one at the right.

use super::clip::{self, Clip, To};
use super::pipewire::Refusal;
use std::f32::consts::TAU;
use std::path::Path;
use std::time::Duration;

const RATE: u32 = 48_000;
/// When each bell begins, in seconds, and its tone.
const BELLS: [(f32, f32); 2] = [(0.0, 659.3), (0.45, 880.0)];
const SECONDS: f32 = 1.3;
/// How loud it is, of what is possible.
const STRENGTH: f32 = 0.35;

pub const LENGTH: Duration = Duration::from_millis((SECONDS * 1000.0) as u64);

/// Plays it on this device. Ends when it has been heard.
pub(super) async fn play(socket: &Path, id: &str) -> Result<(), Refusal> {
    let bells = Clip::new(RATE, samples());
    clip::play(socket, To::Device(id), &bells).await
}

/// Left and right by turns, 16 bits each.
fn samples() -> Vec<u8> {
    let count = (SECONDS * RATE as f32) as usize;
    let mut bytes = Vec::with_capacity(count * 4);
    for at in 0..count {
        let now = at as f32 / RATE as f32;
        // Without a click at the end
        let ends = ((SECONDS - now) / 0.05).min(1.0);
        for (begins, tone) in BELLS {
            let sample = (bell(now - begins, tone) * ends * STRENGTH * f32::from(i16::MAX)) as i16;
            bytes.extend(sample.to_le_bytes());
        }
    }
    bytes
}

/// A tone that comes quickly and goes slowly, with two higher ones in it that go sooner.
fn bell(since: f32, tone: f32) -> f32 {
    if since < 0.0 {
        return 0.0;
    }
    let part = |times: f32, share: f32, fades: f32| {
        share * (TAU * tone * times * since).sin() * (-fades * since).exp()
    };
    let begins = (since / 0.005).min(1.0);
    begins * (part(1.0, 0.75, 5.0) + part(2.0, 0.18, 8.0) + part(3.0, 0.07, 12.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_begins_and_ends_in_silence_and_is_never_too_loud() {
        let bytes = samples();
        let samples: Vec<i16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|sample| i16::from_le_bytes(*sample))
            .collect();
        assert_eq!(samples.len(), 2 * (SECONDS * RATE as f32) as usize);
        assert_eq!(samples[..2], [0, 0]);
        assert!(
            samples[samples.len() - 2..]
                .iter()
                .all(|one| one.abs() < 20)
        );
        let loudest = samples.iter().map(|one| one.unsigned_abs()).max().unwrap();
        assert!((8_000..12_000).contains(&loudest), "{loudest}");
        // First only at the left
        let first = &samples[..(BELLS[1].0 * RATE as f32) as usize * 2];
        assert!(
            first
                .as_chunks::<2>()
                .0
                .iter()
                .all(|[_, right]| *right == 0)
        );
    }
}
