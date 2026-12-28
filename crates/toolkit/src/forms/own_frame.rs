//! The frame of a window, drawn by the window itself. For a program of Doma that runs on another desktop, because not every
//! desktop draws one. Doma's own compositor always does.

use accesskit::Role as Kit;

use super::frame::Title;
use crate::{
    app::Cx,
    control::{Control, Input, InputCx, click},
    controls::{icon, signs::TitleSign, text},
    draw::DrawCx,
    event::{Event, MouseButton, What},
    look::{Look, Paint, Part, State, Type},
    style::{Align, Lay, Len},
    view::View,
};

const MOVE: &str = ".frame.move";
const MINIMIZE: &str = ".frame.minimize";
const CLOSE: &str = ".frame.close";

/// Everything that a window shows, with a frame around it. The window is one with [`WindowSpec::own_frame`], and
/// [`use_own_frame`] does what the frame says.
///
/// ```
/// # use doma_toolkit::*;
/// # fn view(cx: &ViewCx, inside: View) -> View {
/// own_frame("try", "doma", "Try Doma", cx.is_active(), true, inside)
/// # }
/// ```
///
/// [`WindowSpec::own_frame`]: crate::WindowSpec::own_frame
#[track_caller]
pub fn own_frame(
    id: &str,
    picture: &str,
    title: &str,
    is_active: bool,
    can_minimize: bool,
    inside: View,
) -> View {
    let sizes = &Look::built_in().size.window;
    let ink = match is_active {
        true => Paint::TitleInk,
        false => Paint::TitleIdleInk,
    };
    let words = text(title).text(Type::ControlStrong).ink(ink).grow();
    let knob = |id: String, name: &str, sign| {
        View::of(id, Kit::Button, Knob(sign))
            .name(name)
            .tooltip(name)
    };
    let minimize =
        can_minimize.then(|| knob(format!("{id}{MINIMIZE}"), "Minimize", TitleSign::Minimize));
    let close = knob(format!("{id}{CLOSE}"), "Close", TitleSign::Close);
    let knobs = crate::row(
        minimize
            .into_iter()
            .chain([close.margins(0.0, 0.0, 0.0, 2.0)]),
    )
    .rigid();
    let bar = View::of(format!("{id}{MOVE}"), Kit::TitleBar, Handle { is_active }).children([
        icon(picture, 16.0),
        words,
        knobs,
    ]);
    crate::column([bar, inside.grow()])
        .surface(Part::Window)
        .padding(sizes.frame)
        .grow()
}

/// Moves, minimizes or closes `window`, if the event is from the frame around it. Otherwise it comes back.
///
/// Closing is the [`What::Close`] that every window has.
pub fn use_own_frame<M: Send + 'static>(event: Event, cx: &mut Cx<M>) -> Option<Event> {
    let does = |what: &str| event.id.ends_with(what) && matches!(event.what, What::Activate);
    if does(MOVE) {
        cx.move_window(event.window);
    } else if does(MINIMIZE) {
        cx.hide(event.window);
    } else if does(CLOSE) {
        return Some(Event {
            id: String::new(),
            what: What::Close,
            ..event
        });
    } else {
        return Some(event);
    }
    None
}

/// The title bar. Pressing it takes hold of the window, and the desktop does the rest.
#[derive(Debug, PartialEq)]
struct Handle {
    is_active: bool,
}

impl Control for Handle {
    fn lay(&self, view: &View, look: &Look) -> Lay {
        Title.lay(view, look)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let state = match self.is_active {
            true => State::Selected,
            false => State::Rest,
        };
        cx.surface_as(Part::Title, state, cx.rect());
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let is_press = matches!(
            input,
            Input::Press {
                button: MouseButton::Left,
                ..
            }
        );
        if is_press {
            cx.tell(What::Activate);
        }
        is_press
    }
}

/// One of the buttons in the title.
#[derive(Debug, PartialEq)]
struct Knob(TitleSign);

impl Control for Knob {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let [width, height] = look.size.window.button;
        Lay {
            width: Some(Len::Px(width)),
            height: Some(Len::Px(height)),
            align_self: Some(Align::Center),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::TitleButton)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (rect, ink) = (cx.rect(), cx.color(Paint::Mark));
        let mut ops = Vec::new();
        self.0
            .draw(rect, cx.scale(), cx.mood().pressed, ink, &mut ops);
        ops.into_iter().for_each(|op| cx.push(op));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn interactive(&self) -> bool {
        true
    }
}
