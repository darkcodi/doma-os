//! Everything that is typed into: fields for text, passwords, numbers and shortcuts, texts of many lines, and texts that
//! can only be read and copied, such as a diff.
//!
//! All of them share one way of editing: [`edit`] knows keys, the mouse, the clipboard and input methods, [`sheet`] knows
//! where every letter is, [`history`] takes changes back, and [`paint`] draws the lines that show.

mod area;
mod book;
mod edit;
mod field;
mod history;
mod keys;
mod note;
mod number;
mod paint;
mod paper;
mod seek;
mod sheet;

pub use area::{LongText, diff_view, long_text, text_area};
pub use field::{
    Field, FieldKind, keys_field, number_field, password_field, search_field, text_field,
};
pub use note::field_note;
pub use number::Number;
pub use paper::{Letters, Paper, Prepared, paper};

use crate::{control::InputCx, geometry::Rect};

/// The app is about to complete what was typed in the field with this key.
pub(crate) fn will_complete(memory: &mut crate::memory::Memory, key: u64) {
    memory.state::<edit::Edit>(key).completes = true;
}

/// Scrolls a text of many lines until the cursor shows. A field of one line does that when it is drawn.
fn keep_in_view(port: Rect, caret: Rect, rules: edit::Rules, cx: &mut InputCx) {
    let Some(scrolled) = cx.scrolled.filter(|_| rules.lines) else {
        return;
    };
    let (x, y) = (scrolled.at.x - port.x, scrolled.at.y - port.y);
    // With the room around the text at its edges.
    cx.reveal(caret.translate(x, y).inset(-cx.px(3.0)));
}
