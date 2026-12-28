//! Pieces that several pages are put together from.

use crate::desk::Desk;
use crate::pages::git::Tone;
use crate::service::FaultKind;
use doma_toolkit::{Align, Paint, Track, View, button, form, label, line, link, row};

/// The link to the window with the changes.
pub const CHANGES: &str = "settings.changes";
/// The button beside what didn't work.
pub const TRY_AGAIN: &str = "settings.try-again";

/// How many changes aren't in a commit, with the way to them. `None` if there are none, or if nobody knows yet.
pub fn uncommitted(desk: &Desk) -> Option<View> {
    let words = match desk.uncommitted()? {
        0 => return None,
        1 => "1 change is not committed".into(),
        n => format!("{n} changes are not committed"),
    };
    Some(link(CHANGES, words).align_self(Align::Center))
}

/// The line that says what didn't work.
pub fn trouble(desk: &Desk) -> Option<View> {
    let trouble = desk.trouble()?;
    let again = trouble.kind == FaultKind::Gone || desk.setup().is_none();
    let again = again.then(|| button(TRY_AGAIN, "Try again"));
    let line = row([warning("settings.trouble", &trouble.text).grow()]
        .into_iter()
        .chain(again))
    .gap(9.0)
    .rigid();
    Some(line)
}

/// Labels that line up with their controls. The words are `width` wide.
pub fn labeled<'a>(width: Track, lines: impl IntoIterator<Item = (&'a str, View)>) -> View {
    let lines = lines.into_iter();
    form(lines.map(|(words, control)| line(words, control))).label_width(width)
}

/// Text that can be longer than its place, on as many lines as it needs.
pub fn words(id: impl Into<String>, words: impl Into<String>) -> View {
    label(id, words).wrapped()
}

/// Words in the color of a warning.
pub fn warning(id: &str, warning: &str) -> View {
    words(id, warning).ink(Paint::Warn)
}

/// The color for how a line is meant.
pub fn tone(line: View, tone: Tone) -> View {
    match tone {
        Tone::Good => line.ink(Paint::Yes),
        Tone::Plain => line.soft(),
        Tone::Warning => line.ink(Paint::Warn),
    }
}

/// The icon of an app, or the one for any app: most in nixpkgs have none in the look.
pub fn app_icon(name: &str) -> &str {
    let known = doma_look::icon_names().any(|n| n == name);
    if known { name } else { "app" }
}
