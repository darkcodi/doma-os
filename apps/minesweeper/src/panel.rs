//! What is above the board: two counters, and the face between them.

use crate::board::drawing;
use doma_toolkit::*;

/// Three digits of seven lines each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Counter(pub i32);

/// Which lines of a digit are lit: above, upper right, lower right, below, lower left, upper left, middle.
fn lines(sign: char) -> [bool; 7] {
    let lit = match sign {
        '0' => 0b1111110,
        '1' => 0b0110000,
        '2' => 0b1101101,
        '3' => 0b1111001,
        '4' => 0b0110011,
        '5' => 0b1011011,
        '6' => 0b1011111,
        '7' => 0b1110000,
        '8' => 0b1111111,
        '9' => 0b1111011,
        '-' => 0b0000001,
        _ => 0,
    };
    std::array::from_fn(|at| lit >> (6 - at) & 1 == 1)
}

impl Counter {
    /// What it can show: from -99 to 999.
    fn signs(self) -> String {
        match self.0 {
            below @ ..0 => format!("-{:02}", (-below).min(99)),
            number => format!("{:03}", number.min(999)),
        }
    }
}

/// A line of a digit, made of rows of whole pixels: each is a pixel shorter at both ends than the one further out. `out` is the
/// way from the outer row to the inner one, and none for the line in the middle, which is thickest there.
fn line(from: Point, long: i32, thick: i32, across: bool, out: i32, mut fill: impl FnMut(Rect)) {
    for row in 0..thick {
        let shorter = match out {
            0 => (thick / 2 - row).abs(),
            _ => row,
        };
        let beside = match out {
            ..0 => -row,
            _ => row,
        };
        let long = long - 2 * shorter;
        fill(match across {
            true => Rect::new(from.x + shorter, from.y + beside, long, 1),
            false => Rect::new(from.x + beside, from.y + shorter, 1, long),
        });
    }
}

impl Control for Counter {
    fn draw(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.minesweeper;
        // Rounded down, because what is dark in a digit must not close.
        let whole = |logical: f32| ((logical * cx.scale()) as i32).max(1);
        let (thick, gap) = (whole(sizes.line), whole(1.0));
        let place = cx.inner();
        let wide = place.width / 3;
        let colors = [Paint::MinesUnlit, Paint::MinesLit].map(|paint| cx.look.color(paint));
        for (at, sign) in self.signs().chars().enumerate() {
            let left = place.x + at as i32 * wide + gap;
            let (top, right) = (place.y + gap, left + wide - 2 * gap - 1);
            let bottom = place.bottom() - gap - 1;
            let middle = (top + bottom) / 2;
            let across = right - left + 1 - 2 * gap;
            let half = middle - top - gap;
            let point = |x, y| Point::new(x, y);
            let all = [
                (point(left + gap, top), across, true, 1),
                (point(right, top + gap), half, false, -1),
                (point(right, middle + gap), half, false, -1),
                (point(left + gap, bottom), across, true, -1),
                (point(left, middle + gap), half, false, 1),
                (point(left, top + gap), half, false, 1),
                (point(left + gap, middle - thick / 2), across, true, 0),
            ];
            for ((from, long, across, out), lit) in all.into_iter().zip(lines(sign)) {
                let color = colors[usize::from(lit)];
                line(from, long, thick, across, out, |rect| cx.fill(rect, color));
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Smiles,
    /// A field is held down.
    HoldsBreath,
    Won,
    Lost,
}

/// How large the drawings of the face are.
const FACES: [i32; 3] = [17, 26, 34];

/// The button with the face. A click on it leaves the keyboard on the board.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face(pub Mood);

impl Control for Face {
    fn draw(&self, cx: &mut DrawCx) {
        let mood = cx.mood();
        let mut place = cx.rect();
        cx.surface(Part::Button, place);
        if mood.shows_focus {
            cx.focus_ring(Part::Button, place);
        }
        if mood.pressed {
            let down = cx.px(1.0);
            place = place.translate(down, down);
        }
        let name = match self.0 {
            Mood::Smiles => "mines-smile",
            Mood::HoldsBreath => "mines-oh",
            Mood::Won => "mines-cool",
            Mood::Lost => "mines-dead",
        };
        let ink = cx.ink();
        // Without the edge of the button and a little around the face.
        let room = place.width - 2 * cx.px(3.0);
        drawing(name, FACES, room, place, ink, cx);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn focus_by_click(&self) -> bool {
        false
    }

    fn has_focus_ring(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_shows_three_signs() {
        for (number, signs) in [
            (0, "000"),
            (10, "010"),
            (999, "999"),
            (1000, "999"),
            (-1, "-01"),
            (-99, "-99"),
            (-480, "-99"),
        ] {
            assert_eq!(Counter(number).signs(), signs);
        }
    }
}
