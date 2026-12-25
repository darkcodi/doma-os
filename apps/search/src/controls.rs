//! The list of results. The keyboard stays in the field above it, and the pointer only chooses when it moves.

use doma_toolkit::{
    Align, Control, Flow, Input, InputCx, Lay, Look, Part, Point, View, What, click,
};

/// The rows. Tells [`What::Part`] with the number of the row that the pointer moved to.
///
/// The pointer often rests where Search opens, or where a new row appears. That says nothing about what is meant.
#[derive(Debug, Clone, PartialEq)]
pub struct Rows;

#[derive(Default)]
struct Pointer {
    /// Where it was last, in pixels of the window.
    at: Option<Point>,
}

impl Control for Rows {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Column),
            ..Lay::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if let Input::Move { at } = input {
            let corner = cx.rect().origin();
            let now = at.offset(corner.x, corner.y);
            let before = cx.state::<Pointer>().at.replace(now);
            let height = cx.px(cx.look().size.search.row).max(1);
            if before.is_some_and(|before| before != now) && at.y >= 0 {
                cx.tell(What::Part((at.y / height) as usize));
            }
        }
        false
    }
}

/// One row. It is used by a click, and never takes the keyboard away from the field.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit;

impl Control for Hit {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Center),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::SearchRow)
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn interactive(&self) -> bool {
        true
    }
}
