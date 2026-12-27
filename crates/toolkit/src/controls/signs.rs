//! Small signs, pixel by pixel, as the design draws them. [`DrawCx::pixels`](crate::DrawCx::pixels) says what the letters
//! mean, and [`size`] how large one is. What is slanted or round in them gets smooth edges at any scale but 100%.
//!
//! ```
//! use doma_toolkit::signs;
//! assert_eq!(signs::size(signs::DOWN), (7.0, 4.0));
//! ```

use std::sync::Arc;

use doma_look::Color;
use vello_cpu::kurbo::{BezPath, Circle, Shape};

use crate::{Op, Point, Rect};

/// A row for each line of pixels.
pub type Sign = &'static [&'static str];

/// The triangles of scroll bars and drop-downs.
pub const UP: Sign = &["...c", "..ccc", ".ccccc", "ccccccc"];
pub const DOWN: Sign = &["ccccccc", ".ccccc", "..ccc", "...c"];
/// Beside a tool that opens a menu.
pub const DROP: Sign = &["ccccc", ".ccc", "..c"];
/// Opens a menu beside it.
pub const RIGHT: Sign = &["c", "cc", "ccc", "cccc", "ccc", "cc", "c"];
pub const LEFT: Sign = &["...c", "..cc", ".ccc", "cccc", ".ccc", "..cc", "...c"];
pub const TICK: Sign = &[
    "......c", ".....cc", "c...ccc", "cc.ccc", "ccccc", ".ccc", "..c",
];
/// The one of several that is chosen, in a menu.
pub const DOT: Sign = &[".cccc", "cccccc", "cccccc", "cccccc", "cccccc", ".cccc"];
/// Sorted by this column, and the other way round.
pub const SORT_UP: Sign = &[
    "...gw", "..g.w", "..g..w", ".g...w", ".g....w", "g.....w", "wwwwwwww",
];
pub const SORT_DOWN: Sign = &[
    "gggggggw", "g.....w", ".g....w", ".g...w", "..g..w", "..g.w", "...gw",
];
/// The boxes of a tree.
pub const PLUS: Sign = &[
    "ggggggggg",
    "gwwwwwwwg",
    "gwww#wwwg",
    "gwww#wwwg",
    "gw#####wg",
    "gwww#wwwg",
    "gwww#wwwg",
    "gwwwwwwwg",
    "ggggggggg",
];
pub const MINUS: Sign = &[
    "ggggggggg",
    "gwwwwwwwg",
    "gwwwwwwwg",
    "gwwwwwwwg",
    "gw#####wg",
    "gwwwwwwwg",
    "gwwwwwwwg",
    "gwwwwwwwg",
    "ggggggggg",
];
/// The corner that resizes the window.
pub const CORNER: Sign = &[
    "............w",
    "...........wg",
    "..........wgg",
    ".........wgg.",
    "........wgg.w",
    ".......wgg.wg",
    "......wgg.wgg",
    ".....wgg.wgg.",
    "....wgg.wgg.w",
    "...wgg.wgg.wg",
    "..wgg.wgg.wgg",
    ".wgg.wgg.wgg.",
    ".............",
];
/// Hangs on the pointer while something is dragged: it will also stay where it was.
pub const COPIES: Sign = &[
    "#########",
    "#wwwwwww#",
    "#www#www#",
    "#www#www#",
    "#w#####w#",
    "#www#www#",
    "#www#www#",
    "#wwwwwww#",
    "#########",
];
/// It can't be dropped here.
pub const REFUSED: Sign = &[
    "...#####...",
    ".##wwwww##.",
    ".#wwwww###.",
    "#wwwww###w#",
    "#wwww###ww#",
    "#www###www#",
    "#ww###wwww#",
    "#w###wwwww#",
    ".###wwwww#.",
    ".##wwwww##.",
    "...#####...",
];
/// The version you are at, in History.
pub const HERE: Sign = &["n", "nn", "nnn", "nnnn", "nnn", "nn", "n"];
/// A round choice.
pub const ROUND: Sign = &[
    "....gggg",
    "..ggddddgg",
    ".gddwwwwddw",
    ".gdwwwwwwfw",
    "gdwwwwwwwwfw",
    "gdwwwwwwwwfw",
    "gdwwwwwwwwfw",
    "gdwwwwwwwwfw",
    ".gdwwwwwwfw",
    ".gffwwwwffw",
    "..wwffffww",
    "....wwww",
];
/// What is white in it, for while it is pressed.
pub const ROUND_INSIDE: Sign = &[
    "",
    "",
    "....cccc",
    "...cccccc",
    "..cccccccc",
    "..cccccccc",
    "..cccccccc",
    "..cccccccc",
    "...cccccc",
    "....cccc",
];
/// The point in the middle of the chosen one.
pub const POINT: Sign = &[".cc.", "cccc", "cccc", ".cc."];

