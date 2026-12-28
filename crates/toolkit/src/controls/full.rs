//! How full a disk is.

use accesskit::Role as Kit;

use crate::{
    control::Control,
    draw::DrawCx,
    geometry::Rect,
    look::{Look, Paint},
    style::{Lay, Len},
    view::View,
};

/// How much of something with a fixed size is used. Red once little is left.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Full(f64);

/// A bar that says how full a disk is: `used` of `all`. It doesn't move by itself, as [`progress`](crate::progress) does.
///
/// ```
/// doma_toolkit::fullness("disk.full", "How full it is", 119, 511);
/// ```
#[track_caller]
pub fn fullness(id: impl Into<String>, name: impl Into<String>, used: u64, all: u64) -> View {
    let share = match all {
        0 => 0.0,
        all => (used as f64 / all as f64).clamp(0.0, 1.0),
    };
    View::of(id, Kit::Meter, Full(share))
        .name(name)
        .value(format!("{} %", (share * 100.0).round()))
}

impl Control for Full {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.full.height)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        cx.fill(rect, cx.color(Paint::InkOff));
        let ground = rect.inset(cx.px(1.0));
        cx.fill(ground, cx.color(Paint::Doc));
        let sizes = &cx.look.size.full;
        let least = if self.0 > 0.0 { cx.px(sizes.least) } else { 0 };
        let long = (f64::from(ground.width) * self.0).round() as i32;
        let long = long.max(least).min(ground.width);
        let paint = match 1.0 - self.0 < f64::from(sizes.low) {
            true => Paint::OnLightBrightRed,
            false => Paint::Select,
        };
        let filled = Rect::new(ground.x, ground.y, long, ground.height);
        cx.fill(filled, cx.color(paint));
    }

    fn describe(&self, node: &mut accesskit::Node) {
        node.set_numeric_value(self.0);
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(1.0);
    }
}
