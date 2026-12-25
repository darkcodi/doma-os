//! What the three pages look like, and which control does what. Every word and every state comes from the models.

pub(super) mod bluetooth;
pub(super) mod displays;
pub(super) mod wifi;

use doma_toolkit::{Kit, Part, View, ViewCx, button, buttons, column, paragraph, row};

use super::Button;

/// Buttons in the lower right corner.
fn foot(own: Vec<Button>) -> View {
    buttons(own.into_iter().map(|own| {
        let view = button(own.id, own.text).enabled(own.enabled);
        if own.default { view.on_return() } else { view }
    }))
}

/// Words where a list would be, and a button to try again if that makes sense.
fn instead(id: &str, words: String, again: Option<&str>, cx: &ViewCx) -> View {
    let gap = cx.look().size.settings.gap;
    let again = again.map(|id| row([button(id, "Try again")]));
    column(
        [paragraph(words).id(id).role(Kit::Label).soft()]
            .into_iter()
            .chain(again),
    )
    .gap(gap)
    .padding(gap)
    .surface(Part::Sunk)
    .grow()
}

/// The distance between the parts of a group box.
fn inner_gap(cx: &ViewCx) -> f32 {
    cx.look().size.settings.gap - 1.0
}
