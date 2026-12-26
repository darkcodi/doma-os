//! Balloons: a few words on pale yellow, with a tail that points to a sign in the tray.

use std::rc::Rc;

use accesskit::Role as Kit;

use super::{icon, paragraph, text};
use crate::{
    control::{Control, Input, InputCx, click},
    draw::DrawCx,
    event::What,
    geometry::Rect,
    look::{Look, Paint, Part, State},
    style::{Align, Flow, Lay, Len},
    view::View,
};

/// How far the tail reaches out of the box.
const TAIL: f32 = 13.0;

/// Something short that the desktop has to say: an icon of 16, a bold line, and what that means. A click anywhere tells the
/// app [`What::Activate`]. More, such as a row of buttons, goes in with [`View::child`]: it stands below the words.
///
/// ```
/// use doma_toolkit::balloon;
/// balloon(
///     "notifications.balloon",
///     "info",
///     "2 changes are not committed",
///     "Click here to look at them, then commit and push.",
/// )
/// .tail_at(116.0);
/// ```
///
/// It is the whole content of a window that is a part of the desktop. The room for its tail, 13 px, is below it. With
/// [`View::tail_up_at`] it stands below what it is about.
#[track_caller]
pub fn balloon(
    id: impl Into<String>,
    picture: impl Into<String>,
    title: impl Into<String>,
    words: impl Into<String>,
) -> View {
    let (id, title, words) = (id.into(), title.into(), words.into());
    let title_view = text(title.as_str()).id(format!("{id}.title")).strong();
    let mut lines = vec![title_view.max_width(MOST)];
    if !words.is_empty() {
        let words = paragraph(words).id(format!("{id}.words"));
        lines.push(words.max_width(MOST).margins(1.0, 0.0, 0.0, 0.0));
    }
    balloon_with(id, icon(picture, 16.0), title, lines)
}

/// The most that a line in a balloon takes.
const MOST: f32 = 320.0;

/// A [`balloon`] with a picture of 16 and lines of your own. `title` is what it is called.
#[track_caller]
pub fn balloon_with(
    id: impl Into<String>,
    picture: View,
    title: impl Into<String>,
    lines: impl IntoIterator<Item = View>,
) -> View {
    let mut row = crate::row([picture.rigid(), crate::column(lines)]);
    row = row.align(Align::Start).gap(8.0);
    View::of(
        id,
        Kit::Alert,
        Balloon {
            tail: Tail::Down(24.0),
        },
    )
    .name(title)
    .child(row)
}

impl View {
    /// Where the tail of a [`balloon`] points: down, this far from its right side.
    pub fn tail_at(self, from_right: f32) -> View {
        self.tail(Tail::Down(from_right))
    }

    /// The tail of a [`balloon`] points up instead, this far from its left side. So it can say something about a field above
    /// it. The room for the tail, 13 px, is then above it.
    pub fn tail_up_at(self, from_left: f32) -> View {
        self.tail(Tail::Up(from_left))
    }

    fn tail(mut self, tail: Tail) -> View {
        let is_balloon = |control: &Rc<dyn Control>| control.as_any().is::<Balloon>();
        if self.control.as_ref().is_some_and(is_balloon) {
            self.control = Some(Rc::new(Balloon { tail }));
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tail {
    /// From the right side.
    Down(f32),
    /// From the left side.
    Up(f32),
}

#[derive(Debug, Clone, PartialEq)]
struct Balloon {
    tail: Tail,
}

impl Control for Balloon {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let [down, across] = look.size.balloon.padding;
        let px = |length: f32| Some(Len::Px(length));
        let (above, below) = match self.tail {
            Tail::Down(_) => (0.0, TAIL),
            Tail::Up(_) => (TAIL, 0.0),
        };
        Lay {
            flow: Some(Flow::Column),
            padding: [
                // Counted from the outside of its line.
                px(down + 1.0 + above),
                px(across + 1.0),
                px(down + 2.0 + below),
                px(across + 2.0),
            ],
            gap: px(6.0),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let (one, room) = (cx.px(1.0), cx.px(TAIL));
        let (above, below) = match self.tail {
            Tail::Down(_) => (0, room),
            Tail::Up(_) => (room, 0),
        };
        let whole = Rect::from_edges(rect.x, rect.y + above, rect.right(), rect.bottom() - below);
        cx.surface_as(Part::Balloon, State::Rest, whole);
        let (ground, edge) = (cx.color(Paint::Tip), cx.color(Paint::TipEdge));
        // One side stands upright, and the other comes to it. Where it begins, it is open to the balloon.
        for line in 0..14 {
            let slant = (13 - line) * one;
            let (y, left, right) = match self.tail {
                Tail::Down(from_right) => {
                    let tip = rect.right() - cx.px(from_right);
                    (whole.bottom() - one + line * one, tip - slant, tip)
                }
                Tail::Up(from_left) => {
                    let tip = rect.x + cx.px(from_left);
                    (whole.y - line * one, tip, tip + slant)
                }
            };
            cx.fill(Rect::from_edges(left, y, right + one, y + one), ground);
            cx.fill(Rect::new(left, y, one, one), edge);
            cx.fill(Rect::new(right, y, one, one), edge);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn interactive(&self) -> bool {
        true
    }
}
