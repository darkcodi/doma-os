//! What can be said about a sound without ears.

use crate::{RATE, Sound, room::Filter, samples};
use std::f64::consts::PI;

/// Between two windows, in seconds.
const HOP: f32 = 0.01;

/// The loudest 400 ms in LUFS, as in ITU-R BS.1770 and EBU R 128 (*momentary*), at every hundredth of a second and with silence
/// around the sound. A shorter sound shares its strength with that silence, and for an ear, too, it is softer than a long one.
pub fn loudness(sound: &Sound) -> f32 {
    let weighted = sound.sides.each_ref().map(|side| {
        let head = Filter::new(
            [
                1.535_124_859_586_97,
                -2.691_696_189_406_38,
                1.198_392_810_852_85,
            ],
            [-1.690_659_293_182_41, 0.732_480_774_215_85],
        );
        let low = Filter::new(
            [1.0, -2.0, 1.0],
            [-1.990_047_454_833_98, 0.990_072_250_366_21],
        );
        low.all(&head.all(side))
    });
    let power = loudest(&weighted, 0.4);
    -0.691 + 10.0 * power.max(1e-12).log10() as f32
}

/// The highest mean square of both sides together in a window of so many seconds.
fn loudest(sides: &[Vec<f32>; 2], window: f32) -> f64 {
    let (window, hop) = (samples(window), samples(HOP));
    let square = |i: usize| -> f64 { sides.iter().map(|side| f64::from(side[i]).powi(2)).sum() };
    let hops: Vec<f64> = (0..sides[0].len())
        .step_by(hop)
        .map(|from| (from..(from + hop).min(sides[0].len())).map(square).sum())
        .collect();
    let most = (0..hops.len())
        .map(|from| hops[from..].iter().take(window / hop).sum::<f64>())
        .fold(0.0, f64::max);
    most / window as f64
}

/// The same on small loudspeakers, which play hardly anything below 400 Hz.
pub fn loudness_on_a_laptop(sound: &Sound) -> f32 {
    loudness(&Sound {
        sides: sound
            .sides
            .each_ref()
            .map(|side| Filter::above(400.0).all(side)),
    })
}

/// How much sounds above 16 kHz in the worst thousandth of a second, in dB below the peak of the sound. Nothing that is played
/// here goes up that far, but a step from one sample to the next does.
pub fn click(sound: &Sound) -> f32 {
    let worst = sound.sides.iter().map(|side| {
        let mut high = side.clone();
        // Silence after it, so that a hard end shows, too.
        high.extend([0.0; 96]);
        for _ in 0..3 {
            high = Filter::above(16_000.0).all(&high);
        }
        let square = |part: &[f32]| part.iter().map(|v| v * v).sum::<f32>() / part.len() as f32;
        high.chunks(48).map(square).fold(0.0, f32::max)
    });
    10.0 * worst.fold(1e-14, f32::max).log10() - 20.0 * sound.peak().log10()
}

/// How loud the last hundredth of a second is, in dB below the peak.
pub fn end(sound: &Sound) -> f32 {
    let last = sound.len().saturating_sub(samples(0.01));
    let ends = sound.sides.iter().flat_map(|side| &side[last..]);
    let most = ends.fold(1e-7f32, |most, value| most.max(value.abs()));
    20.0 * (most / sound.peak()).log10()
}

/// Strength against height, of a part of a sound.
pub struct Spectrum {
    /// The strength of each line.
    lines: Vec<f64>,
    /// Hertz from one to the next.
    step: f64,
}

/// A tone that stands out: its height in hertz, and its strength beside the strongest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tone(pub f64, pub f64);

impl Spectrum {
    /// Of what sounds from one second to another.
    pub fn new(sound: &Sound, from: f32, to: f32) -> Spectrum {
        let to = samples(to).min(sound.len());
        let from = samples(from).min(to);
        let count = to - from;
        let size = (count * 8).next_power_of_two().max(1 << 10);
        let mut lines = vec![0.0; size / 2];
        for side in &sound.sides {
            let mut real = vec![0.0; size];
            let mut other = vec![0.0; size];
            for (i, value) in side[from..to].iter().enumerate() {
                let window = 0.5 - 0.5 * (2.0 * PI * (i as f64 + 0.5) / count as f64).cos();
                real[i] = f64::from(*value) * window;
            }
            transform(&mut real, &mut other);
            for (i, line) in lines.iter_mut().enumerate() {
                *line += real[i].powi(2) + other[i].powi(2);
            }
        }
        lines.iter_mut().for_each(|line| *line = line.sqrt());
        Spectrum {
            lines,
            step: f64::from(RATE) / size as f64,
        }
    }

    /// How much of the strength is below this height, from 0 to 1.
    pub fn below(&self, hertz: f64) -> f64 {
        let square = |lines: &[f64]| lines.iter().map(|line| line * line).sum::<f64>();
        let end = ((hertz / self.step) as usize).min(self.lines.len());
        square(&self.lines[..end]) / square(&self.lines).max(1e-30)
    }

