//! Views that scroll, lines and status bars.

use accesskit::Role as Kit;

use crate::{
    control::Control,
    draw::DrawCx,
    geometry::{Point, Rect, Size},
    layout::Scrolled,
    look::{Look, Paint, Part, State},
    style::{Align, Lay, Len},
    view::{Scroll, View},
};

/// Scrolls its content up and down. Fills the room it gets.
#[track_caller]
pub fn scroll(id: impl Into<String>, content: View) -> View {
    let mut view = View::of(id, Kit::ScrollView, ScrollView)
        .child(content)
        .grow();
    view.scroll = Some(Scroll {
        down: true,
        ..Scroll::default()
    });
    view
}

/// Scrolls its content in both directions.
#[track_caller]
pub fn scroll_both(id: impl Into<String>, content: View) -> View {
    let mut view = scroll(id, content);
    view.scroll = Some(Scroll {
        across: true,
        down: true,
        ..Scroll::default()
    });
    view
}

#[derive(Debug, PartialEq)]
struct ScrollView;

impl Control for ScrollView {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            min_width: Some(Len::Px(0.0)),
            min_height: Some(Len::Px(0.0)),
            ..Lay::default()
        }
    }

    fn focusable(&self) -> bool {
        false
    }
}

/// A line across, between parts that belong apart.
#[track_caller]
pub fn separator() -> View {
    View::new().surface(Part::Separator).height(2.0).rigid()
}

/// The strip at the bottom of a window. Leaves the corner free that resizes it.
#[track_caller]
pub fn status_bar(children: impl IntoIterator<Item = View>) -> View {
    let mut bar = crate::row(children)
        .surface(Part::StatusBar)
        .align(Align::Center);
    bar.control = Some(std::rc::Rc::new(StatusBar));
    bar
}

#[derive(Debug, PartialEq)]
struct StatusBar;

impl Control for StatusBar {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.list;
        Lay {
            height: Some(Len::Px(sizes.status)),
            gap: Some(Len::Px(sizes.status_gap)),
            padding: [
                None,
                Some(Len::Px(sizes.status_right)),
                None,
                Some(Len::Px(sizes.status_left)),
            ],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }
}

/// The pieces of a scroll bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BarParts {
    pub up: Rect,
    pub down: Rect,
    pub track: Rect,
    /// `None` if everything fits.
    pub thumb: Option<Rect>,
}

pub(crate) fn bar_parts(
    bar: Rect,
    scrolled: &Scrolled,
    grip: bool,
    look: &Look,
    scale: f32,
) -> BarParts {
    let px = |logical| crate::control::px(logical, scale);
    let sizes = &look.size.scroll;
    let line = px(1.0);
    let below = if grip {
        px(look.size.window.grip) - px(sizes.triangle[1]) + px(2.0)
    } else {
        0
    };
    let inside = Rect::from_edges(bar.x + line, bar.y, bar.right(), bar.bottom() - below);
    let arrow = px(sizes.arrow).min(inside.height / 2);
    let up = Rect::new(inside.x, inside.y, inside.width, arrow);
    let down = Rect::new(inside.x, inside.bottom() - arrow, inside.width, arrow);
    let track = Rect::from_edges(inside.x, up.bottom(), inside.right(), down.y);
    let most = scrolled.most().y;
    let thumb = (most > 0 && track.height > px(sizes.thumb_min)).then(|| {
        let (see, full) = (
            i64::from(scrolled.port.height),
            i64::from(scrolled.content.height),
        );
        let height =
            ((i64::from(track.height) * see / full.max(1)) as i32).max(px(sizes.thumb_min));
        let room = i64::from(track.height - height);
        let top = (room * i64::from(scrolled.at.y) / i64::from(most)) as i32;
        Rect::new(track.x, track.y + top, track.width, height)
    });
    BarParts {
        up,
        down,
        track,
        thumb,
    }
}

/// What part of a scroll bar the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarHit {
    Up,
    Down,
    /// Above or below the thumb.
    PageUp,
    PageDown,
    Thumb,
}

pub(crate) fn bar_hit(parts: &BarParts, at: Point) -> Option<BarHit> {
    if parts.up.contains(at) {
        return Some(BarHit::Up);
    }
    if parts.down.contains(at) {
        return Some(BarHit::Down);
    }
    let thumb = parts.thumb?;
    if !parts.track.contains(at) {
        return None;
    }
    Some(if at.y < thumb.y {
        BarHit::PageUp
    } else if at.y >= thumb.bottom() {
        BarHit::PageDown
    } else {
        BarHit::Thumb
    })
}

pub(crate) fn draw_bar(bar: Rect, scrolled: &Scrolled, grip: bool, cx: &mut DrawCx) {
    let parts = bar_parts(bar, scrolled, grip, cx.look, cx.scale());
    let state = if scrolled.most().y > 0 {
        State::Rest
    } else {
        State::Disabled
    };
    cx.surface_as(Part::ScrollBar, state, bar);
    cx.surface_as(Part::ScrollTrack, state, parts.track);
    for (part, place, sign) in [
        (Part::ScrollUp, parts.up, "up"),
        (Part::ScrollDown, parts.down, "down"),
    ] {
        cx.surface_as(part, state, place);
        let line = cx.px(1.0);
        let inside = if part == Part::ScrollUp {
            place.inset_by(0, 0, 0, line)
        } else {
            place.inset_by(0, line, 0, 0)
        };
        let ink = cx.look.surface(part, state).ink;
        cx.sign(sign, ink, inside);
    }
    let Some(thumb) = parts.thumb else { return };
    cx.surface_as(Part::ScrollThumb, State::Rest, thumb);
    let sizes = &cx.look.size.scroll;
    let line = cx.px(1.0);
    let (side, high) = (cx.px(sizes.lines_side), cx.px(sizes.lines));
    let marks = thumb.centered(Size::new(thumb.width - side * 2, high));
    let (dark, light) = (cx.color(Paint::ShadeDeep), cx.color(Paint::Doc));
    let mut y = marks.y;
    while y < marks.bottom() {
        cx.fill(Rect::new(marks.x, y, marks.width, line), dark);
        if y + line < marks.bottom() {
            cx.fill(Rect::new(marks.x, y + line, marks.width, line), light);
        }
        y += line * 3;
    }
}
