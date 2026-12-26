//! The frame of a window, for a part of the desktop that looks like one. The compositor draws it around every real window.

use accesskit::Role as Kit;

use crate::{
    control::{Control, Input, InputCx, click},
    controls::{icon, signs, text},
    draw::DrawCx,
    event::What,
    geometry::Point,
    look::{Look, Paint, Part, State, Type},
    style::{Align, Flow, Lay, Len},
    view::View,
};

/// A window in front, with its frame and title, around `inside`. For what is no window to the compositor, such as Search and
/// the lock screen.
///
/// ```
/// # use doma_toolkit::*;
/// # fn view(inside: View) -> View {
/// framed("search", "Search", inside).closes("search.close")
/// # }
/// ```
///
/// Without [`closes`](View::closes) there is no x in the title.
#[track_caller]
pub fn framed(picture: impl Into<String>, title: impl Into<String>, inside: View) -> View {
    let title = title.into();
    let sizes = &Look::built_in().size.window;
    let words = text(title.as_str())
        .text(Type::ControlStrong)
        .ink(Paint::TitleInk)
        .grow();
    let bar = View {
        control: Some(std::rc::Rc::new(Title)),
        ..View::new().children([icon(picture, 16.0), words])
    };
    crate::column([bar, inside.grow()])
        .surface(Part::Window)
        .padding(sizes.frame)
        .role(Kit::Dialog)
        .name(title)
}

impl View {
    /// Puts an x into the title of a [`framed`] window. It tells the app [`What::Activate`] with this ID.
    #[track_caller]
    pub fn closes(mut self, id: impl Into<String>) -> View {
        let x = View::of(id, Kit::Button, Close)
            .name("Close")
            .tooltip("Close");
        if let Some(bar) = self.children.first_mut() {
            bar.children.push(x);
        }
        self
    }
}

#[derive(Debug, PartialEq)]
struct Title;

impl Control for Title {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.window;
        let side = |length: f32| Some(Len::Px(length));
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Center),
            gap: side(sizes.title_gap),
            height: side(sizes.title),
            margin: [None, None, side(sizes.title_below), None],
            padding: [None, side(sizes.button_right), None, side(sizes.title_left)],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        cx.surface_as(Part::Title, State::Selected, cx.rect());
    }
}

/// The x in the title.
#[derive(Debug, PartialEq)]
struct Close;

impl Control for Close {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let [width, height] = look.size.window.button;
        Lay {
            width: Some(Len::Px(width)),
            height: Some(Len::Px(height)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::TitleButton)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (rect, ink) = (cx.rect(), cx.color(Paint::Mark));
        let (left, top) = (cx.px(4.0), cx.px(3.0));
        let down = if cx.mood().pressed { cx.px(1.0) } else { 0 };
        let at = Point::new(rect.x + left + down, rect.y + top + down);
        cx.pixels(signs::CLOSE, at, ink);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn interactive(&self) -> bool {
        true
    }
}
