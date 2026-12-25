//! A box to tick, with its words.

use doma_toolkit::*;

/// Tells the app [`What::Activate`] each time it is used. The app keeps the tick.
#[derive(Debug, Clone, PartialEq)]
struct Check;

/// Words in the same control as the box, so that a click on them counts as well. `more` is said more quietly.
pub fn check(id: impl Into<String>, words: &str, more: &str, ticked: bool) -> View {
    let mut parts = vec![text(words)];
    if !more.is_empty() {
        parts.push(text(more).soft());
    }
    View::of(id, Kit::CheckBox, Check)
        .name(words)
        .checked(ticked)
        .children(parts)
}

impl Control for Check {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.check;
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Center),
            height: Some(Len::Px(sizes.row)),
            gap: Some(Len::Px(4.0)),
            padding: [None, None, None, Some(Len::Px(sizes.size + sizes.gap))],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let size = cx.px(cx.look.size.check.size);
        let whole = cx.rect();
        let place = Rect::new(whole.x, whole.y + (whole.height - size) / 2, size, size);
        let state = if cx.mood().disabled {
            State::Disabled
        } else {
            State::Rest
        };
        cx.surface_as(Part::Check, state, place);
        if cx.view().checked == Some(true) {
            let ink = if cx.mood().disabled {
                Paint::InkOff
            } else {
                Paint::Mark
            };
            let ink = cx.look.color(ink);
            cx.glyph("cross", cx.look.size.check.cross, ink, place);
        }
        if cx.mood().shows_focus {
            cx.focus_ring(Part::Focus, whole);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }
}
