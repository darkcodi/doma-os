//! Things that ring: each is a sum of sines that fade, and a little noise from the stroke.

use crate::{RATE, Sound, room::Filter, samples};
use std::f32::consts::{PI, TAU};

/// One of the ways in which a thing swings: how high beside the lowest one, how strong, and how many seconds it takes until a
/// thousandth is left. The seconds are those of an A of 440 Hz. What is higher fades sooner.
#[derive(Debug, Clone, Copy)]
pub struct Swing(pub f32, pub f32, pub f32);

/// A thing that somebody can strike or pluck.
#[derive(Debug, Clone)]
pub struct Body {
    pub swings: Vec<Swing>,
    /// Seconds until it swings fully. Nothing begins at once, because that would click.
    pub attack: f32,
    /// How loud the stroke itself is, and at which height.
    pub tick: (f32, f32),
    /// How far left and right are out of tune with each other, in hundredths of a semitone. It makes a sound wide and warm.
    pub apart: f32,
}

impl Body {
    /// Metal, thick and soft: more of a chime than of a church.
    pub fn bell() -> Body {
        Body {
            swings: vec![
                Swing(1.0, 1.0, 1.9),
                Swing(2.0, 0.42, 1.2),
                Swing(3.0, 0.16, 0.7),
                Swing(4.02, 0.12, 0.45),
                Swing(6.1, 0.06, 0.2),
                Swing(9.4, 0.03, 0.09),
            ],
            attack: 0.005,
            tick: (0.02, 2600.0),
            apart: 3.0,
        }
    }

    /// A tooth of a steel comb, held at one end. Such a thing swings 6.27 and 17.5 times as fast, too.
    pub fn tooth() -> Body {
        Body {
            swings: vec![
                Swing(1.0, 1.0, 1.5),
                Swing(2.0, 0.10, 0.6),
                Swing(3.0, 0.05, 0.35),
                Swing(6.27, 0.16, 0.16),
                Swing(17.5, 0.02, 0.04),
            ],
            attack: 0.002,
            tick: (0.10, 4200.0),
            apart: 1.0,
        }
    }

    /// A string of gut, plucked at a fifth of its length.
    pub fn string(seconds: f32) -> Body {
        let swing = |n: u16| {
            let n = f32::from(n);
            // Thick strings are a little too high in their upper tones.
            let high = n * (1.0 + 0.0002 * n * n);
            let strength = (n * PI / 5.0).sin().abs() / n.powf(1.35);
            Swing(high, strength, seconds / (1.0 + 0.12 * n * n))
        };
        Body {
            swings: (1..=14).map(swing).collect(),
            attack: 0.002,
            tick: (0.05, 2200.0),
            apart: 1.5,
        }
    }

    /// A small block of hard wood.
    pub fn wood() -> Body {
        Body {
            swings: vec![
                Swing(1.0, 1.0, 0.11),
                Swing(2.57, 0.42, 0.06),
                Swing(4.6, 0.15, 0.035),
                Swing(6.9, 0.06, 0.025),
            ],
            attack: 0.0018,
            tick: (0.25, 3000.0),
            apart: 0.0,
        }
    }
}

/// How one note is played.
#[derive(Debug, Clone, Copy)]
pub struct Stroke {
    /// In seconds.
    pub at: f32,
    pub strength: f32,
    /// -1 is left, 1 is right.
    pub place: f32,
    /// When a hand stops it.
    pub until: Option<f32>,
}

impl Stroke {
    pub fn at(at: f32) -> Stroke {
        Stroke {
            at,
            strength: 1.0,
            place: 0.0,
            until: None,
        }
    }

    pub fn strength(self, strength: f32) -> Stroke {
        Stroke { strength, ..self }
    }

    pub fn place(self, place: f32) -> Stroke {
        Stroke { place, ..self }
    }

    pub fn until(self, until: f32) -> Stroke {
        Stroke {
            until: Some(until),
            ..self
        }
    }
}

/// The height of a note such as `F#5`. A4 has 440 Hz.
pub fn note(name: &str) -> f32 {
    let (letter, rest) = name.split_at(1);
    let steps = match letter {
        "C" => -9,
        "D" => -7,
        "E" => -5,
        "F" => -4,
        "G" => -2,
        "A" => 0,
        "B" => 2,
        _ => panic!("{name} isn't a note"),
    };
    let (sign, octave) = match rest.strip_prefix('#') {
        Some(octave) => (1, octave),
        None => match rest.strip_prefix('b') {
            Some(octave) => (-1, octave),
            None => (0, rest),
        },
    };
    let octave: i32 = octave.parse().expect("a note ends with its octave");
    440.0 * 2f32.powf((steps + sign + 12 * (octave - 4)) as f32 / 12.0)
}

