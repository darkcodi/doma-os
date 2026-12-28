//! The sounds of Doma, worked out from numbers: no recording, no sample and nobody else's melody.
//!
//! Everything that rings is a sum of sines that fade ([`synth`]). [`bells`] says which of them, for each [`Event`],
//! [`room`] puts them into a small room, and [`measure`] makes all of them equally loud and checks them, because whoever
//! writes such numbers can't always listen.
//!
//! **D and A** are the first and the last letter of Doma, and notes. Doma begins with them when it starts, and ends with A and D
//! when it goes. The shape of a sound says what has happened:
//!
//! | Event | Shape |
//! | --- | --- |
//! | A question | Goes up, and stays open |
//! | A warning | The same twice |
//! | Something went wrong | Goes down to two notes that don't fit |
//! | A notification | One light note, with a short one before it |
//! | A device | Two short strokes: up when it comes, down when it goes |
//! | The battery is low | Three notes down, each later and softer than it should be |
//! | The Trash | Paper, and never a note |
//! | The screen | A chord that closes with a latch, or a latch and a chord that opens |
//!
//! Whoever builds Doma writes them into files (`nix/package.nix`, `tests/stage.sh`), and the session manager plays those. No
//! program works one out while somebody waits.

pub mod bells;
pub mod measure;
pub mod room;
pub mod synth;
pub mod wav;

/// Samples in a second.
pub const RATE: u32 = 48_000;

/// Left and right, from -1 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub sides: [Vec<f32>; 2],
}

impl Sound {
    pub fn silence(seconds: f32) -> Sound {
        let side = vec![0.0; samples(seconds)];
        Sound {
            sides: [side.clone(), side],
        }
    }

    pub fn len(&self) -> usize {
        self.sides[0].len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn seconds(&self) -> f32 {
        self.len() as f32 / RATE as f32
    }

    pub fn peak(&self) -> f32 {
        let all = self.sides.iter().flatten();
        all.fold(0.0, |most, value| most.max(value.abs()))
    }

    pub fn louder(&mut self, factor: f32) {
        self.sides
            .iter_mut()
            .flatten()
            .for_each(|value| *value *= factor);
    }

    /// The other one after this one.
    pub fn then(&mut self, other: &Sound) {
        for (side, more) in self.sides.iter_mut().zip(&other.sides) {
            side.extend(more);
        }
    }
}

pub(crate) fn samples(seconds: f32) -> usize {
    (seconds * RATE as f32).round() as usize
}

/// What can happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Event {
    Start,
    Leave,
    Question,
    Warning,
    Wrong,
    Notification,
    Plugged,
    Unplugged,
    BatteryLow,
    Trash,
    Locked,
    Unlocked,
}

impl Event {
    pub const ALL: [Event; 12] = [
        Event::Start,
        Event::Leave,
        Event::Question,
        Event::Warning,
        Event::Wrong,
        Event::Notification,
        Event::Plugged,
        Event::Unplugged,
        Event::BatteryLow,
        Event::Trash,
        Event::Locked,
        Event::Unlocked,
    ];

    /// The name of its file.
    pub fn name(self) -> &'static str {
        match self {
            Event::Start => "start",
            Event::Leave => "leave",
            Event::Question => "question",
            Event::Warning => "warning",
            Event::Wrong => "wrong",
            Event::Notification => "notification",
            Event::Plugged => "plugged",
            Event::Unplugged => "unplugged",
            Event::BatteryLow => "battery-low",
            Event::Trash => "trash",
            Event::Locked => "locked",
            Event::Unlocked => "unlocked",
        }
    }

    /// How loud it is, in LUFS: the loudest 400 ms, weighted as an ear does. Speech on television has -23, music
    /// from today about -10. What happens often, and what somebody has just done by hand, is softer.
    pub fn loudness(self) -> f32 {
        match self {
            Event::Wrong => -23.0,
            Event::Start | Event::Warning | Event::BatteryLow => -24.0,
            Event::Leave | Event::Question => -25.0,
            Event::Notification => -27.0,
            Event::Trash => -28.0,
            Event::Plugged | Event::Unplugged | Event::Locked | Event::Unlocked => -29.0,
        }
    }

    /// The shortest and the longest that it may be, in seconds.
    pub fn length(self) -> [f32; 2] {
        match self {
            Event::Start => [1.5, 4.0],
            Event::Leave => [1.0, 2.0],
            Event::Wrong | Event::BatteryLow => [0.2, 1.3],
            Event::Trash => [0.5, 1.0],
            _ => [0.1, 0.9],
        }
    }
}

/// Works one out. It is the same every time, and takes a few milliseconds.
pub fn sound(event: Event) -> Sound {
    let mut sound = bells::play(event);
    let louder = event.loudness() - measure::loudness(&sound);
    sound.louder(10f32.powf(louder / 20.0));
    sound
}

/// Writes every sound as `EVENT.wav` into this folder.
pub fn write(folder: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    for event in Event::ALL {
        let file = folder.join(format!("{}.wav", event.name()));
        std::fs::write(file, wav::bytes(&sound(event)))?;
    }
    Ok(())
}

/// All of them, one after the other, to listen to.
pub fn row() -> Sound {
    let mut row = Sound::silence(0.3);
    for event in Event::ALL {
        row.then(&sound(event));
        row.then(&Sound::silence(0.9));
    }
    row
}

#[cfg(test)]
mod tests;