/// How wide and high a sign is, in logical pixels.
pub fn size(sign: Sign) -> (f32, f32) {
    let wide = sign.iter().map(|row| row.len()).max().unwrap_or(0);
    (wide as f32, sign.len() as f32)
}

/// The outline of a sign whose edges are slanted or round. Between whole pixels, its steps would be uneven: one pixel here
/// and two there. `None` is a sign that is drawn as its rows say.
pub(crate) fn outline(sign: &[&str], at: Point, scale: f32) -> Option<BezPath> {
    let whole = |length: f32| f64::from((length * scale).round() as i32);
    // The long side of a triangle is a line of whole pixels with one in the middle. The others are at 45 degrees.
    let side = |length: f32| f64::from((length * scale) as i32 | 1);
    let across = |long: f64, from: f64, to: f64| vec![(0.0, from), (long, from), (long / 2.0, to)];
    let down = |long: f64, from: f64, to: f64| vec![(from, 0.0), (from, long), (to, long / 2.0)];
    let (long, short) = (side(7.0), whole(4.0));
    let corners = match sign {
        _ if sign == DOWN => across(long, 0.0, long / 2.0),
        _ if sign == UP => across(long, short, short - long / 2.0),
        _ if sign == DROP => across(side(5.0), 0.0, side(5.0) / 2.0),
        _ if sign == RIGHT || sign == HERE => down(long, 0.0, long / 2.0),
        _ if sign == LEFT => down(long, short, short - long / 2.0),
        _ if sign == TICK => {
            let (left, right, thick) = (whole(2.5), whole(4.5), whole(3.0));
            vec![
                (0.0, right - left),
                (left, right),
                (left + right, 0.0),
                (left + right, thick),
                (left, right + thick),
                (0.0, right - left + thick),
            ]
        }
        _ if sign == DOT || sign == POINT => {
            let half = whole(sign.len() as f32) / 2.0;
            let middle = (f64::from(at.x) + half, f64::from(at.y) + half);
            return Some(Circle::new(middle, half).to_path(0.05));
        }
        _ => return None,
    };
    Some(shape(at, &corners))
}

/// A shape with these corners, counted from a place.
fn shape(at: Point, corners: &[(f64, f64)]) -> BezPath {
    let mut path = BezPath::new();
    for (number, (x, y)) in corners.iter().enumerate() {
        let corner = (f64::from(at.x) + x, f64::from(at.y) + y);
        match number {
            0 => path.move_to(corner),
            _ => path.line_to(corner),
        }
    }
    path.close_path();
    path
}

