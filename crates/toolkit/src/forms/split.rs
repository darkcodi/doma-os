//! A bar between two parts of a window that makes one larger and the other smaller.

use std::ops::RangeInclusive;

use accesskit::Role as Kit;

use crate::{
    control::{Control, Cursor, Input, InputCx},
    draw::DrawCx,
    event::{Key, MouseButton, Value, What},
    geometry::Rect,
    look::{Look, Paint},
    style::{Align, Lay, Len},
    view::View,
};

/// Tells the app [`What::Change`] with the new size of the part before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Splitter {
    /// The size of the part before it, in logical pixels.
    pub size: f32,
    pub least: f32,
    pub most: f32,
    /// The parts are below each other.
    pub down: bool,
}

/// Stands between two parts side by side. The app keeps the width of the first one, and gives it to it.
///
/// ```
/// # use doma_toolkit::*;
/// # fn view(side: f32) -> View {
/// row([
///     column([text("Folders")]).width(side).rigid(),
///     splitter("mail.split", side, 120.0..=400.0),
///     column([text("Letters")]).grow(),
/// ]).align(Align::Stretch)
/// # }
/// // event: ("mail.split", What::Change(Value::Number(width))) => self.side = width as f32,
/// ```
#[track_caller]
pub fn splitter(id: impl Into<String>, size: f32, range: RangeInclusive<f32>) -> View {
    of(id.into(), size, range, false)
}

/// The same between two parts below each other.
#[track_caller]
pub fn splitter_down(id: impl Into<String>, size: f32, range: RangeInclusive<f32>) -> View {
    of(id.into(), size, range, true)
}

#[track_caller]
fn of(id: String, size: f32, range: RangeInclusive<f32>, down: bool) -> View {
    let control = Splitter {
        size,
        least: *range.start(),
        most: range.end().max(*range.start()),
        down,
    };
    View::of(id, Kit::Splitter, control)
        .name("Divider")
        .value(size.round().to_string())
        .align_self(Align::Stretch)
}

/// Where the pointer took it, and how large the part was then.
#[derive(Default)]
struct Pull(Option<(i32, f32)>);

impl Splitter {
    fn set(&self, size: f32, cx: &mut InputCx) {
        let size = size.round().clamp(self.least, self.most);
        if size != self.size {
            cx.tell(What::Change(Value::Number(f64::from(size))));
        }
    }
}

impl Control for Splitter {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let thick = Some(Len::Px(look.size.unit * 2.0 - 1.0));
        Lay {
            width: if self.down { None } else { thick },
            height: if self.down { thick } else { None },
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    /// Three small dents in the middle, as on the thumb of a scroll bar.
    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let line = cx.px(1.0);
        if cx.mood().hover || cx.mood().pressed {
            cx.fill(rect, cx.color(Paint::FaceDown));
        }
        let (dark, light) = (cx.color(Paint::ShadeDeep), cx.color(Paint::Light));
        for step in -1..=1 {
            let along = step * line * 4;
            let (x, y) = if self.down {
                (
                    rect.x + rect.width / 2 + along,
                    rect.y + (rect.height - 2 * line) / 2,
                )
            } else {
                (
                    rect.x + (rect.width - 2 * line) / 2,
                    rect.y + rect.height / 2 + along,
                )
            };
            cx.fill(Rect::new(x + line, y + line, line, line), light);
            cx.fill(Rect::new(x, y, line, line), dark);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        // Counted in the window, because the bar moves with the pointer.
        let corner = cx.rect().origin();
        let along = |at: crate::Point| {
            if self.down {
                at.y + corner.y
            } else {
                at.x + corner.x
            }
        };
        match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } => {
                cx.state::<Pull>().0 = Some((along(*at), self.size));
                true
            }
            Input::Move { at } => {
                if let Some((from, size)) = cx.state::<Pull>().0 {
                    let by = (along(*at) - from) as f32 / cx.scale();
                    self.set(size + by, cx);
                }
                true
            }
            Input::Release { .. } => {
                cx.state::<Pull>().0 = None;
                true
            }
            Input::Lost => {
                cx.state::<Pull>().0 = None;
                true
            }
            Input::Key(press) if press.mods.is_none() => {
                let step = cx.look().size.row;
                let to = match (press.key, self.down) {
                    (Key::Left, false) | (Key::Up, true) => self.size - step,
                    (Key::Right, false) | (Key::Down, true) => self.size + step,
                    (Key::Home, _) => self.least,
                    (Key::End, _) => self.most,
                    (Key::Escape, _) => match cx.state::<Pull>().0.take() {
                        Some((_, size)) => size,
                        None => return false,
                    },
                    _ => return false,
                };
                self.set(to, cx);
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn cursor(&self) -> Cursor {
        if self.down {
            Cursor::ResizeRow
        } else {
            Cursor::ResizeColumn
        }
    }

    fn describe(&self, node: &mut accesskit::Node) {
        node.set_numeric_value(f64::from(self.size));
        node.set_min_numeric_value(f64::from(self.least));
        node.set_max_numeric_value(f64::from(self.most));
    }
}
