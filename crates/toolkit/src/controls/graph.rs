//! What was measured, as a line on black that comes in at the right, and a gauge of green bars beside it.

use std::rc::Rc;

use accesskit::Role as Kit;

use crate::{
    control::Control,
    draw::DrawCx,
    geometry::{Point, Rect},
    look::Paint,
    text::TextSpec,
    view::View,
};

/// How far one value is from the next, and how large a field of the grid is, in logical pixels.
const STEP: f32 = 2.0;
const FIELD: f32 = 12.0;

/// Lines of values from 0 to 1, the newest last. It fills the room it gets and shows as many as fit. The first line is in
/// front. `passed` is how many values there were in all, so that the grid moves along with them.
///
/// ```
/// use doma_toolkit::{Paint, graph};
/// graph("tasks.cpu", "CPU usage", [(Paint::GraphLine, vec![0.1, 0.4, 0.2])], 3);
/// ```
#[track_caller]
pub fn graph(
    id: impl Into<String>,
    name: impl Into<String>,
    lines: impl IntoIterator<Item = (Paint, Vec<f32>)>,
    passed: usize,
) -> View {
    let lines: Vec<_> = lines
        .into_iter()
        .map(|(paint, line)| (paint, Rc::from(line)))
        .collect();
    View::of(id, Kit::GraphicsDocument, Graph { lines, passed }).name(name)
}

/// One value from 0 to 1 as two columns of small bars, with words below them.
#[track_caller]
pub fn gauge(
    id: impl Into<String>,
    name: impl Into<String>,
    share: f32,
    words: impl Into<String>,
) -> View {
    let words = words.into();
    View::of(
        id,
        Kit::Meter,
        Gauge {
            share,
            words: words.clone(),
        },
    )
    .name(name)
    .value(words)
}

#[derive(Debug, Clone, PartialEq)]
struct Graph {
    lines: Vec<(Paint, Rc<[f32]>)>,
    passed: usize,
}

impl Control for Graph {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, one) = (cx.rect(), cx.px(1.0));
        let color = |paint| cx.look.color(paint);
        let (ground, grid) = (color(Paint::GraphGround), color(Paint::GraphGrid));
        cx.clip(rect);
        cx.fill(rect, ground);
        let (step, field) = (cx.px(STEP), cx.px(FIELD));
        let moved = (self.passed % (FIELD / STEP) as usize) as i32 * step;
        let mut x = rect.right() - 1 - moved;
        while x >= rect.x {
            cx.fill(Rect::new(x, rect.y, one, rect.height), grid);
            x -= field;
        }
        let mut y = rect.bottom() - field;
        while y >= rect.y {
            cx.fill(Rect::new(rect.x, y, rect.width, one), grid);
            y -= field;
        }
        let most = f64::from(rect.height - one);
        for (paint, line) in self.lines.iter().rev() {
            let ink = cx.look.color(*paint);
            let at = |share: f32| {
                rect.y + ((1.0 - f64::from(share.clamp(0.0, 1.0))) * most).round() as i32
            };
            let mut x = rect.right();
            for pair in line.windows(2).rev() {
                if x <= rect.x {
                    break;
                }
                let (from, to) = (at(pair[0]), at(pair[1]));
                // Column by column, so that the line is as thick where it is steep.
                for column in 0..step {
                    let high = |column: i32| to + (from - to) * column / step;
                    let (a, b) = (high(column), high(column + 1));
                    cx.fill(
                        Rect::from_edges(x - column - 1, a.min(b), x - column, a.max(b) + one),
                        ink,
                    );
                }
                x -= step;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Gauge {
    share: f32,
    words: String,
}

impl Control for Gauge {
    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let (on, off) = (
            cx.look.color(Paint::GraphLine),
            cx.look.color(Paint::GraphGrid),
        );
        cx.fill(rect, cx.look.color(Paint::GraphGround));
        let words = cx.lay_out_as(&TextSpec::new(self.words.clone(), cx.text_style()));
        let size = words.size();
        let below = rect.bottom() - size.height - cx.px(1.0);
        cx.text_in(
            &words,
            Point::new(rect.x + (rect.width - size.width) / 2, below),
            on,
        );
        let (bar, pitch, wide, gap) = (cx.px(2.0), cx.px(3.0), cx.px(16.0), cx.px(1.0));
        let top = rect.y + cx.px(6.0);
        let count = ((below - cx.px(3.0) - top) / pitch).max(1);
        let lit = (f64::from(self.share.clamp(0.0, 1.0)) * f64::from(count)).ceil() as i32;
        let left = rect.x + (rect.width - 2 * wide - gap) / 2;
        for at in 0..count {
            let y = below - cx.px(3.0) - (at + 1) * pitch;
            for x in [left, left + wide + gap] {
                let place = Rect::new(x, y, wide, bar);
                match at < lit {
                    true => cx.fill(place, on),
                    false => cx.dotted(Rect::new(x, y, wide, cx.px(1.0)), off),
                }
            }
        }
    }
}