/// What is on the buttons of a title. Its straight lines are whole pixels at any scale, and only the x is smooth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleSign {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl TitleSign {
    /// Draws it on a button. All but [`Minimize`](TitleSign::Minimize) stand in the middle, where the one pixel that is left
    /// over is to the right and below. While the button is pressed, that pixel is on the other side: the sign goes down with
    /// the button and is still in the middle.
    pub fn draw(self, button: Rect, scale: f32, pressed: bool, color: Color, ops: &mut Vec<Op>) {
        // The thin lines, and the thick one that stands for a title.
        let line = (scale as i32).max(1);
        let bar = ((2.0 * scale) as i32).max(1);
        let place = middle(
            button,
            odd(9.0, scale, button.width),
            odd(9.0, scale, button.height),
            pressed,
        );
        let lines = match self {
            // Left of the middle and low, on purpose: Windows 2000 has it there, and the owner wants it so.
            TitleSign::Minimize => {
                let down = i32::from(pressed);
                let across = |at: f32| button.x + down + (at * scale).round() as i32;
                let top = button.y + down + (9.0 * scale).floor() as i32;
                vec![Rect::from_edges(across(4.0), top, across(10.0), top + bar)]
            }
            TitleSign::Maximize => window(place, line, bar).to_vec(),
            TitleSign::Restore => {
                let (width, height) = (place.width - bar, place.height - bar - line);
                let front = Rect::new(place.x, place.bottom() - height, width, height);
                let behind = Rect::new(place.right() - width, place.y, width, height);
                let (right, below) = (behind.right(), behind.bottom());
                let mut lines = window(front, line, bar).to_vec();
                // Only what shows of the other one.
                lines.extend([
                    Rect::new(behind.x, behind.y, width, bar),
                    Rect::from_edges(behind.x, behind.y + bar, behind.x + line, front.y),
                    Rect::from_edges(right - line, behind.y + bar, right, below),
                    Rect::from_edges(front.right(), below - line, right - line, below),
                ]);
                lines
            }
            TitleSign::Close => {
                let height = odd(7.0, scale, button.height);
                // At 45 degrees, a stroke is less thick than it is wide in a row: between the thin and the thick line.
                let thick = bar + (button.width - height - bar + 1) % 2;
                return cross(button, (height, thick), scale, pressed, color, ops);
            }
        };
        ops.extend(lines.into_iter().map(|rect| Op::Fill { rect, color }));
    }
}

/// The lines of a window: above, on the left, on the right and below. None lies on another.
fn window(at: Rect, line: i32, bar: i32) -> [Rect; 4] {
    let inside = at.inset_by(line, bar, line, line);
    [
        Rect::new(at.x, at.y, at.width, bar),
        Rect::from_edges(at.x, inside.y, inside.x, at.bottom()),
        Rect::from_edges(inside.right(), inside.y, at.right(), at.bottom()),
        Rect::from_edges(inside.x, inside.bottom(), inside.right(), at.bottom()),
    ]
}

/// The largest whole length that isn't above this one, and with which one pixel is left over in the middle of `room`.
fn odd(length: f32, scale: f32, room: i32) -> i32 {
    let whole = (length * scale).floor() as i32;
    whole - i32::from((room - whole) % 2 == 0)
}

/// The place for something of this size in the middle. One pixel that is left over is to the right and below, or on the other
/// side while the button is pressed.
fn middle(room: Rect, width: i32, height: i32, pressed: bool) -> Rect {
    let half = |free: i32| (free + i32::from(pressed)).div_euclid(2);
    Rect::new(
        room.x + half(room.width - width),
        room.y + half(room.height - height),
        width,
        height,
    )
}

