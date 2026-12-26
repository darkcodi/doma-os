//! How full something is: a pie with a slice for each part, and the small squares that say what each color means.

use std::{f64::consts::TAU, rc::Rc};

use accesskit::Role as Kit;

use crate::{
    control::Control,
    draw::DrawCx,
    geometry::Rect,
    look::{Color, Look, Paint},
    view::{Role, View},
};

/// A flat cylinder, seen from above and in front, with a slice for each part. The last one takes what is left.
///
/// ```
/// use doma_toolkit::{Paint, pie};
/// let (used, free) = (12_000, 20_000);
/// pie("explorer.pie", used + free, [(Paint::Select, used), (Paint::Doc, free)]).name("What is on the drive");
/// ```
#[track_caller]
pub fn pie(
    id: impl Into<String>,
    total: u64,
    parts: impl IntoIterator<Item = (Paint, u64)>,
) -> View {
    let sizes = &Look::built_in().size.settings;
    let [wide, high] = sizes.pie;
    let parts = parts.into_iter().collect();
    View::of(id, Kit::Meter, Pie { total, parts })
        .size(wide, high + sizes.pie_height)
        .rigid()
}

/// A small square with a line around it, in front of what its color stands for. Give it a size.
#[track_caller]
pub fn swatch(color: Paint) -> View {
    View {
        control: Some(Rc::new(Swatch(color))),
        ..View::new()
    }
    .role(Role::None)
}

#[derive(Debug, Clone, PartialEq)]
struct Swatch(Paint);

impl Control for Swatch {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, line, edge, color) = (
            cx.rect(),
            cx.px(1.0),
            cx.look.color(Paint::Ink),
            cx.look.color(self.0),
        );
        cx.fill(rect, edge);
        cx.fill(rect.inset(line), color);
    }
}

/// The disk as a flat cylinder, seen from above and in front, with a slice for each part.
#[derive(Debug, Clone, PartialEq)]
struct Pie {
    total: u64,
    parts: Vec<(Paint, u64)>,
}

/// No slice is thinner than this part of the whole. What is there shows, however small it is.
const THINNEST: f64 = 0.02;

/// What a pixel of the pie belongs to: a slice from above, or its side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Nothing,
    Top(usize),
    Side(usize),
}

impl Pie {
    /// Where each slice ends, from 0 to 1. The last one takes what is left, so it is the one that gives way.
    fn ends(&self) -> Vec<f64> {
        let total = self.total.max(1) as f64;
        let mut end = 0.0;
        let last = self.parts.len().saturating_sub(1);
        let ends = self.parts.iter().enumerate().map(|(at, (_, size))| {
            let share = match *size {
                0 => 0.0,
                size => (size as f64 / total).max(THINNEST),
            };
            end = if at == last {
                1.0
            } else {
                f64::min(1.0, end + share)
            };
            end
        });
        ends.collect()
    }

    /// The slices begin at the left and go around by the front.
    fn slice(ends: &[f64], across: f64, down: f64) -> usize {
        let turn = down.atan2(-across) / TAU;
        let turn = if turn < 0.0 { turn + 1.0 } else { turn };
        ends.iter()
            .position(|end| turn < *end)
            .unwrap_or(ends.len() - 1)
    }

    /// What each pixel is, row by row.
    fn spots(&self, width: i32, height: i32, thick: i32) -> Vec<Vec<Spot>> {
        let ends = self.ends();
        let (a, b) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
        let spot = |x: i32, y: i32| {
            let across = (f64::from(x) + 0.5 - a) / a;
            let down = (f64::from(y) + 0.5 - b) / b;
            if across * across + down * down <= 1.0 {
                return Spot::Top(Self::slice(&ends, across, down));
            }
            let front = (1.0 - across * across).max(0.0).sqrt();
            let below = down - front;
            match below > 0.0 && below <= f64::from(thick) / b {
                true => Spot::Side(Self::slice(&ends, across, front)),
                false => Spot::Nothing,
            }
        };
        (0..height + thick)
            .map(|y| (0..width).map(|x| spot(x, y)).collect())
            .collect()
    }
}

impl Control for Pie {
    fn draw(&self, cx: &mut DrawCx) {
        if self.total == 0 {
            return;
        }
        let rect = cx.rect();
        let thick = cx.px(cx.look.size.settings.pie_height);
        let spots = self.spots(rect.width, rect.height - thick, thick);
        let at = |x: i32, y: i32| {
            let line = usize::try_from(y).ok().and_then(|y| spots.get(y));
            let spot = usize::try_from(x).ok().and_then(|x| line?.get(x));
            spot.copied().unwrap_or(Spot::Nothing)
        };
        let ink = cx.look.color(Paint::Ink);
        let color = |spot: Spot| match spot {
            Spot::Nothing => None,
            Spot::Top(at) => Some(cx.look.color(self.parts[at].0)),
            Spot::Side(at) => Some(darker(cx.look.color(self.parts[at].0))),
        };
        let mut runs: Vec<(Rect, Color)> = Vec::new();
        for y in 0..rect.height {
            for x in 0..rect.width {
                let own = at(x, y);
                // A black line goes around the whole and between the slices.
                let differs = |other: Spot| other != own;
                let outside = [at(x - 1, y), at(x, y - 1)].contains(&Spot::Nothing);
                let edge = outside || differs(at(x + 1, y)) || differs(at(x, y + 1));
                let Some(color) = color(own).map(|color| if edge { ink } else { color }) else {
                    continue;
                };
                match runs.last_mut() {
                    Some((run, last))
                        if *last == color && run.y == rect.y + y && run.right() == rect.x + x =>
                    {
                        run.width += 1;
                    }
                    _ => runs.push((Rect::new(rect.x + x, rect.y + y, 1, 1), color)),
                }
            }
        }
        for (run, color) in runs {
            cx.fill(run, color);
        }
    }
}

/// The same color in the shade.
fn darker(color: Color) -> Color {
    let part = |value: u8| (u16::from(value) * 5 / 8) as u8;
    Color {
        r: part(color.r),
        g: part(color.g),
        b: part(color.b),
        a: color.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_parts_show_and_the_slices_never_go_around_twice() {
        let ends = |total, sizes: &[u64]| {
            let parts = sizes.iter().map(|size| (Paint::Ink, *size)).collect();
            Pie { total, parts }.ends()
        };
        assert_eq!(
            ends(1000, &[500, 1, 0, 250, 249]),
            [0.5, 0.52, 0.52, 0.77, 1.0]
        );
        assert_eq!(ends(1000, &[1000, 1, 1]), [1.0, 1.0, 1.0]);
        assert_eq!(ends(0, &[5, 5]), [1.0, 1.0]);
    }
}
