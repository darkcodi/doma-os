//! How far something is.

use accesskit::Role as Kit;

use crate::{
    control::Control,
    draw::DrawCx,
    geometry::Rect,
    look::{Look, Part, State},
    style::{Lay, Len},
    view::View,
};

/// A bar that fills. `None` stands for work whose end nobody knows: the bar stays empty, and the words beside it say
/// what is going on. Nothing in Doma moves only to look busy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub done: Option<f64>,
}

/// How much is done, from 0 to 1.
///
/// ```
/// use doma_toolkit::progress;
/// progress("updates.progress", "Building", 0.42);
/// progress("tray.progress", "Installing Blender", 0.42).height(7.0);  // look.size.progress.height_small
/// ```
#[track_caller]
pub fn progress(
    id: impl Into<String>,
    name: impl Into<String>,
    done: impl Into<Option<f64>>,
) -> View {
    let done = done
        .into()
        .filter(|done| done.is_finite())
        .map(|done| done.clamp(0.0, 1.0));
    let mut view = View::of(id, Kit::ProgressIndicator, Progress { done })
        .name(name)
        .busy(done.is_none_or(|done| done < 1.0));
    // Rounded down, so that 100 % means done.
    view.value = done.map(|done| format!("{} %", (done * 100.0 + 1e-6).floor()));
    view
}

impl Control for Progress {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.progress.height)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        cx.surface_as(Part::Progress, State::Rest, rect);
        let inside = rect.inset(cx.px(2.0));
        let done = self.done.unwrap_or(0.0);
        // In whole blocks, but always up to where it is.
        let sizes = &cx.look.size.progress;
        let (block, gap) = (cx.px(sizes.block), cx.px(sizes.block_gap));
        let end = inside.x + (f64::from(inside.width) * done).round() as i32;
        let mut x = inside.x;
        while x < end {
            let filled = Rect::from_edges(
                x,
                inside.y,
                (x + block).min(inside.right()),
                inside.bottom(),
            );
            cx.surface_as(Part::ProgressBar, State::Rest, filled);
            x += block + gap;
        }
    }

    fn describe(&self, node: &mut accesskit::Node) {
        if let Some(done) = self.done {
            node.set_numeric_value(done);
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(1.0);
        }
    }
}
