//! A small room around a sound, and the filters.

use crate::{RATE, Sound};
use std::f64::consts::TAU;

/// A filter with two poles, after the formulas that everybody uses (Robert Bristow-Johnson).
#[derive(Debug, Clone)]
pub struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    past: [f64; 2],
}

impl Filter {
    pub fn new(b: [f64; 3], a: [f64; 2]) -> Filter {
        Filter {
            b,
            a,
            past: [0.0; 2],
        }
    }

    /// Lets through what is higher.
    pub fn above(hertz: f64) -> Filter {
        let (sin, cos) = (TAU * hertz / f64::from(RATE)).sin_cos();
        let alpha = sin / 2f64.sqrt();
        let whole = 1.0 + alpha;
        let b = (1.0 + cos) / 2.0 / whole;
        Filter::new(
            [b, -2.0 * b, b],
            [-2.0 * cos / whole, (1.0 - alpha) / whole],
        )
    }

    /// Lets through what is lower.
    pub fn below(hertz: f64) -> Filter {
        let (sin, cos) = (TAU * hertz / f64::from(RATE)).sin_cos();
        let alpha = sin / 2f64.sqrt();
        let whole = 1.0 + alpha;
        let b = (1.0 - cos) / 2.0 / whole;
        Filter::new([b, 2.0 * b, b], [-2.0 * cos / whole, (1.0 - alpha) / whole])
    }

    pub fn next(&mut self, value: f64) -> f64 {
        let out = self.b[0] * value + self.past[0];
        self.past[0] = self.b[1] * value - self.a[0] * out + self.past[1];
        self.past[1] = self.b[2] * value - self.a[1] * out;
        out
    }

    pub fn all(mut self, side: &[f32]) -> Vec<f32> {
        side.iter()
            .map(|value| self.next(f64::from(*value)) as f32)
            .collect()
    }
}

/// How large a room is, and how much of it is heard.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    /// Seconds until a thousandth is left.
    pub seconds: f32,
    pub share: f32,
    /// How far the walls are from each other. 1 is a small room. Anything above it has [`CORNERS`], too.
    pub size: f32,
}

/// Walls at eight distances, in samples. They share no factor, so that their echoes don't fall together.
const WALLS: [usize; 8] = [701, 887, 1019, 1213, 1427, 1609, 1823, 2063];

/// Niches in the walls of a wide room, in samples, for each side. They spread an echo, because with the walls so far apart one
/// would hear them one by one after a short sound.
const CORNERS: [[usize; 3]; 2] = [[149, 331, 523], [163, 353, 541]];

/// Gives back everything that goes in, equally strong at every height, but spread.
struct Corner(Vec<f32>);

impl Corner {
    fn next(&mut self, i: usize, value: f32) -> f32 {
        let place = i % self.0.len();
        let past = self.0[place];
        let out = past - 0.6 * value;
        self.0[place] = value + 0.6 * out;
        out
    }
}

impl Room {
    /// Adds the echoes to a sound. What was silent before the sound stays silent.
    pub fn around(self, sound: &mut Sound) {
        // Odd, so that they still share few factors.
        let walls = WALLS.map(|length| (length as f32 * self.size) as usize | 1);
        let mut lines = walls.map(|length| vec![0.0f32; length]);
        let corners = CORNERS.map(|side| side.map(|length| Corner(vec![0.0; length])));
        let mut corners = (self.size > 1.0).then_some(corners);
        let mut soft = [0.0f32; 8];
        let back = walls.map(|length| {
            let seconds = length as f32 / RATE as f32;
            10f32.powf(-3.0 * seconds / self.seconds)
        });
        for i in 0..sound.len() {
            let mut heard = [0.0f32; 8];
            for (n, line) in lines.iter().enumerate() {
                // Walls swallow what is high first.
                soft[n] += 0.55 * (line[i % line.len()] - soft[n]);
                heard[n] = soft[n] * back[n];
            }
            let all: f32 = heard.iter().sum::<f32>() / 4.0;
            let mut goes_in = [sound.sides[0][i], sound.sides[1][i]];
            for (value, side) in goes_in.iter_mut().zip(corners.iter_mut().flatten()) {
                for corner in side {
                    *value = corner.next(i, *value);
                }
            }
            for (n, line) in lines.iter_mut().enumerate() {
                let place = i % line.len();
                line[place] = goes_in[n % 2] + heard[n] - all;
            }
            for side in 0..2 {
                let echo = heard[side] - heard[side + 2] + heard[side + 4] - heard[side + 6];
                sound.sides[side][i] += echo * self.share;
            }
        }
    }
}
