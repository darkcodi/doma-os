//! A short sound from a WAV file, and the way to a loudspeaker.
//!
//! The file can come from a stranger, together with a profile. So whatever its head says is only believed as far as the bytes are
//! there, and nothing in here grows with a number that a file claims.

use super::link::{FIRST, Link};
use super::pipewire::{PipeWire, Refusal, socket, understood};
use super::wire::{self, LEFT_AND_RIGHT, Reader, Samples, Writer, command};
use super::{Sound, words};
use crate::Error;
use crate::client::PATIENCE;
use std::fmt;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

/// Longer than this isn't a sound for something that happens, it is music.
pub const LONGEST_CLIP: Duration = Duration::from_secs(10);
/// Ten seconds of the best that anybody records: two channels with 32 bits at 192 kHz. And a picture of the album in front.
const LARGEST: u64 = 20 << 20;

/// Left and right by turns, 16 bits each.
#[derive(Clone, PartialEq, Eq)]
pub struct Clip {
    rate: u32,
    samples: Vec<u8>,
}

impl fmt::Debug for Clip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Clip({:?} at {} Hz)", self.length(), self.rate)
    }
}

/// Why a file can't be played. The text goes on after its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unreadable {
    #[error("isn't there any more")]
    Gone,
    #[error("can't be read")]
    Closed,
    #[error("isn't a WAV file that Doma can play")]
    Strange,
    #[error("is longer than 10 seconds")]
    TooLong,
    #[error("has no sound in it")]
    Empty,
}

impl Clip {
    /// Reads a file. This waits for the disk.
    pub fn read(path: &Path) -> Result<Clip, Unreadable> {
        let open = std::fs::File::options()
            .read(true)
            // A pipe would never open otherwise.
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
            .open(path);
        let file = open.map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => Unreadable::Gone,
            _ => Unreadable::Closed,
        })?;
        let about = file.metadata().map_err(|_| Unreadable::Closed)?;
        if !about.is_file() {
            return Err(Unreadable::Strange);
        }
        if about.len() > LARGEST {
            return Err(Unreadable::TooLong);
        }
        let mut bytes = Vec::new();
        // It may grow in the meantime.
        let read = file.take(LARGEST).read_to_end(&mut bytes);
        read.map_err(|_| Unreadable::Closed)?;
        Clip::parse(&bytes)
    }

    pub fn parse(file: &[u8]) -> Result<Clip, Unreadable> {
        let is_wave = file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WAVE");
        let mut rest = file.get(12..).filter(|_| is_wave);
        let mut form = None;
        while let Some(chunk) = rest {
            let (Some(name), Some(size)) = (chunk.get(..4), chunk.get(4..8)) else {
                break;
            };
            let size = u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize;
            let content = &chunk[8..];
            // Whoever records without knowing the end writes 0 or the largest number, and some files were cut off.
            let whole = content.get(..size);
            match name {
                b"fmt " => form = Some(Form::parse(whole.unwrap_or(content))?),
                b"data" => {
                    let content = whole.filter(|all| !all.is_empty()).unwrap_or(content);
                    return form.ok_or(Unreadable::Strange)?.clip(content);
                }
                _ => {}
            }
            // Each one begins at an even place.
            rest = size
                .checked_add(size % 2)
                .and_then(|size| content.get(size..));
        }
        Err(match form {
            Some(_) => Unreadable::Empty,
            None => Unreadable::Strange,
        })
    }

    pub fn length(&self) -> Duration {
        Duration::from_secs_f64(self.samples.len() as f64 / 4.0 / f64::from(self.rate))
    }

    /// Plays it on the loudspeaker in use, and ends with it. 100 percent leaves it as loud as it is. It falls silent if the
    /// answer isn't waited for any longer, and there is a connection to PipeWire only meanwhile.
    pub async fn play(&self, percent: u8) -> Result<(), Error> {
        let socket = socket().ok_or_else(words::missing)?;
        self.play_at(&socket, percent).await
    }

    /// As [`play`](Clip::play), with another socket.
    pub async fn play_at(&self, socket: &Path, percent: u8) -> Result<(), Error> {
        let to = To::Chosen {
            volume: wire::NORMAL * u32::from(percent.min(100)) / 100,
        };
        // Without any loudspeaker, PipeWire waits for one.
        let played = tokio::time::timeout(self.length() + PATIENCE, play(socket, to, self));
        understood(played.await, "play a sound")
    }
}