    /// The middle of all that sounds, in hertz: high is bright, low is dark.
    pub fn middle(&self) -> f64 {
        let (mut sum, mut all) = (0.0, 0.0);
        for (i, line) in self.lines.iter().enumerate() {
            sum += i as f64 * self.step * line * line;
            all += line * line;
        }
        sum / all.max(1e-30)
    }

    /// Everything that stands out by itself and has at least this strength beside the strongest.
    pub fn tones(&self, least: f64) -> Vec<Tone> {
        let most = self.lines.iter().copied().fold(1e-30, f64::max);
        let around = (15.0 / self.step) as usize;
        (around..self.lines.len() - around)
            .filter(|&i| {
                let line = self.lines[i];
                line >= least * most
                    && self.lines[i - around..=i + around]
                        .iter()
                        .all(|other| *other <= line)
            })
            .map(|i| {
                let [a, b, c] = [i - 1, i, i + 1].map(|i| self.lines[i].max(1e-30).ln());
                let between = 0.5 * (a - c) / (a - 2.0 * b + c);
                Tone((i as f64 + between) * self.step, self.lines[i] / most)
            })
            .collect()
    }

    /// The lowest height that is clearly there.
    pub fn lowest(&self) -> f64 {
        self.tones(0.3).first().map_or(0.0, |tone| tone.0)
    }

    /// How much the tones rub against each other, after Plomp and Levelt with the numbers of Sethares. 0 is pure, and a chord of
    /// notes that fit stays below one with notes that don't.
    pub fn rough(&self) -> f64 {
        let tones = self.tones(0.05);
        let mut rough = 0.0;
        for (i, Tone(low, a)) in tones.iter().enumerate() {
            for Tone(high, b) in &tones[i + 1..] {
                let apart = 0.24 / (0.021 * low + 19.0) * (high - low);
                rough += a * b * ((-3.5 * apart).exp() - (-5.75 * apart).exp());
            }
        }
        rough / tones.iter().map(|tone| tone.1 * tone.1).sum::<f64>()
    }
}

/// How far a tone is from the next note of a piano, in hundredths of a semitone.
pub fn off(hertz: f64) -> f64 {
    let steps = 12.0 * (hertz / 440.0).log2();
    100.0 * (steps - steps.round())
}

/// The Fourier transform, in place. The length is a power of two.
fn transform(real: &mut [f64], other: &mut [f64]) {
    let size = real.len();
    let mut back = 0;
    for i in 1..size {
        let mut bit = size >> 1;
        while back & bit != 0 {
            back ^= bit;
            bit >>= 1;
        }
        back |= bit;
        if i < back {
            real.swap(i, back);
            other.swap(i, back);
        }
    }
    let mut length = 2;
    while length <= size {
        for k in 0..length / 2 {
            let (sin, cos) = (-2.0 * PI * k as f64 / length as f64).sin_cos();
            for a in (k..size).step_by(length) {
                let b = a + length / 2;
                let x = real[b] * cos - other[b] * sin;
                let y = real[b] * sin + other[b] * cos;
                (real[b], other[b]) = (real[a] - x, other[a] - y);
                (real[a], other[a]) = (real[a] + x, other[a] + y);
            }
        }
        length *= 2;
    }
}

/// How alike two sounds are, from 0 to 1, if both begin at the same moment: how strong each of 40 heights is in each fiftieth of
/// a second. Their loudness doesn't count.
pub fn alike(one: &Picture, two: &Picture) -> f64 {
    let product = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    product(&one.0, &two.0) / (product(&one.0, &one.0) * product(&two.0, &two.0)).sqrt()
}

/// When which heights sound.
pub struct Picture(Vec<f64>);

pub fn picture(sound: &Sound) -> Picture {
    let mut picture = Vec::new();
    // The shorter one of two is silent in the end.
    let mut from = 0.0;
    while from < sound.seconds() {
        let spectrum = Spectrum::new(sound, from, from + 0.04);
        for band in 0..40 {
            let [low, high] = [band, band + 1]
                .map(|n| 200.0 * 2f64.powf(f64::from(n) / 7.0) / spectrum.step)
                .map(|line| (line as usize).min(spectrum.lines.len()));
            let power: f64 = spectrum.lines[low..high]
                .iter()
                .map(|line| line * line)
                .sum();
            // An ear hears ten times the power as twice as loud.
            picture.push(power.powf(0.3));
        }
        from += 0.02;
    }
    Picture(picture)
}

/// The lowest height at the beginning and near the end of a sound: whether it goes up or down.
pub fn ends(sound: &Sound) -> [f64; 2] {
    let whole = sound.seconds();
    [
        Spectrum::new(sound, 0.0, 0.12),
        Spectrum::new(sound, whole * 0.45, whole),
    ]
    .map(|part| part.lowest())
}
