//! The letters of Doma's font: pixel by pixel where they are 12 pixels high or a whole number of times as large, and smooth
//! in every other size, as everywhere in Doma.
//!
//! Before the start, a computer may not calculate with fractions the fast way, so everything here is in whole numbers:
//! 65536 is one pixel.

use alloc::vec;
use alloc::vec::Vec;

const ONE: i64 = 1 << 16;

/// A font as `doma-splash` packs it.
pub struct Font {
    units: i64,
    letters: Vec<Letter>,
}

struct Letter {
    code: u32,
    /// In units of the font, and in pixels of the small size.
    units: i64,
    pixels: i32,
    rows: Vec<[i8; 3]>,
    outline: Vec<Part>,
}

/// In half units of the font, from the line upwards.
enum Part {
    Move([i64; 2]),
    Line([i64; 2]),
    Curve([i64; 2], [i64; 2]),
}

/// How much of each pixel of a text is covered, from 0 to 255.
pub struct Covered {
    pub width: i32,
    pub height: i32,
    /// The row that the letters stand on.
    pub line: i32,
    pub pixels: Vec<u8>,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (taken, rest) = self.0.split_first_chunk().expect("whole letters");
        self.0 = rest;
        *taken
    }

    fn short(&mut self) -> u16 {
        u16::from_le_bytes(self.take())
    }

    fn point(&mut self) -> [i64; 2] {
        [(); 2].map(|()| i64::from(self.short() as i16))
    }
}

/// The plain font and the bold one.
pub fn read(packed: &[u8]) -> [Font; 2] {
    let mut reader = Reader(packed);
    [(); 2].map(|()| {
        let units = i64::from(reader.short());
        let count = reader.short();
        let letters = (0..count).map(|_| letter(&mut reader)).collect();
        Font { units, letters }
    })
}

fn letter(reader: &mut Reader) -> Letter {
    let code = u32::from_le_bytes(reader.take());
    let units = i64::from(reader.short());
    let [pixels, rows] = reader.take();
    let rows = (0..rows)
        .map(|_| reader.take().map(|byte: u8| byte as i8))
        .collect();
    let end = usize::from(reader.short());
    let end = reader.0.len() - end;
    let mut outline = Vec::new();
    while reader.0.len() > end {
        outline.push(match reader.take() {
            [0] => Part::Move(reader.point()),
            [1] => Part::Line(reader.point()),
            _ => Part::Curve(reader.point(), reader.point()),
        });
    }
    Letter {
        code,
        units,
        pixels: pixels.into(),
        rows,
        outline,
    }
}

impl Font {
    fn letter(&self, letter: char) -> &Letter {
        let find = |code: u32| {
            self.letters
                .binary_search_by_key(&code, |letter| letter.code)
        };
        let found = find(letter.into()).or_else(|_| find('?'.into()));
        &self.letters[found.unwrap_or(0)]
    }

    /// Whether a letter can be drawn. Any other one becomes a question mark.
    pub fn has(&self, letter: char) -> bool {
        let code = letter.into();
        self.letters
            .binary_search_by_key(&code, |letter| letter.code)
            .is_ok()
    }

    /// Whether the letters are pixel by pixel at this size, and how large each of the pixels is then.
    fn whole(size: u32, hundredths: u32) -> Option<i32> {
        (size == 12 && hundredths.is_multiple_of(100)).then_some((hundredths / 100) as i32)
    }

    /// How long a text is, in pixels of the display.
    pub fn width(&self, text: &str, size: u32, hundredths: u32) -> i32 {
        let letters = text.chars().map(|letter| self.letter(letter));
        match Self::whole(size, hundredths) {
            Some(zoom) => letters.map(|letter| letter.pixels * zoom).sum(),
            None => {
                let units: i64 = letters.map(|letter| letter.units).sum();
                let across = units * ONE * i64::from(size * hundredths) / 100 / self.units;
                ((across + ONE - 1) / ONE) as i32
            }
        }
    }

