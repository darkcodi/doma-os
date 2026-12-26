//! The list of results. The keyboard stays in the field above it, and the pointer only chooses when it moves.

use doma_toolkit::{
    Align, Control, Flow, Input, InputCx, Lay, Look, Part, Point, View, What, click,
};

/// The rows and the headings between them. Tells [`What::Part`] with the number of the row that the pointer moved to.
///
/// The pointer often rests where Search opens, or where a new row appears. That says nothing about what is meant.
#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    /// Which row is in each line, from the top. A large row is in two, and a heading is none.
    pub lines: Vec<Option<usize>>,
}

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
            let height = cx.px(cx.look().size.row).max(1);
            if before.is_some_and(|before| before != now)
                && let Ok(line) = usize::try_from(at.y / height)
                && let Some(Some(row)) = self.lines.get(line)
            {
                cx.tell(What::Part(*row));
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
        Some(Part::Row)
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn interactive(&self) -> bool {
        true
    }
}
