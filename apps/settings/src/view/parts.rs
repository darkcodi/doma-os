//! Pieces that several pages are put together from. The names in brackets are those of `design/style.css`.

use crate::desk::{Desk, Reach};
use crate::pages::git::Tone;
use crate::pages::scope::Scope;
use doma_toolkit::{
    Choice, Kit, Len, Look, Paint, Part, Track, Value, View, ViewCx, What, buttons, check_box,
    dialog, form, glyph, icon, label, line, row, text,
};

/// What a setting says of itself that isn't the same on the owner's other computers.
pub const ONLY_HERE: &str = "Only on this computer";

/// Whether a check box, radio button or button was used.
pub fn used(what: &What) -> bool {
    matches!(what, What::Activate | What::Change(Value::Bool(_)))
}

/// A box to tick, with its words. Off and disabled while nobody knows whether it is on.
pub fn check(id: impl Into<String>, name: &str, on: Option<bool>, _: &ViewCx) -> View {
    check_box(id, name, on.unwrap_or(false)).disabled(on.is_none())
}

/// A button that opens a menu to choose from (`.mf`). The page has the menu, under the same ID.
pub fn drop_down(id: impl Into<String>, words: &str, picture: Option<&str>, cx: &ViewCx) -> View {
    let look = cx.look();
    let sizes = &look.size.drop_down;
    let pictured = picture.map(|name| icon(name, look.size.icon_small));
    let arrow = glyph("down").ink(Paint::Arrow).pinned(
        Len::Auto,
        sizes.arrow_top - 1.0,
        sizes.arrow_right - 1.0,
        Len::Auto,
    );
    row(pictured.into_iter().chain([text(words), arrow]))
        .gap(sizes.gap)
        .surface(Part::DropDown)
        .height(look.size.control)
        .paddings(0.0, sizes.right, 0.0, sizes.left)
        .rigid()
        .id(id)
        .role(Kit::ComboBox)
        .with_menu()
        .clickable()
}

/// A box around controls that belong together, with a title on its border (`.gb`).
pub fn group(title: &str, inside: impl IntoIterator<Item = View>, _: &ViewCx) -> View {
    doma_toolkit::group("", title, inside)
}

/// Labels that line up with their controls (`.lab`). The words are `width` wide.
pub fn labeled<'a>(
    width: Track,
    lines: impl IntoIterator<Item = (&'a str, View)>,
    _: &ViewCx,
) -> View {
    form(
        lines
            .into_iter()
            .map(|(words, control)| line(words, control)),
    )
    .label_width(width)
}

/// Buttons in the lower right corner (`.foot`).
pub fn foot(foot: impl IntoIterator<Item = View>, _: &ViewCx) -> View {
    buttons(foot)
}

/// A question (`.alert`): an icon on a strip, what it is about, more about it, and buttons.
pub fn alert(
    picture: &str,
    question: &str,
    more: impl IntoIterator<Item = View>,
    foot: impl IntoIterator<Item = View>,
    _: &ViewCx,
) -> View {
    let question = words("settings.question", question).strong();
    dialog(picture, std::iter::once(question).chain(more), foot)
}

/// How wide a question is, with its frame.
pub fn alert_width() -> f32 {
    Look::built_in().size.alert.width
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
    let choice = doma_toolkit::drop_down(id, Some(usize::from(here)), choices).name(words);
    let same = scope
        .is_different(desk)
        .then(|| link("settings.same-as-others", "Same as the others"));
    let line = row([text(words).soft(), choice].into_iter().chain(same))
        .gap(8.0)
        .paddings(4.0, 0.0, 0.0, 0.0)
        .rigid();
    Some(line)
}

/// A list whose rows all fit. In the design such a list has no scroll bar.
pub fn without_bar(mut list: View) -> View {
    if let Some(scroll) = &mut list.scroll {
        scroll.down = false;
    }
    list
}

/// Words that do something when they are clicked.
pub fn link(id: &str, words: &str) -> View {
    row([text(words)])
        .id(id)
        .name(words)
        .ink(Paint::Select)
        .as_link()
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
