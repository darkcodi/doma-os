//! Views that scroll, and lines.

use accesskit::Role as Kit;

use crate::{
    control::Control,
    controls::signs,
    draw::DrawCx,
    geometry::{Point, Rect},
    host::HeldBy,
    layout::Scrolled,
    look::{Look, Paint, Part, State},
    style::{Lay, Len},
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

/// Scrolls its content sideways. The bar is there while something doesn't fit.
#[track_caller]
pub fn scroll_across(id: impl Into<String>, content: View) -> View {
    let mut view = scroll(id, content);
    view.scroll = Some(Scroll {
        across: true,
        when_needed: true,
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

/// The pieces of a scroll bar, whether it goes down or across.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BarParts {
    pub across: bool,
    /// The arrows: up or to the left, and down or to the right.
    pub back: Rect,
    pub on: Rect,
    pub track: Rect,
    /// `None` if everything fits.
    pub thumb: Option<Rect>,
}

/// Where a place begins and how long it is, along the bar.
pub(crate) fn along(across: bool, rect: Rect) -> (i32, i32) {
    if across {
        (rect.x, rect.width)
    } else {
        (rect.y, rect.height)
    }
}

pub(crate) fn bar_parts(
    across: bool,
    bar: Rect,
    scrolled: &Scrolled,
    look: &Look,
    scale: f32,
) -> BarParts {
    let px = |logical| crate::control::px(logical, scale);
    let sizes = &look.size.scroll;
    let (start, length) = along(across, bar);
    // From one place to another along the bar.
    let piece = |from: i32, to: i32| {
        if across {
            Rect::from_edges(from, bar.y, to, bar.bottom())
        } else {
            Rect::from_edges(bar.x, from, bar.right(), to)
        }
    };
    let end = start + length;
    let arrow = px(sizes.arrow).min(length / 2);
    let (track, room) = (start + arrow, length - 2 * arrow);
    let (see, all, at, most) = if across {
        let most = scrolled.most().x;
        (
            scrolled.port.width,
            scrolled.content.width,
            scrolled.at.x,
            most,
        )
    } else {
        let most = scrolled.most().y;
        (
            scrolled.port.height,
            scrolled.content.height,
            scrolled.at.y,
            most,
        )
    };
    let least = px(sizes.thumb_min);
    let thumb = (most > 0 && room > least).then(|| {
        let part = |all: i32, of: i32, whole: i32| {
            let (all, of, whole) = (i64::from(all), i64::from(of), i64::from(whole.max(1)));
            ((all * of + whole / 2) / whole) as i32
        };
        let long = part(room, see, all).max(least);
        let from = track + part(room - long, at, most);
        piece(from, from + long)
    });
    BarParts {
        across,
        back: piece(start, track),
        on: piece(end - arrow, end),
        track: piece(track, end - arrow),
        thumb,
    }
}

/// What part of a scroll bar the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarHit {
    /// An arrow, or the track before or behind the thumb. `on` is down or to the right.
    Step {
        on: bool,
        page: bool,
    },
    Thumb,
}

pub(crate) fn bar_hit(parts: &BarParts, at: Point) -> Option<BarHit> {
    let step = |on, page| Some(BarHit::Step { on, page });
    if parts.back.contains(at) {
        return step(false, false);
    }
    if parts.on.contains(at) {
        return step(true, false);
    }
    let thumb = parts.thumb?;
    if !parts.track.contains(at) {
        return None;
    }
    let (from, long) = along(parts.across, thumb);
    let at = if parts.across { at.x } else { at.y };
    if at < from {
        step(false, true)
    } else if at >= from + long {
        step(true, true)
    } else {
        Some(BarHit::Thumb)
    }
}

/// Draws the bars of something that scrolls, and the square between them. `held` is what the pointer holds down.
pub(crate) fn draw_bars(
    scrolled: &Scrolled,
    held: Option<HeldBy>,
    pointer: Option<Point>,
    cx: &mut DrawCx,
) {
    for (across, bar) in scrolled.bars() {
        let parts = bar_parts(across, bar, scrolled, cx.look, cx.scale());
        let most = scrolled.most();
        let can = if across { most.x } else { most.y } > 0;
        // The arrow or the piece of track that is held, as long as the pointer is on it.
        let down = pointer.and_then(|at| bar_hit(&parts, at)).filter(|hit| {
            let BarHit::Step { on, page } = *hit else {
                return false;
            };
            held == Some(HeldBy::Bar { across, on, page }) && can
        });
        draw_bar(bar, &parts, can, down, cx);
    }
    if let (Some(down), Some(across)) = (scrolled.bar, scrolled.across) {
        let corner = Rect::from_edges(down.x, across.y, down.right(), across.bottom());
        cx.surface_as(Part::ScrollBar, State::Rest, corner);
    }
}

fn draw_bar(bar: Rect, parts: &BarParts, can: bool, held: Option<BarHit>, cx: &mut DrawCx) {
    let state = if can { State::Rest } else { State::Disabled };
    cx.surface_as(Part::ScrollBar, state, bar);
    cx.surface_as(Part::ScrollTrack, state, parts.track);
    let page = |on| held == Some(BarHit::Step { on, page: true });
    if let Some(thumb) = parts.thumb {
        let track = parts.track;
        let (before, behind) = if parts.across {
            (
                Rect::from_edges(track.x, track.y, thumb.x, track.bottom()),
                Rect::from_edges(thumb.right(), track.y, track.right(), track.bottom()),
            )
        } else {
            (
                Rect::from_edges(track.x, track.y, track.right(), thumb.y),
                Rect::from_edges(track.x, thumb.bottom(), track.right(), track.bottom()),
            )
        };
        for (on, place) in [(false, before), (true, behind)] {
            if page(on) && !place.is_empty() {
                cx.surface_as(Part::ScrollTrack, State::Pressed, place);
            }
        }
    }
    let signs = match parts.across {
        true => [signs::LEFT, signs::RIGHT],
        false => [signs::UP, signs::DOWN],
    };
    for (on, part, place, sign) in [
        (false, Part::ScrollUp, parts.back, signs[0]),
        (true, Part::ScrollDown, parts.on, signs[1]),
    ] {
        let pressed = held == Some(BarHit::Step { on, page: false });
        let state = if pressed { State::Pressed } else { state };
        cx.surface_as(part, state, place);
        let ink = cx.look.surface(part, state).ink;
        let (line, corner) = (
            cx.px(1.0),
            if parts.across { [6.0, 4.0] } else { [4.0, 6.0] },
        );
        let mut at = Point::new(place.x + cx.px(corner[0]), place.y + cx.px(corner[1]));
        if pressed {
            at = at.offset(line, line);
        }
        if state == State::Disabled {
            let light = cx.look.color(Paint::Light);
            cx.pixels(sign, at.offset(line, line), light);
        }
        cx.pixels(sign, at, ink);
    }
    if let Some(thumb) = parts.thumb {
        cx.surface_as(Part::ScrollThumb, State::Rest, thumb);
    }
}