    /// Draws a line of text. `size` is in pixels of the design.
    pub fn draw(&self, text: &str, size: u32, hundredths: u32) -> Covered {
        let high = (size * hundredths).div_ceil(100) as i32;
        // One column at the left, for letters that begin before their place.
        let mut covered = Covered {
            width: self.width(text, size, hundredths) + 3,
            height: high * 3 / 2,
            line: high * 11 / 10,
            pixels: Vec::new(),
        };
        let across = (covered.width * covered.height) as usize;
        if let Some(zoom) = Self::whole(size, hundredths) {
            covered.pixels = vec![0; across];
            let mut left = 1;
            for letter in text.chars().map(|letter| self.letter(letter)) {
                for [x, y, length] in letter.rows.iter().map(|row| row.map(i32::from)) {
                    let (x, y) = (left + x * zoom, covered.line + y * zoom);
                    covered.fill(x, y, length * zoom, zoom);
                }
                left += letter.pixels * zoom;
            }
            return covered;
        }
        let mut shape = Shape {
            width: covered.width as usize,
            height: covered.height as usize,
            change: vec![0; across + 2],
        };
        // Half units become parts of a pixel.
        let scale = |length: i64| length * ONE * i64::from(size * hundredths) / (200 * self.units);
        let (mut left, line) = (ONE, i64::from(covered.line) * ONE);
        for letter in text.chars().map(|letter| self.letter(letter)) {
            let place = |[x, y]: [i64; 2]| [left + scale(x), line - scale(y)];
            let (mut first, mut here) = ([0; 2], [0; 2]);
            for part in &letter.outline {
                match part {
                    Part::Move(to) => {
                        shape.edge(here, first);
                        (first, here) = (place(*to), place(*to));
                    }
                    Part::Line(to) => {
                        shape.edge(here, place(*to));
                        here = place(*to);
                    }
                    Part::Curve(over, to) => {
                        let (over, to) = (place(*over), place(*to));
                        const STEPS: i64 = 6;
                        let from = here;
                        for step in 1..=STEPS {
                            let rest = STEPS - step;
                            let on = [0, 1].map(|i| {
                                (from[i] * rest * rest
                                    + 2 * over[i] * rest * step
                                    + to[i] * step * step)
                                    / (STEPS * STEPS)
                            });
                            shape.edge(here, on);
                            here = on;
                        }
                    }
                }
            }
            shape.edge(here, first);
            left += scale(letter.units * 2);
        }
        covered.pixels = shape.covered();
        covered
    }
}

impl Covered {
    fn fill(&mut self, x: i32, y: i32, width: i32, height: i32) {
        for y in y.max(0)..(y + height).min(self.height) {
            for x in x.max(0)..(x + width).min(self.width) {
                self.pixels[(y * self.width + x) as usize] = 255;
            }
        }
    }
}

/// Collects how much each edge changes what is covered to its right. (The idea is from `font-rs`.)
struct Shape {
    width: usize,
    height: usize,
    change: Vec<i64>,
}

impl Shape {
    fn edge(&mut self, from: [i64; 2], to: [i64; 2]) {
        if from[1] == to[1] {
            return;
        }
        let (sign, from, to) = if from[1] < to[1] {
            (1, from, to)
        } else {
            (-1, to, from)
        };
        let across = |y: i64| from[0] + (to[0] - from[0]) * (y - from[1]) / (to[1] - from[1]);
        let last = ((to[1] + ONE - 1) / ONE).min(self.height as i64);
        for row in (from[1] / ONE).max(0)..last {
            let (top, bottom) = (from[1].max(row * ONE), to[1].min((row + 1) * ONE));
            let (one, other) = (across(top), across(bottom));
            self.row(
                row as usize,
                one.min(other),
                one.max(other),
                (bottom - top) * sign,
            );
        }
    }

    /// One edge in one row of pixels, from the left to the right. `much` is how high it is there, and below zero if it goes up.
    fn row(&mut self, row: usize, left: i64, right: i64, much: i64) {
        let most = (self.width as i64 - 1) * ONE - 1;
        let (left, right) = (left.clamp(0, most), right.clamp(0, most));
        let (first, last) = (left / ONE, right / ONE);
        let place = row * self.width;
        let mut before = 0;
        for column in first..=last {
            let (start, end) = (left.max(column * ONE), (column + 1) * ONE);
            let up_to = right.min(end);
            // What lies left of this pixel covers all of it, and what is in it the part to its right.
            let (earlier, here) = match right - left {
                0 => (0, much),
                wide => (much * (start - left) / wide, much * (up_to - start) / wide),
            };
            let covered = earlier + here * (2 * end - start - up_to) / (2 * ONE);
            self.change[place + column as usize] += covered - before;
            before = covered;
        }
        self.change[place + last as usize + 1] += much - before;
    }

    fn covered(&self) -> Vec<u8> {
        let mut covered = Vec::with_capacity(self.width * self.height);
        let mut sum = 0;
        for change in &self.change[..self.width * self.height] {
            sum += change;
            covered.push((sum.abs().min(ONE) * 255 / ONE) as u8);
        }
        covered
    }
}
