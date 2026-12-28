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

    /// An electric piano: a small hammer on a thin rod beside a bar that sings with it. Round, with a little glass in the stroke.
    pub fn piano() -> Body {
        Body {
            swings: vec![
                Swing(1.0, 1.0, 2.4),
                Swing(2.0, 0.34, 1.3),
                Swing(3.0, 0.13, 0.7),
                Swing(4.0, 0.07, 0.45),
                Swing(5.0, 0.03, 0.3),
                Swing(7.02, 0.06, 0.16),
                Swing(13.9, 0.03, 0.06),
            ],
            attack: 0.004,
            tick: (0.03, 1500.0),
            apart: 4.0,
        }
    }

    /// A small bell of glass: one clear tone, and high ones that are gone at once.
    pub fn glass() -> Body {
        Body {
            swings: vec![
                Swing(1.0, 1.0, 1.7),
                Swing(2.0, 0.12, 0.9),
                Swing(3.01, 0.12, 0.6),
                Swing(5.41, 0.15, 0.3),
                Swing(8.9, 0.05, 0.12),
            ],
            attack: 0.003,
            tick: (0.02, 4000.0),
            apart: 3.0,
        }
    }

    /// A thin string, plucked near its end, which makes it bright.
    pub fn pluck(seconds: f32) -> Body {
        let swing = |n: u16| {
            let n = f32::from(n);
            // Strings are a little too high in their upper tones.
            let high = n * (1.0 + 0.0001 * n * n);
            let strength = (n * PI / 7.0).sin().abs() / (PI / 7.0).sin() / n.powf(1.6);
            Swing(high, strength, seconds / (1.0 + 0.08 * n * n))
        };
        Body {
            swings: (1..=16).map(swing).collect(),
            attack: 0.002,
            tick: (0.04, 2600.0),
            apart: 2.0,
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

    /// Noise around a height that moves, without what is above `top`, or each stroke would click. `loud` says how strong it is at
    /// each moment.
    fn noise(
        &mut self,
        at: f32,
        seconds: f32,
        hertz: [f32; 2],
        top: f64,
        place: f32,
        loud: impl Fn(f32) -> f32,
    ) {
        let angle = (place.clamp(-1.0, 1.0) + 1.0) * PI / 4.0;
        let mut noise: Vec<f32> = (0..samples(seconds))
            .map(|_| self.dice() * 2.0 - 1.0)
            .collect();
        for _ in 0..3 {
            noise = Filter::below(top).all(&noise);
        }
        for (side, share) in [angle.cos(), angle.sin()].into_iter().enumerate() {
            let (mut low, mut band) = (0.0f32, 0.0f32);
            let mut noise = noise.iter();
            self.add(side, at, seconds, |t| {
                let now = hertz[0] * (hertz[1] / hertz[0]).powf(t / seconds);
                // Chamberlin's filter, which lets through what is around `now`.
                let step = 2.0 * (PI * now / RATE as f32).sin();
                low += step * band;
                let high = noise.next().copied().unwrap_or(0.0) - low - 0.9 * band;
                band += step * high;
                band * loud(t) * share
            });
        }
    }

    /// Something soft that brushes past.
    pub fn rustle(&mut self, at: f32, seconds: f32, hertz: [f32; 2], strength: f32, place: f32) {
        self.noise(at, seconds, hertz, 5000.0, place, |t| {
            let part = t / seconds;
            strength * ease(part / 0.2) * ease((1.0 - part) / 0.8)
        });
    }

    /// A hand closes around a sheet of paper: tiny cracks, few of them loud, close together in the middle and rare at both ends.
    pub fn crumple(&mut self, at: f32, seconds: f32, cracks: u8, strength: f32) {
        self.rustle(at, seconds, [2400.0, 3600.0], strength * 0.06, 0.0);
        for _ in 0..cracks {
            let when = at + seconds * (self.dice() + self.dice() + self.dice()) / 3.0;
            let loud = strength * (0.15 + 0.85 * self.dice().powi(3));
            let high = 1800.0 * 3.4f32.powf(self.dice());
            let long = 0.005 + 0.022 * self.dice();
            let place = self.dice() - 0.5;
            self.noise(when, long, [high, high * 0.8], 8500.0, place, |t| {
                loud * ease(t / 0.0008) * (-5.0 * t / long).exp() * ease((long - t) / 0.002)
            });
        }
    }

    /// A sheet that slides over another one, and trembles a little.
    pub fn slide(&mut self, at: f32, seconds: f32, hertz: [f32; 2], strength: f32, place: f32) {
        self.noise(at, seconds, hertz, 7000.0, place, |t| {
            let part = t / seconds;
            let trembles = 0.75 + 0.25 * (TAU * 27.0 * t + 3.0 * (TAU * 6.0 * t).sin()).sin();
            strength * trembles * ease(part / 0.4) * ease((1.0 - part) / 0.6)
        });
    }

    /// A chord of strings that swells and fades: how many seconds it comes, stays and goes.
    ///
    /// A steady tone is the pipe of an organ. So six players share each note, three on each side. None of them begins at the same
    /// moment or is exactly in tune, each lets the tone sway once it has settled, and the bows press harder in the middle: there
    /// it isn't only louder, but brighter, too.
    pub fn strings(&mut self, notes: &[&str], at: f32, [come, stay, go]: [f32; 3], strength: f32) {
        for name in notes {
            for (player, cents) in [-7.0, 6.5, 4.0, -4.5, -0.5, 1.0].into_iter().enumerate() {
                let hertz = note(name) * 2f32.powf((cents + 2.0 * self.dice() - 1.0) / 1200.0);
                let late = 0.07 * self.dice();
                let whole = come + stay + go - late;
                let sways = 4.6 + 1.2 * self.dice();
                // Up to a tenth of a semitone to each side.
                let sway = 0.004 + 0.002 * self.dice();
                // Added up in f64, or the rounding would hiss.
                let mut turn = f64::from(self.dice());
                self.add(player % 2, at + late, whole, |t| {
                    let shape = ease(t / come) * ease((whole - t) / go);
                    let settled = ease((t - 0.45) / 0.9);
                    let off = sway * settled * (TAU * sways * t).sin();
                    turn = (turn + f64::from(hertz * (1.0 + off)) / f64::from(RATE)).fract();
                    let (sin, cos) = (TAU * turn as f32).sin_cos();
                    let open = 450.0 * 5f32.powf(shape);
                    let (mut s, mut c, mut all) = (sin, cos, 0.0);
                    for n in 1..=12u8 {
                        let n = f32::from(n);
                        let above = (n * hertz / open).powi(2);
                        all += s / n / (1.0 + above * above).sqrt();
                        (s, c) = (s * cos + c * sin, c * cos - s * sin);
                    }
                    0.7 * strength * shape * all
                });
            }
        }
    }
}
