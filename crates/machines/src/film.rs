//! What somebody sees from switching a computer on to switching it off, as a film: every picture that is different from the
//! one before, with its time.

use crate::machine::Machine;
use crate::picture::{Color, Picture};
use crate::run::{log, machine};
use std::fmt::Write;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// How large the pictures are that a film keeps. The whole ones would fill the memory.
const SMALL: (usize, usize) = (480, 270);

pub struct Frame {
    /// Seconds since the film began.
    pub at: f64,
    /// Smaller than the display.
    pub small: Picture,
    /// How much of the display is black, from 0 to 1.
    pub black: f64,
    /// The size of the display.
    pub size: (usize, usize),
}

pub struct Film {
    begin: Instant,
    pub frames: Vec<Frame>,
    last: Option<Picture>,
    /// When something changed last.
    changed: Instant,
    /// How often it looked.
    pub looks: usize,
}

impl Film {
    /// Begins now, with the machine that everything happens on.
    pub fn begin() -> Film {
        Film {
            begin: Instant::now(),
            frames: Vec::new(),
            last: None,
            changed: Instant::now(),
            looks: 0,
        }
    }

    /// The last picture as large as the display.
    pub fn shows(&self) -> &Picture {
        self.last.as_ref().expect("the film has no picture yet")
    }

    pub fn now(&self) -> f64 {
        self.begin.elapsed().as_secs_f64()
    }

    /// Looks once. Returns whether there is still a display.
    pub fn look(&mut self) -> bool {
        self.look_at(&machine())
    }

    fn look_at(&mut self, machine: &Machine) -> bool {
        let at = self.now();
        let Some(picture) = machine.try_pixels() else {
            return false;
        };
        self.looks += 1;
        if self.last.as_ref() != Some(&picture) {
            self.changed = Instant::now();
            self.frames.push(Frame {
                at,
                small: picture.smaller(SMALL),
                black: picture.share(|color| color.iter().all(|part| *part < 8)),
                size: (picture.width, picture.height),
            });
            self.last = Some(picture);
        }
        true
    }

    /// Goes on until something is the case, which the whole picture says. Panics if that takes too long.
    pub fn until(&mut self, patience: Duration, problem: &str, done: impl Fn(&Picture) -> bool) {
        let begin = Instant::now();
        loop {
            assert!(self.look(), "{problem}: the machine is off");
            if self.last.as_ref().is_some_and(&done) {
                return;
            }
            assert!(
                begin.elapsed() < patience,
                "{problem}, for {} seconds",
                patience.as_secs()
            );
            sleep(Duration::from_millis(10));
        }
    }

    /// Goes on until nothing has changed for a while, or until the patience is over.
    pub fn until_quiet(&mut self, quiet: Duration, patience: Duration) {
        let begin = Instant::now();
        self.changed = begin;
        while self.look() && self.changed.elapsed() < quiet && begin.elapsed() < patience {
            sleep(Duration::from_millis(10));
        }
    }

    /// Goes on until the machine is off.
    pub fn until_off(&mut self, patience: Duration) {
        let begin = Instant::now();
        while self.look() {
            assert!(
                begin.elapsed() < patience,
                "it is still on after {} seconds",
                patience.as_secs()
            );
            sleep(Duration::from_millis(10));
        }
    }

    /// Writes down when what showed, and keeps the pictures as `NAME-SECONDS.png`.
    pub fn save(&self, name: &str) {
        let mut said = String::new();
        for (number, frame) in self.frames.iter().enumerate() {
            let until = self
                .frames
                .get(number + 1)
                .map_or(self.now(), |next| next.at);
            _ = write!(
                said,
                "\n  {:7.2} for {:5.2} s, {:3.0}% black, {}x{}",
                frame.at,
                until - frame.at,
                frame.black * 100.0,
                frame.size.0,
                frame.size.1
            );
            machine().save(&frame.small, &format!("{name}-{:07.2}", frame.at));
        }
        log(&format!("{name}, looked {} times:{said}", self.looks));
    }

    /// From when to when it was black, after a moment of the film.
    pub fn dark(&self, after: f64) -> Vec<(f64, f64)> {
        let mut dark = Vec::new();
        for (number, frame) in self.frames.iter().enumerate() {
            let until = self
                .frames
                .get(number + 1)
                .map_or(self.now(), |next| next.at);
            if frame.black > 0.5 && until > after {
                dark.push((frame.at.max(after), until));
            }
        }
        dark
    }
}

impl Picture {
    /// Every so many pixels in both directions, so that nothing is mixed.
    pub fn smaller(&self, (width, height): (usize, usize)) -> Picture {
        if self.width <= width || self.height <= height {
            return self.clone();
        }
        let bytes = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| self.at(x * self.width / width, y * self.height / height))
            .collect();
        Picture {
            width,
            height,
            bytes,
        }
    }

    /// How much of it is like that, from 0 to 1.
    pub fn share(&self, like: impl Fn(Color) -> bool) -> f64 {
        let found = self.pixels().filter(|color| like(*color)).count();
        found as f64 / (self.width * self.height).max(1) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_picture_has_the_same_colors_in_the_same_places() {
        let (white, black) = ([255; 3], [0; 3]);
        let half: Vec<u8> = (0..40 * 20)
            .flat_map(|pixel| if pixel % 40 < 20 { white } else { black })
            .collect();
        let picture = Picture {
            width: 40,
            height: 20,
            bytes: half,
        };
        let small = picture.smaller((4, 2));
        assert_eq!(small.bytes, [white, white, black, black].repeat(2).concat());
        assert_eq!(small.share(|color| color == black), 0.5);
    }
}
