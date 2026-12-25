//! Pieces of a window that Software and Updates share.

use doma_toolkit::{
    Control, Input, InputCx, Key, Kit, Paint, View, What, alert, button, icon, label, progress, row,
};
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// This icon if the look has it, or else the other one.
pub fn known<'a>(name: &'a str, other: &'a str) -> &'a str {
    static NAMES: OnceLock<BTreeSet<&'static str>> = OnceLock::new();
    let names = NAMES.get_or_init(|| doma_look::icon_names().collect());
    if names.contains(name) { name } else { other }
}

/// Something is wrong with the whole window.
pub fn trouble_bar(id: &str, trouble: &str, again: &str, again_text: &str) -> View {
    row([
        icon("warn", 16.0),
        label(id, trouble).wrapped().ink(Paint::Warn).grow(),
        button(again, again_text),
    ])
    .gap(8.0)
    .paddings(9.0, 10.0, 0.0, 10.0)
    .rigid()
}

/// The question that comes before every change during a visit.
pub fn keep_version(version: &str, can_confirm: bool) -> View {
    let (heading, more) = crate::words::earlier_version(version);
    alert(
        "alert",
        "history",
        heading,
        more,
        [
            button("alert.cancel", "Cancel").on_escape(),
            button("alert.keep-this-version", "Keep this version")
                .enabled(can_confirm)
                .on_return(),
        ],
    )
}

/// How far something is, in percent. Without a number, the bar stays empty.
pub fn percent(id: &str, name: &str, percent: Option<u8>) -> View {
    progress(id, name, percent.map(|percent| f64::from(percent) / 100.0))
        .width(120.0)
        .rigid()
}

/// Around a search field and the list of what it finds. The arrow keys walk through the list while the field has the
/// keyboard: they arrive as [`What::Key`] with this ID.
pub fn walk(id: &str, name: &str, content: View) -> View {
    View::of(id, Kit::Group, Walk)
        .name(name)
        .child(content.grow())
}

#[derive(Debug, PartialEq)]
struct Walk;

impl Control for Walk {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let Input::Key(press) = input else {
            return false;
        };
        let walks = matches!(press.key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);
        if walks && press.mods.is_none() {
            cx.tell(What::Key(press.clone()));
        }
        walks && press.mods.is_none()
    }
}

/// The beginning of a text that is too long for its place, up to the end of a word.
pub fn shorten(text: &str, most: usize) -> String {
    let Some((end, _)) = text.char_indices().nth(most) else {
        return text.trim_end().into();
    };
    let cut = text[..end].rfind(char::is_whitespace).unwrap_or(end);
    format!(
        "{}\u{2026}",
        text[..cut].trim_end_matches([' ', ',', '.', ';', ':', '\n'])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_end_after_a_word() {
        assert_eq!(shorten("One two. ", 20), "One two.");
        assert_eq!(shorten("One two, three four", 9), "One two\u{2026}");
        assert_eq!(shorten("Einundzwanzigstes", 4), "Einu\u{2026}");
        assert_eq!(
            shorten("\u{e4}\u{f6}\u{fc} \u{e4}\u{f6}\u{fc}", 5),
            "\u{e4}\u{f6}\u{fc}\u{2026}"
        );
    }
}
