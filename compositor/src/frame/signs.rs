//! The signs on the buttons of a title, pixel by pixel as the design has them, so that they are sharp at any scale.

use doma_look::Color;
use doma_toolkit::{Op, Rect};

/// Where it is on its button, and one string for each row.
pub(super) struct Sign(i32, i32, &'static [&'static str]);

pub(super) const MINIMIZE: Sign = Sign(4, 9, &["######", "######"]);

pub(super) const MAXIMIZE: Sign = Sign(
    3,
    2,
    &[
        "#########",
        "#########",
        "#.......#",
        "#.......#",
        "#.......#",
        "#.......#",
        "#.......#",
        "#.......#",
        "#########",
    ],
);

pub(super) const RESTORE: Sign = Sign(
    3,
    2,
    &[
        "..######",
        "..######",
        "..#....#",
        "######.#",
        "######.#",
        "#....###",
        "#....#..",
        "#....#..",
        "######..",
    ],
);

pub(super) const CLOSE: Sign = Sign(
    4,
    3,
    &[
        "##....##", ".##..##.", "..####..", "...##...", "..####..", ".##..##.", "##....##",
    ],
);

impl Sign {
    /// Draws it on a button whose corner is at `(x, y)`, in pixels of the screen. Between whole scales, its lines end on whole
    /// pixels, too.
    pub fn draw(&self, (x, y): (i32, i32), scale: f32, color: Color, ops: &mut Vec<Op>) {
        let edge = |logical: i32| (logical as f32 * scale).round() as i32;
        for (row, line) in self.2.iter().enumerate() {
            let row = self.1 + row as i32;
            let (top, bottom) = (y + edge(row), y + edge(row + 1));
            let mut from = None;
            for (column, letter) in line.chars().chain(['.']).enumerate() {
                let column = self.0 + column as i32;
                match (letter, from) {
                    ('#', None) => from = Some(column),
                    ('#', Some(_)) | (_, None) => {}
                    (_, Some(start)) => {
                        from = None;
                        ops.push(Op::Fill {
                            rect: Rect::from_edges(x + edge(start), top, x + edge(column), bottom),
                            color,
                        });
                    }
                }
            }
        }
    }
}
