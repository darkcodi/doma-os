//! Property sheets: tabs, a page, and OK, Cancel and Apply below.

use crate::{
    forms::{Choice, buttons, tabs},
    view::View,
};

/// The whole content of a property sheet: pages behind tabs, and the buttons below. Choosing another tab tells the app
/// [`What::Change`](crate::What::Change) with [`Value::Choice`](crate::Value::Choice) and this ID.
///
/// ```
/// use doma_toolkit::{column, sheet, sheet_buttons, text};
/// let changed = true;
/// sheet(
///     "explorer.properties",
///     0,
///     ["General", "Earlier versions"],
///     column([text("Type: Folder")]),
///     sheet_buttons("explorer.properties", changed),
/// );
/// ```
///
/// Its window is a [`WindowSpec::dialog`](crate::WindowSpec::dialog) named after the thing: "Scratch Properties".
#[track_caller]
pub fn sheet<C: Into<Choice>>(
    id: impl Into<String>,
    chosen: usize,
    pages: impl IntoIterator<Item = C>,
    page: View,
    foot: impl IntoIterator<Item = View>,
) -> View {
    crate::column([
        tabs(id, chosen, pages, page),
        buttons(foot).margins(7.0, 0.0, 0.0, 0.0),
    ])
    .paddings(7.0, 6.0, 7.0, 6.0)
    .grow()
}

/// `<id>.ok`, `<id>.cancel` and `<id>.apply`. Return is OK and Esc is Cancel. Apply can only be used while something is
/// `changed`.
#[track_caller]
pub fn sheet_buttons(id: impl Into<String>, changed: bool) -> [View; 3] {
    let id = id.into();
    [
        crate::button(format!("{id}.ok"), "OK").on_return(),
        crate::button(format!("{id}.cancel"), "Cancel").on_escape(),
        crate::button(format!("{id}.apply"), "Apply").enabled(changed),
    ]
}