/// Waits until there is a loudspeaker, but no longer than this. Right after the sign-in PipeWire is only starting.
pub async fn loudspeaker_within(time: Duration) -> bool {
    let wait = async {
        let pipewire = PipeWire::start().await;
        let mut state = pipewire.state();
        state
            .wait_for(|state| state.output().is_some())
            .await
            .is_ok()
    };
    tokio::time::timeout(time, wait).await.unwrap_or(false)
}

/// How the numbers in a file are written.
struct Form {
    kind: Kind,
    channels: usize,
    rate: u32,
    /// Of one number.
    bytes: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Whole,
    Float,
}

impl Form {
    fn parse(head: &[u8]) -> Result<Form, Unreadable> {
        let two = |at: usize| {
            let bytes = head.get(at..at + 2).ok_or(Unreadable::Strange)?;
            Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
        };
        let rate = u32::from(two(4)?) | u32::from(two(6)?) << 16;
        let kind = match two(0)? {
            // The newer form says it further behind, for files with many channels or bits.
            0xfffe => two(24)?,
            kind => kind,
        };
        let (kind, bytes) = match (kind, two(14)?) {
            (1, bits @ (8 | 16 | 24 | 32)) => (Kind::Whole, usize::from(bits / 8)),
            (3, bits @ (32 | 64)) => (Kind::Float, usize::from(bits / 8)),
            _ => return Err(Unreadable::Strange),
        };
        let channels = usize::from(two(2)?);
        // What one moment takes. If this says something else, nobody knows what is in between.
        let fits = usize::from(two(12)?) == channels * bytes;
        if !fits || !(1..=8).contains(&channels) || !(4_000..=192_000).contains(&rate) {
            return Err(Unreadable::Strange);
        }
        Ok(Form {
            kind,
            channels,
            rate,
            bytes,
        })
    }

