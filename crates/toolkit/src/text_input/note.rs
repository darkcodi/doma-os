//! What is wrong with the text of a field.

use crate::{
    look::Paint,
    view::{View, Words},
};

/// The line below a field that says why its text can't be used. Keeps its room while there is nothing to say, so that
/// nothing jumps. Mark the field with [`View::invalid`](crate::View::invalid) too.
///
/// ```
/// # use doma_toolkit::*;
/// # let (name, taken) = ("Projects", true);
/// column([
///     text_field("rename.name", name).name("Name").invalid(taken),
///     field_note("rename.problem", if taken { "There is one by that name already." } else { "" }),
/// ]);
/// ```
#[track_caller]
pub fn field_note(id: impl Into<String>, words: impl Into<Words>) -> View {
    crate::label(id, words.into().to_string())
        .small()
        .ink(Paint::Warn)
        .paddings(4.0, 0.0, 0.0, 0.0)
        .height(18.0)
        .rigid()
}
