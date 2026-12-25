//! How this window puts the toolkit's controls together.

use doma_toolkit::*;

/// A box around controls that belong together, with its title on the border.
#[track_caller]
pub fn group(id: &str, title: impl Into<String>, inside: impl IntoIterator<Item = View>) -> View {
    doma_toolkit::group(id, title, inside).gap(8.0)
}

/// Wide enough for the longest label of a form in this window.
const LABELS: f32 = 92.0;

/// Labels at the left and their controls beside them.
#[track_caller]
pub fn form(lines: impl IntoIterator<Item = (&'static str, View)>) -> View {
    doma_toolkit::form(
        lines
            .into_iter()
            .map(|(words, control)| line(words, control)),
    )
    .label_width(Track::Is(LABELS.into()))
}

/// How far something is. Without a number, the words beside it say what is going on.
#[track_caller]
pub fn progress(id: &str, name: &str, percent: Option<u8>) -> View {
    doma_toolkit::progress(
        id,
        name,
        percent.map(|percent| f64::from(percent.min(100)) / 100.0),
    )
}

/// A plain color behind something.
#[track_caller]
pub fn fill(paint: Paint) -> View {
    View::of("", Role::None, Fill(paint))
}

#[derive(Debug, PartialEq)]
struct Fill(Paint);

impl Control for Fill {
    fn draw(&self, cx: &mut DrawCx) {
        let color = cx.color(self.0);
        let place = cx.rect();
        cx.fill(place, color);
    }
}