    fn number(&self, bytes: &[u8]) -> f32 {
        match (self.kind, bytes) {
            // Only these are written without a sign.
            (Kind::Whole, [one]) => (f32::from(*one) - 128.0) / 128.0,
            (Kind::Whole, [a, b]) => f32::from(i16::from_le_bytes([*a, *b])) / 32_768.0,
            // The upper bits are more than enough.
            (Kind::Whole, [.., a, b, c]) => {
                (i32::from_le_bytes([0, *a, *b, *c]) >> 8) as f32 / 8_388_608.0
            }
            (Kind::Float, [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
            (Kind::Float, [a, b, c, d, e, f, g, h]) => {
                f64::from_le_bytes([*a, *b, *c, *d, *e, *f, *g, *h]) as f32
            }
            _ => 0.0,
        }
    }

    fn clip(&self, content: &[u8]) -> Result<Clip, Unreadable> {
        let moments = content.chunks_exact(self.channels * self.bytes);
        let count = moments.len();
        if count == 0 {
            return Err(Unreadable::Empty);
        }
        if count as u64 > u64::from(self.rate) * LONGEST_CLIP.as_secs() {
            return Err(Unreadable::TooLong);
        }
        // Nobody hears more than 48 kHz can hold. And ten seconds of 96 kHz are more than PipeWire takes at once, although it
        // doesn't say so: they are never played.
        let step = self.rate.div_ceil(48_000) as usize;
        let mut samples = Vec::with_capacity(count.div_ceil(step) * 4);
        let moments: Vec<&[u8]> = moments.collect();
        for some in moments.chunks(step) {
            // Of more than two channels, the first two are left and right. A single one is both.
            for side in [0, usize::from(self.channels > 1)] {
                let at = side * self.bytes;
                let sum: f32 = some
                    .iter()
                    .map(|moment| self.number(&moment[at..at + self.bytes]))
                    .sum();
                let value = sum / some.len() as f32;
                // What isn't a number at all becomes 0.
                let value = (value.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                samples.extend(value.to_le_bytes());
            }
        }
        Ok(Clip {
            rate: self.rate / step as u32,
            samples,
        })
    }
}

/// Where a sound goes, and how loud.
pub(super) enum To<'a> {
    /// To this device and no other one, as loud as it is.
    Device(&'a str),
    /// To whatever everything goes to.
    Chosen { volume: u32 },
}

const PLAY: u32 = FIRST;
const END: u32 = FIRST + 1;

/// Plays it. Ends when it has been heard.
pub(super) async fn play(socket: &Path, to: To<'_>, clip: &Clip) -> Result<(), Refusal> {
    let mut link = Link::open(socket).await?;
    let request = request(&to, clip.rate, clip.samples.len() as u32);
    link.send(&request.message(command::CREATE_PLAYBACK_STREAM, PLAY))
        .await?;
    let answer = link.answer(PLAY).await?;
    let channel = Reader::new(&answer).number().ok_or(Refusal::Lost)?;
    link.send(&wire::sound(channel, &clip.samples)).await?;
    let end = Writer::default().number(channel);
    link.send(&end.message(command::DRAIN_PLAYBACK_STREAM, END))
        .await?;
    link.answer(END).await.map(drop)
}

fn request(to: &To<'_>, rate: u32, length: u32) -> Writer {
    let (volume, stays, about) = match to {
        To::Device(_) => (
            wire::NORMAL,
            true,
            [("media.name", "Test"), ("media.role", "test")],
        ),
        To::Chosen { volume } => (
            *volume,
            false,
            [("media.name", "Sounds"), ("media.role", "event")],
        ),
    };
    let writer = Writer::default()
        .samples(Samples::Whole, rate, LEFT_AND_RIGHT)
        .number(wire::NONE);
    let writer = match to {
        To::Device(id) => writer.text(id),
        To::Chosen { .. } => writer.no_text(),
    };
    let writer = writer
        .number(wire::NONE)
        .flag(false)
        // Room for all of it at once. When to begin and how much to ask for is up to PipeWire.
        .number(length)
        .number(wire::NONE)
        .number(wire::NONE)
        .number(0)
        .volumes(&[volume; 2]);
    // Channels stay as they are, format, rate and channels are ours, it stays on this device or not, and so does its rate.
    let writer = [false, false, false, false, false, stays, false]
        .into_iter()
        .fold(writer, Writer::flag);
    writer
        // Not muted, and no hurry
        .flag(false)
        .flag(false)
        .properties(&about)
        // The volume above counts. Early requests, mute, keeping the device awake, failing if it sleeps, relative, passed
        // through
        .flag(true)
        .flag(false)
        .flag(true)
        .flag(false)
        .flag(false)
        .flag(false)
        .flag(false)
        // No other formats
        .small(0)
}

impl Clip {
    pub(super) fn new(rate: u32, samples: Vec<u8>) -> Clip {
        Clip { rate, samples }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file as most programs write it.
    fn file(kind: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
        let moment = channels * bits / 8;
        let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
        file.extend(kind.to_le_bytes());
        file.extend(channels.to_le_bytes());
        file.extend(rate.to_le_bytes());
        file.extend((rate * u32::from(moment)).to_le_bytes());
        file.extend(moment.to_le_bytes());
        file.extend(bits.to_le_bytes());
        file.extend(b"data");
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(data);
        file
    }

    #[track_caller]
    fn values(file: &[u8]) -> Vec<i16> {
        let clip = Clip::parse(file).unwrap();
        let numbers = clip.samples.as_chunks::<2>().0.iter();
        numbers.map(|two| i16::from_le_bytes(*two)).collect()
    }

    #[test]
    fn every_usual_kind_of_number_is_understood() {
        let half = [0x4000i16.to_le_bytes(), (-0x4000i16).to_le_bytes()].concat();
        assert_eq!(values(&file(1, 2, 48_000, 16, &half)), [16_384, -16_384]);
        // One channel is heard on both sides.
        assert_eq!(
            values(&file(1, 1, 8_000, 8, &[192, 128])),
            [16_384, 16_384, 0, 0]
        );
        let three = [0, 0, 0x40, 0, 0, 0xc0];
        assert_eq!(values(&file(1, 2, 44_100, 24, &three)), [16_384, -16_384]);
        let four = [0, 0, 0, 0x40, 0, 0, 0, 0xc0];
        assert_eq!(values(&file(1, 2, 44_100, 32, &four)), [16_384, -16_384]);
        let float = [0.5f32.to_le_bytes(), 7f32.to_le_bytes()].concat();
        assert_eq!(values(&file(3, 2, 44_100, 32, &float)), [16_384, 32_767]);
        let double = [(-0.5f64).to_le_bytes(), f64::NAN.to_le_bytes()].concat();
        assert_eq!(values(&file(3, 2, 44_100, 64, &double)), [-16_384, 0]);
        // Of six channels, the first two.
        let six: Vec<u8> = (1..=6i16).flat_map(|n| (n * 1000).to_le_bytes()).collect();
        assert_eq!(values(&file(1, 6, 48_000, 16, &six)), [1000, 2000]);
        // Twice as fine as needed.
        let fine: Vec<u8> = [0i16, 0, 2000, 4000]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        let clip = Clip::parse(&file(1, 2, 192_000, 16, &fine)).unwrap();
        assert_eq!((clip.rate, clip.samples.len()), (48_000, 4));
    }

    #[test]
    fn heads_with_more_in_them_and_without_an_end_are_fine() {
        let sound = 1000i16.to_le_bytes();
        // Something else before the sound, with an odd length.
        let mut more = file(1, 1, 48_000, 16, &sound);
        more.splice(36..36, *b"LIST\x03\0\0\0abc\0");
        assert_eq!(values(&more), [1000, 1000]);
        // The newer form
        let mut newer = file(0xfffe, 1, 48_000, 16, &sound);
        newer[16] = 40;
        let mut rest = vec![22, 0, 16, 0, 4, 0, 0, 0, 1, 0];
        rest.resize(24, 0);
        newer.splice(36..36, rest);
        assert_eq!(values(&newer), [1000, 1000]);
        // Whoever has written it didn't know how long it would be, or it was cut off.
        for length in [0, 5, u32::MAX] {
            let mut open = file(1, 1, 48_000, 16, &sound);
            open[40..44].copy_from_slice(&length.to_le_bytes());
            assert_eq!(values(&open), [1000, 1000], "{length}");
        }
    }

    #[test]
    fn hostile_files_are_refused_and_never_break_anything() {
        let good = file(1, 2, 48_000, 16, &[1; 40]);
        let refused = |file: &[u8]| Clip::parse(file).unwrap_err();
        assert_eq!(refused(b""), Unreadable::Strange);
        assert_eq!(refused(b"ID3 is another kind of file"), Unreadable::Strange);
        assert_eq!(refused(&good[..36]), Unreadable::Empty);
        assert_eq!(refused(&good[..44]), Unreadable::Empty);
        // No channels, many, no time, a kind that needs more than a reader, and lengths that contradict each other
        for (at, bytes) in [
            (22, &[0, 0][..]),
            (22, &[255, 255]),
            (24, &[0, 0, 0, 0]),
            (24, &[255, 255, 255, 255]),
            (20, &[2, 0]),
            (20, &[0xfe, 0xff]),
            (34, &[12, 0]),
            (32, &[3, 0]),
            // The head after the sound
            (12, b"abcd"),
        ] {
            let mut file = good.clone();
            file[at..at + bytes.len()].copy_from_slice(bytes);
            assert_eq!(refused(&file), Unreadable::Strange, "{bytes:?} at {at}");
        }
        let long = file(1, 1, 8_000, 8, &vec![128; 80_001]);
        assert_eq!(refused(&long), Unreadable::TooLong);
        let longest = file(1, 1, 8_000, 8, &vec![128; 80_000]);
        assert_eq!(Clip::parse(&longest).unwrap().length(), LONGEST_CLIP);
        // Every byte changed, and every length
        for at in 0..good.len() {
            let _ = Clip::parse(&good[..at]);
            for value in [0, 1, 0x7f, 0x80, 0xff] {
                let mut file = good.clone();
                file[at] = value;
                let _ = Clip::parse(&file);
            }
        }
    }

    #[test]
    fn only_ordinary_files_of_a_sensible_size_are_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        assert_eq!(Clip::read(&path("gone.wav")), Err(Unreadable::Gone));
        assert_eq!(Clip::read(folder.path()), Err(Unreadable::Strange));
        let pipe = path("pipe.wav");
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, 0o600.into()).unwrap();
        assert_eq!(Clip::read(&pipe), Err(Unreadable::Strange));
        // It takes no room on the disk, and would take a lot of memory.
        let large = std::fs::File::create(path("large.wav")).unwrap();
        large.set_len(1 << 40).unwrap();
        assert_eq!(Clip::read(&path("large.wav")), Err(Unreadable::TooLong));
        std::fs::write(path("good.wav"), file(1, 1, 8_000, 8, &[128; 800])).unwrap();
        let good = Clip::read(&path("good.wav")).unwrap();
        assert_eq!(good.length(), Duration::from_millis(100));
    }
}
