//! A round clock with two hands, pixel by pixel as the pie of Storage, so that it is as sharp as everything around it.

use doma_toolkit::{Color, Control, DrawCx, Kit, Paint, Rect, View};
use jiff::civil::Time;
use std::f64::consts::TAU;

/// A clock, `size` wide and high. Without a time, it has no hands.
pub fn dial(time: Option<Time>, size: f32) -> View {
    let at = time.map(|time| (time.hour(), time.minute()));
    let name = at.map(|(hour, minute)| format!("{hour:02}:{minute:02}"));
    View::of("settings.time.dial", Kit::Image, Dial { at })
        .name(name.unwrap_or_default())
        .size(size, size)
        .rigid()
}

#[derive(Debug, PartialEq)]
struct Dial {
    at: Option<(i8, i8)>,
}

/// How long a hand is, as a part of the radius, and half of its width at the middle and at its end, in logical pixels.
const HOUR: (f64, f64, f64) = (0.52, 2.6, 1.0);
const MINUTE: (f64, f64, f64) = (0.78, 1.9, 0.6);
/// How far the hands reach beyond the middle.
const TAIL: f64 = 0.14;
/// Where the marks of the hours are, and how large those of 12, 3, 6 and 9 and the others are.
const MARKS: f64 = 0.86;
const MARK_SIZES: [f32; 2] = [4.0, 2.0];

/// A hand that points this far around, from 0 to 1.
struct Hand {
    across: f64,
    down: f64,
    long: f64,
    wide: (f64, f64),
    tail: f64,
}

impl Hand {
    fn new(turn: f64, (long, middle, end): (f64, f64, f64), radius: f64, scale: f64) -> Hand {
        let (across, down) = (turn * TAU).sin_cos();
        Hand {
            across,
            down: -down,
            long: long * radius,
            wide: (middle * scale, end * scale),
            tail: TAIL * radius,
        }
    }

    /// Whether it covers this place, counted from the middle of the clock.
    fn covers(&self, x: f64, y: f64) -> bool {
        let along = x * self.across + y * self.down;
        let beside = (x * self.down - y * self.across).abs();
        let part = (along / self.long).clamp(0.0, 1.0);
        let wide = self.wide.0 + (self.wide.1 - self.wide.0) * part;
        (-self.tail..=self.long).contains(&along) && beside <= wide
    }
}

impl Control for Dial {
    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let side = rect.width.min(rect.height);
        let (radius, scale) = (f64::from(side) / 2.0, f64::from(cx.scale()));
        let line = f64::from(cx.px(1.0));
        let color = |paint| cx.look.color(paint);
        let hand = color(Paint::Select);
        let hands = self.at.map(|(hour, minute)| {
            let minutes = f64::from(minute) / 60.0;
            let hours = (f64::from(hour % 12) + minutes) / 12.0;
            [
                Hand::new(hours, HOUR, radius, scale),
                Hand::new(minutes, MINUTE, radius, scale),
            ]
        });
        // Sunken, as every field: dark towards the light, light away from it.
        let edges = [
            (color(Paint::Shadow), color(Paint::Light)),
            (color(Paint::Dark), color(Paint::Face)),
        ];
        let ground = color(Paint::Doc);
        let at = |x: i32, y: i32| -> Option<Color> {
            let (x, y) = (f64::from(x) + 0.5 - radius, f64::from(y) + 0.5 - radius);
            let inside = radius - x.hypot(y);
            if inside < 0.0 {
                return None;
            }
            if let Some((above, below)) = edges.get((inside / line) as usize) {
                return Some(if x + y < 0.0 { *above } else { *below });
            }
            let covered = hands.iter().flatten().any(|hand| hand.covers(x, y));
            Some(if covered { hand } else { ground })
        };
        let mut runs: Vec<(Rect, Color)> = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let Some(color) = at(x, y) else { continue };
                let (left, top) = (rect.x + x, rect.y + y);
                match runs.last_mut() {
                    Some((run, last)) if *last == color && run.y == top && run.right() == left => {
                        run.width += 1;
                    }
                    _ => runs.push((Rect::new(left, top, 1, 1), color)),
                }
            }
        }
        let marks = [color(Paint::Ink), color(Paint::Shadow)];
        for (run, color) in runs {
            cx.fill(run, color);
        }
        for hour in 0..12 {
            let kind = usize::from(hour % 3 != 0);
            let size = cx.px(MARK_SIZES[kind]);
            let (across, down) = (f64::from(hour) / 12.0 * TAU).sin_cos();
            let from = |by: f64| (radius + by * MARKS * radius - f64::from(size) / 2.0).round();
            let place = Rect::new(
                rect.x + from(across) as i32,
                rect.y + from(-down) as i32,
                size,
                size,
            );
            cx.fill(place, marks[kind]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hands_point_to_the_time() {
        // A quarter past three, or a quarter of the way around: to the right.
        let hand = Hand::new(0.25, MINUTE, 50.0, 1.0);
        assert!(hand.covers(30.0, 0.0) && hand.covers(-5.0, 0.0));
        assert!(!hand.covers(45.0, 0.0) && !hand.covers(-20.0, 0.0));
        assert!(!hand.covers(0.0, 30.0) && !hand.covers(30.0, 5.0));
        let hand = Hand::new(0.5, HOUR, 50.0, 1.0);
        assert!(hand.covers(0.0, 20.0) && !hand.covers(0.0, -20.0));
    }
}
