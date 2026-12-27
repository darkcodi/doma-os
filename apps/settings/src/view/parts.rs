//! Pieces that several pages are put together from.

use crate::desk::{Desk, Reach};
use crate::pages::git::Tone;
use crate::pages::scope::Scope;
use crate::service::FaultKind;
use doma_toolkit::{
    Align, Choice, Paint, Track, Value, View, What, button, drop_down, form, label, line, link,
    row, text,
};

/// What a setting says of itself that isn't the same on the owner's other computers.
pub const ONLY_HERE: &str = "Only on this computer";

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

/// **Changes here count**, below a page that has the choice. `None` with a single computer.
pub fn scope(key: &str, scope: &Scope, desk: &Desk) -> Option<View> {
    if !scope.shows(desk) {
        return None;
    }
    let here = scope.reach(desk) == Reach::Here;
    let choices = [
        Choice::new("For all my computers").id("settings.scope.all"),
        Choice::new("Only on this computer").id("settings.scope.here"),
    ];
    let words = "Changes here count";
    let id = format!("settings.scope.{key}");
    let choice = drop_down(id, Some(usize::from(here)), choices)
        .name(words)
        .width(168.0);
    let same = scope
        .is_different(desk)
        .then(|| link("settings.same-as-others", "Same as the others"));
    let same = same.map(|link| link.align_self(Align::Center).rigid());
    // In a narrow window, the menu gives way to the words.
    let line = row([text(words).rigid(), choice].into_iter().chain(same))
        .gap(8.0)
        .rigid();
    Some(line)
}

/// What was chosen there.
pub fn scope_choice(id: &str, what: &What) -> Option<Reach> {
    if !id.starts_with("settings.scope.") {
        return None;
    }
    match what {
        What::Change(Value::Choice(0)) => Some(Reach::All),
        What::Change(Value::Choice(1)) => Some(Reach::Here),
        _ => None,
    }
}

/// The icon of an app, or the one for any app: most in nixpkgs have none in the look.
pub fn app_icon(name: &str) -> &str {
    let known = doma_look::icon_names().any(|n| n == name);
    if known { name } else { "app" }
}
