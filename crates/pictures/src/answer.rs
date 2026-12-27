//! What a reader is asked for, and how it answers. Both sides are in one build, so this has no versions.
//!
//! The answer begins with [`HEAD`] numbers of 32 bits, the lowest byte first. Then there are two for the width and height of
//! each level, and then the pixels of all levels, row by row: red, green, blue and opacity, the first three multiplied with the
//! last. For a picture that moves, each frame is such an answer.

use std::io::{self, Write};

/// "DOMA"
pub const MAGIC: u32 = 0x414d_4f44;
pub const HEAD: usize = 8;
/// More levels than this make no sense: each is half as large as the one before.
pub const LEVELS: usize = 16;

/// What is asked for, as the first words of the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    /// No side longer than this. With opacity, and the colors multiplied with it.
    Small(u32),
    /// All of it, and smaller copies. If it has more pixels than this, it begins with a smaller one.
    Whole(u64),
    /// One frame after the other, from the beginning again after the last, no side longer than this.
    Moving(u32),
}

impl Want {
    pub fn words(self) -> [String; 2] {
        match self {
            Want::Small(side) => ["small".into(), side.to_string()],
            Want::Whole(most) => ["whole".into(), most.to_string()],
            Want::Moving(side) => ["moving".into(), side.to_string()],
        }
    }

    pub fn read(word: &str, number: &str) -> Option<Want> {
        let side = || {
            number
                .parse()
                .ok()
                .filter(|side| (1..=16_384).contains(side))
        };
        match word {
            "small" => side().map(Want::Small),
            "whole" => number.parse().ok().map(Want::Whole),
            "moving" => side().map(Want::Moving),
            _ => None,
        }
    }
}

/// How it went. The numbers are what stands in the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Fine = 0,
    Unknown = 1,
    Damaged = 2,
    TooLarge = 3,
}

impl Outcome {
    pub fn of(number: u32) -> Outcome {
        match number {
            0 => Outcome::Fine,
            1 => Outcome::Unknown,
            3 => Outcome::TooLarge,
            _ => Outcome::Damaged,
        }
    }
}

/// The first numbers of an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head {
    pub outcome: Outcome,
    /// The size of the picture itself, the right way up.
    pub width: u32,
    pub height: u32,
    /// Something shows through somewhere.
    pub is_clear: bool,
    pub moves: bool,
    /// How long this frame shows, in milliseconds.
    pub delay: u32,
    pub levels: u32,
}

impl Head {
    /// An answer without a picture.
    pub fn problem(outcome: Outcome) -> Head {
        Head {
            outcome,
            width: 0,
            height: 0,
            is_clear: false,
            moves: false,
            delay: 0,
            levels: 0,
        }
    }

    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        let numbers = [
            MAGIC,
            self.outcome as u32,
            self.width,
            self.height,
            u32::from(self.is_clear),
            u32::from(self.moves),
            self.delay,
            self.levels,
        ];
        for number in numbers {
            to.write_all(&number.to_le_bytes())?;
        }
        Ok(())
    }

    /// `None` if this isn't how an answer begins.
    pub fn read(from: &[u8]) -> Option<Head> {
        let mut numbers = [0; HEAD];
        for (at, number) in numbers.iter_mut().enumerate() {
            *number = number_at(from, at)?;
        }
        let [magic, outcome, width, height, clear, moves, delay, levels] = numbers;
        let outcome = Outcome::of(outcome);
        if outcome != Outcome::Fine {
            return (magic == MAGIC).then(|| Head::problem(outcome));
        }
        let fits =
            magic == MAGIC && width > 0 && height > 0 && (1..=LEVELS as u32).contains(&levels);
        fits.then_some(Head {
            outcome,
            width,
            height,
            is_clear: clear == 1,
            moves: moves == 1,
            delay,
            levels,
        })
    }
}

/// The number at this place of an answer.
pub fn number_at(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at * 4..at * 4 + 4)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}
