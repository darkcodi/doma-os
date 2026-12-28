//! The picture of a keyboard, and the two letters that stand for a layout.

use crate::keys::{Key, Keys, Shape};
use doma_toolkit::{Control, DrawCx, Paint, Part, Point, Rect, Role, State, TextSpec, Type, View};

/// In keys, across and down.
const WIDE: f32 = 15.0;
const ROWS: f32 = 5.0;
/// Where the first key of each row begins that writes something, behind Tab, Caps Lock and Shift.
const BEGIN: [f32; 4] = [0.0, 1.5, 1.75, 2.25];
/// The same for the last row if there is a key between Shift and Z.
const BEGIN_LAST: f32 = 1.25;

#[derive(Debug, Clone, PartialEq)]
struct Picture {
    keys: Keys,
    /// Keys that write something else than here are yellow.
    from: Option<Keys>,
}

/// Draws what each key writes: at the left alone, at the right with AltGr, which is blue, or with Shift. Keys that write
/// something else than in `from` are yellow.
pub fn picture(keys: Keys, from: Option<Keys>, width: f32) -> View {
    let high = (width / WIDE * 0.96).round();
    View::of("", Role::None, Picture { keys, from })
        .size(width, high * ROWS)
        .rigid()
}

impl Picture {
    fn key(&self, key: &Key, place: Rect, cx: &mut DrawCx) {
        cx.surface_as(Part::Button, State::Rest, place);
        let inside = place.inset(cx.px(2.0));
        if self
            .from
            .as_ref()
            .is_some_and(|from| self.keys.differs(key, from))
        {
            cx.fill(inside, cx.color(Paint::Tip));
        }
        let Some(alone) = key.alone else {
            return;
        };
        // Keyboards have capitals printed on them. ß has none that is one letter.
        let capital = key.shift.filter(|shift| {
            alone.is_alphabetic() && alone.to_uppercase().eq(std::iter::once(*shift))
        });
        write(cx, inside, capital.unwrap_or(alone), false, Paint::Ink);
        if let Some(letter) = key.alt_gr {
            write(cx, inside, letter, true, Paint::Link);
        } else if let (None, Some(shift)) = (capital, key.shift) {
            write(cx, inside, shift, true, Paint::InkSoft);
        }
    }
}

fn write(cx: &mut DrawCx, inside: Rect, letter: char, right: bool, paint: Paint) {
    let laid = cx.lay_out_as(&TextSpec::new(letter.to_string(), Type::Sign));
    let size = laid.size();
    let x = match right {
        true => inside.right() - size.width - cx.px(1.0),
        false => inside.x + cx.px(2.0),
    };
    let y = inside.y + (inside.height - size.height) / 2;
    cx.text_in(&laid, Point::new(x, y), cx.color(paint));
}

/// A key that writes nothing.
fn other(cx: &mut DrawCx, place: Rect, words: &str) {
    cx.surface_as(Part::Button, State::Rest, place);
    let laid = cx.lay_out_as(&TextSpec::new(words, Type::Sign));
    let inside = place.inset(cx.px(2.0));
    let y = inside.y + (inside.height - laid.size().height) / 2;
    cx.text_in(
        &laid,
        Point::new(inside.x + cx.px(2.0), y),
        cx.color(Paint::InkSoft),
    );
}

impl Control for Picture {
    fn draw(&self, cx: &mut DrawCx) {
        let whole = cx.rect();
        let unit = whole.width as f32 / WIDE;
        let high = whole.height as f32 / ROWS;
        let place = |x: f32, row: usize, wide: f32, rows: usize| {
            let across = |keys: f32| whole.x + (keys * unit).round() as i32;
            let down = |rows: usize| whole.y + (rows as f32 * high).round() as i32;
            Rect::from_edges(across(x), down(row), across(x + wide), down(row + rows))
        };
        let flat = self.keys.shape == Shape::Ansi;
        for key in &self.keys.keys {
            let begin = match (key.row, flat) {
                (3, false) => BEGIN_LAST,
                (row, _) => BEGIN[row],
            };
            // The last one above a flat Enter fills the row.
            let wide = if flat && key.row == 1 && key.column == 12 {
                1.5
            } else {
                1.0
            };
            self.key(key, place(begin + key.column as f32, key.row, wide, 1), cx);
        }
        other(cx, place(13.0, 0, 2.0, 1), "←");
        other(cx, place(0.0, 1, 1.5, 1), "Tab");
        other(cx, place(0.0, 2, 1.75, 1), "Caps");
        match flat {
            true => other(cx, place(12.75, 2, 2.25, 1), "Enter"),
            false => other(cx, place(13.75, 1, 1.25, 2), "Enter"),
        }
        let left = if flat { BEGIN[3] } else { BEGIN_LAST };
        other(cx, place(0.0, 3, left, 1), "Shift");
        other(cx, place(12.25, 3, 2.75, 1), "Shift");
        for (x, wide, words) in [
            (0.0, 1.5, "Ctrl"),
            (1.5, 1.5, "Super"),
            (3.0, 1.25, "Alt"),
            (4.25, 6.0, ""),
            (10.25, 1.5, if flat { "Alt" } else { "AltGr" }),
            (11.75, 1.5, "Menu"),
            (13.25, 1.75, "Ctrl"),
        ] {
            other(cx, place(x, 4, wide, 1), words);
        }
    }
}

/// White on navy blue, as in the corner of the screen of Windows 2000.
#[derive(Debug, Clone, PartialEq)]
struct Badge(String);

impl Control for Badge {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        cx.fill(place, cx.color(Paint::SelectInk));
        cx.fill(place.inset(cx.px(1.0)), cx.color(Paint::Select));
        let laid = cx.lay_out_as(&TextSpec::new(self.0.clone(), Type::Sign));
        let size = laid.size();
        let at = Point::new(
            place.x + (place.width - size.width + 1) / 2,
            place.y + (place.height - size.height) / 2,
        );
        cx.text_in(&laid, at, cx.color(Paint::SelectInk));
    }
}

/// The sign of a layout in the size of a small icon: [`short`](crate::short) of its name.
pub fn badge(name: &str) -> View {
    badge_sized(name, 20.0, 16.0)
}

pub fn badge_sized(name: &str, width: f32, height: f32) -> View {
    View::of("", Role::None, Badge(crate::short(name)))
        .size(width, height)
        .rigid()
}