/// Goes from 0 to 1 without a corner.
fn ease(part: f32) -> f32 {
    0.5 - 0.5 * (PI * part.clamp(0.0, 1.0)).cos()
}

/// Something that is being put together.
pub struct Piece {
    pub sound: Sound,
    dice: u32,
}

impl Piece {
    pub fn new(seconds: f32) -> Piece {
        Piece {
            sound: Sound::silence(seconds),
            dice: 0x0d0a_a0d0,
        }
    }

    /// The same numbers in every build, from 0 to 1.
    pub fn dice(&mut self) -> f32 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 17;
        self.dice ^= self.dice << 5;
        (self.dice >> 8) as f32 / (1 << 24) as f32
    }

    /// Adds what `value` gives for each moment, in seconds from the beginning.
    fn add(&mut self, side: usize, at: f32, seconds: f32, mut value: impl FnMut(f32) -> f32) {
        let from = samples(at);
        let place = self.sound.sides[side].iter_mut().skip(from);
        for (i, sample) in place.take(samples(seconds)).enumerate() {
            *sample += value(i as f32 / RATE as f32);
        }
    }

    pub fn strike(&mut self, body: &Body, hertz: f32, stroke: Stroke) {
        // Equal power, so that it is as loud on the side as in the middle.
        let angle = (stroke.place.clamp(-1.0, 1.0) + 1.0) * PI / 4.0;
        for (side, share) in [angle.cos(), angle.sin()].into_iter().enumerate() {
            let cents = body.apart * (side as f32 - 0.5);
            for Swing(high, strength, seconds) in &body.swings {
                let hertz = hertz * high * 2f32.powf(cents / 1200.0);
                // Nobody hears more, and close to half of the rate it would fold back.
                if hertz > 15_000.0 {
                    continue;
                }
                let seconds = seconds * (440.0 * high / hertz).sqrt();
                let loud = strength * stroke.strength * share;
                self.add(side, stroke.at, seconds * 1.4, |t| {
                    let mut now = loud * ease(t / body.attack) * (-6.9 * t / seconds).exp();
                    if let Some(until) = stroke.until {
                        now *= 1.0 - ease((stroke.at + t - until) / 0.03);
                    }
                    now * (TAU * hertz * t).sin()
                });
            }
        }
        let (loud, high) = body.tick;
        let tick = stroke.strength * loud;
        self.rustle(stroke.at, 0.006, [high, high], tick, stroke.place);
    }

    /// Noise around a height that moves, as of paper or of air.
    pub fn rustle(&mut self, at: f32, seconds: f32, hertz: [f32; 2], strength: f32, place: f32) {
        let angle = (place.clamp(-1.0, 1.0) + 1.0) * PI / 4.0;
        let mut noise: Vec<f32> = (0..samples(seconds))
            .map(|_| self.dice() * 2.0 - 1.0)
            .collect();
        // Without what is far above it, or each stroke would click.
        for _ in 0..3 {
            noise = Filter::below(5000.0).all(&noise);
        }
        for (side, share) in [angle.cos(), angle.sin()].into_iter().enumerate() {
            let (mut low, mut band) = (0.0f32, 0.0f32);
            let mut noise = noise.iter();
            self.add(side, at, seconds, |t| {
                let part = t / seconds;
                let now = hertz[0] * (hertz[1] / hertz[0]).powf(part);
                // Chamberlin's filter, which lets through what is around `now`.
                let step = 2.0 * (PI * now / RATE as f32).sin();
                low += step * band;
                let high = noise.next().copied().unwrap_or(0.0) - low - 0.9 * band;
                band += step * high;
                let shape = ease(part / 0.2) * ease((1.0 - part) / 0.8);
                band * shape * strength * share
            });
        }
    }

    /// A chord of strings that comes and goes slowly.
    pub fn pad(&mut self, notes: &[&str], at: f32, [come, stay, go]: [f32; 3], strength: f32) {
        for (i, name) in notes.iter().enumerate() {
            for side in 0..2 {
                for n in 1..=7u8 {
                    // Each side has two players, and nobody is exactly in tune.
                    for (cents, phase) in [(-5.0, 0.3), (4.0, 2.1)] {
                        let cents = cents + side as f32 * 2.0 + i as f32 * 0.7;
                        let n = f32::from(n);
                        let hertz = note(name) * n * 2f32.powf(cents / 1200.0);
                        let loud = strength / n.powf(1.9);
                        let phase = phase * (n + i as f32) + side as f32;
                        self.add(side, at, come + stay + go, |t| {
                            let shape = ease(t / come) * ease((come + stay + go - t) / go);
                            loud * shape * (TAU * hertz * t + phase).sin()
                        });
                    }
                }
            }
        }
    }
}