/// An x at a place: two strokes at 45 degrees, `thick` wide in each row, which end flat above and below. Their edges are
/// smooth. Only at 100% it is drawn pixel by pixel, because it is too small there to be both smooth and sharp.
pub(crate) fn cross(
    room: Rect,
    (height, thick): (i32, i32),
    scale: f32,
    pressed: bool,
    color: Color,
    ops: &mut Vec<Op>,
) {
    if scale == 1.0 {
        let place = middle(room, height + thick - 1, height, pressed);
        for row in 0..height {
            for x in [row, height - 1 - row] {
                let rect = Rect::new(place.x + x, place.y + row, thick, 1);
                ops.push(Op::Fill { rect, color });
            }
        }
        return;
    }
    // Each row is the one above it, moved by one pixel. So the strokes look the same all along.
    let place = middle(room, height + thick, height, pressed);
    let (width, height, thick) = (f64::from(place.width), f64::from(height), f64::from(thick));
    let deep = (height - thick) / 2.0;
    let corners = [
        (0.0, 0.0),
        (thick, 0.0),
        (width / 2.0, deep),
        (height, 0.0),
        (width, 0.0),
        (width - height / 2.0, height / 2.0),
        (width, height),
        (height, height),
        (width / 2.0, height - deep),
        (thick, height),
        (0.0, height),
        (height / 2.0, height / 2.0),
    ];
    ops.push(Op::Path {
        path: Arc::new(shape(place.origin(), &corners)),
        line: None,
        color,
        bounds: place,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Canvas, Drawn, Painter, Region, Size};

    const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
    const BLACK: Color = Color::new(0, 0, 0, 255);

    /// How dark each pixel is, row by row.
    fn paint(size: Size, ops: Vec<Op>) -> Vec<Vec<u8>> {
        let mut pixels = vec![0; (size.width * size.height * 4) as usize];
        let clip = Rect::from_size(size);
        let mut canvas = Canvas {
            pixels: &mut pixels,
            size,
        };
        let list = [Drawn { key: 0, clip, ops }];
        Painter::new().paint(&list, &Region::of(clip), &mut canvas, false);
        pixels
            .chunks(4 * size.width as usize)
            .map(|row| row.iter().skip(3).step_by(4).copied().collect())
            .collect()
    }

    /// A sign on a button with nothing else on it.
    fn on_button(sign: TitleSign, scale: f32, pressed: bool) -> Vec<Vec<u8>> {
        // Doma's title buttons are 16 x 14. At 125%, they are 20 x 17.
        let size = Size::new((16.0 * scale) as i32, (14.0 * scale) as i32);
        let mut ops = Vec::new();
        sign.draw(Rect::from_size(size), scale, pressed, BLACK, &mut ops);
        paint(size, ops)
    }

    /// How many pixels are free on the left, on the right, above and below.
    fn free(rows: &[Vec<u8>]) -> [usize; 4] {
        let used = |row: &Vec<u8>| row.iter().any(|dark| *dark > 0);
        let left = |row: &Vec<u8>| row.iter().position(|dark| *dark > 0);
        let right = |row: &Vec<u8>| row.iter().rev().position(|dark| *dark > 0);
        [
            rows.iter().filter_map(left).min().unwrap(),
            rows.iter().filter_map(right).min().unwrap(),
            rows.iter().position(used).unwrap(),
            rows.iter().rev().position(used).unwrap(),
        ]
    }

    #[test]
    fn signs_stand_in_the_middle_of_their_buttons() {
        for scale in SCALES {
            for sign in [TitleSign::Maximize, TitleSign::Restore, TitleSign::Close] {
                let rest = free(&on_button(sign, scale, false));
                let pressed = free(&on_button(sign, scale, true));
                for [left, right, top, bottom] in [rest, pressed] {
                    let even = left.abs_diff(right) <= 1 && top.abs_diff(bottom) <= 1;
                    assert!(even, "{sign:?} at {scale}: {rest:?}, pressed {pressed:?}");
                }
                assert_eq!(pressed[2], rest[2] + 1, "{sign:?} at {scale} goes down");
            }
        }
    }

    /// It has 4 pixels before it and 6 behind it. That is no mistake: Windows 2000 has it there too, and the owner decided
    /// that it stays.
    #[test]
    fn minimize_stays_left_of_the_middle_and_low() {
        for scale in SCALES {
            let rows = on_button(TitleSign::Minimize, scale, false);
            let [left, right, top, bottom] = free(&rows).map(|free| free as f32);
            assert_eq!(left, (4.0 * scale).round(), "{scale}");
            assert_eq!(right, (6.0 * scale).floor(), "{scale}");
            assert!(top > 2.0 * bottom, "{scale}: {top} above, {bottom} below");
            // As thick as the upper line of a window.
            let thick = |rows: &[Vec<u8>], x: usize| {
                let dark = rows.iter().map(|row| row[x] > 0);
                dark.skip_while(|dark| !dark)
                    .take_while(|dark| *dark)
                    .count()
            };
            let window = on_button(TitleSign::Maximize, scale, false);
            let middle = rows[0].len() / 2;
            assert_eq!(thick(&rows, middle), thick(&window, middle), "{scale}");
            if scale == 1.0 {
                assert_eq!([left, right, top, bottom], [4.0, 6.0, 9.0, 3.0]);
            }
        }
    }

    #[test]
    fn the_x_is_even() {
        let mirrored = |rows: &[Vec<u8>]| -> Vec<Vec<u8>> {
            let turn = |row: &Vec<u8>| row.iter().rev().copied().collect();
            rows.iter().map(turn).collect()
        };
        for scale in SCALES {
            let small = |scale: f32| {
                let size = Size::new((16.0 * scale) as i32, (14.0 * scale) as i32);
                let (room, mut ops) = (Rect::from_size(size), Vec::new());
                let lines = ((6.0 * scale).round() as i32, scale.ceil() as i32);
                cross(room, lines, scale, false, BLACK, &mut ops);
                paint(size, ops)
            };
            for rows in [on_button(TitleSign::Close, scale, false), small(scale)] {
                let [left, right, top, bottom] = free(&rows);
                let rows: Vec<Vec<u8>> = rows[top..rows.len() - bottom]
                    .iter()
                    .map(|row| row[left..row.len() - right].to_vec())
                    .collect();
                let same = |other: &[Vec<u8>]| {
                    let pairs = rows.iter().flatten().zip(other.iter().flatten());
                    pairs
                        .into_iter()
                        .all(|(one, other)| one.abs_diff(*other) <= 3)
                };
                assert!(same(&mirrored(&rows)), "{scale}: left and right");
                let turned: Vec<Vec<u8>> = rows.iter().rev().cloned().collect();
                assert!(same(&turned), "{scale}: above and below");
                // Each row of a stroke is the one above it, one pixel further, until the strokes meet.
                let half = |row: &Vec<u8>| -> u32 {
                    row[..row.len() / 2].iter().copied().map(u32::from).sum()
                };
                let apart = (rows.len() - scale.ceil() as usize * 2) / 2;
                let ink: Vec<u32> = rows[..apart].iter().map(half).collect();
                let even = ink.iter().all(|row| row.abs_diff(ink[0]) <= 6);
                assert!(even, "{scale}: {ink:?}");
            }
        }
    }

    /// Between whole pixels, a triangle that is stretched has steps of one and of two pixels.
    #[test]
    fn slanted_signs_have_even_edges_at_every_scale() {
        for scale in &SCALES[1..] {
            let ink = |sign: Sign| -> Vec<u32> {
                let path = outline(sign, Point::new(2, 2), *scale).expect("a smooth sign");
                let op = Op::Path {
                    path: Arc::new(path),
                    line: None,
                    color: BLACK,
                    bounds: Rect::new(0, 0, 20, 20),
                };
                let rows = paint(Size::new(20, 20), vec![op]);
                let ink = rows
                    .iter()
                    .map(|row| row.iter().copied().map(u32::from).sum());
                ink.filter(|ink| *ink > 0).collect()
            };
            for sign in [DOWN, DROP] {
                let rows = ink(sign);
                let steps = rows.windows(2).map(|two| two[0] - two[1]);
                let steps: Vec<u32> = steps.take(rows.len() - 2).collect();
                let even = steps.iter().all(|step| step.abs_diff(2 * 255) <= 6);
                assert!(even, "{scale}: {steps:?}");
            }
            for sign in [RIGHT, DOT, POINT] {
                let rows = ink(sign);
                let pairs = rows.iter().zip(rows.iter().rev());
                let even = pairs
                    .into_iter()
                    .all(|(one, other)| one.abs_diff(*other) <= 6);
                assert!(even, "{scale}: {rows:?}");
            }
        }
        assert!(outline(PLUS, Point::default(), 1.5).is_none());
    }
}
