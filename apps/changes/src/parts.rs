//! Pieces of windows that Your changes, History and the confirmation prompt share.

use crate::alert::{Alert, Button, Choice};
use crate::words::{breakable, short};
use doma_toolkit::*;

/// The room that the two buttons of [`visit_bar`] and everything around them take from its words.
const BESIDE_VISIT: f32 = 236.0;

/// About how wide a letter is.
const LETTER: f32 = 6.6;

/// *You are looking at …*, with the two ways out. `app` begins the IDs: `changes.return` and `changes.keep`.
pub fn visit_bar(app: &str, title: &str, enabled: bool, cx: &ViewCx) -> View {
    const BEFORE: &str = "You are looking at ";
    // Two lines are enough to know it by. Whoever wants all of it rests the pointer there.
    let letters = ((cx.window_size().0 - BESIDE_VISIT).max(0.0) / LETTER) as usize * 2;
    let shown = short(title, letters.saturating_sub(BEFORE.len()).max(12));
    let words = RichText::new().plain(BEFORE).strong(&shown);
    let cut = shown != title;
    row([
        row([rich(format!("{app}.visiting"), words)
            .wrapped()
            .value(title)
            .when(cut, |view| view.tooltip(title))
            .surface(Part::VisitingLabel)])
        .grow(),
        button(format!("{app}.return"), "Return").enabled(enabled),
        button(format!("{app}.keep"), "Keep this version").enabled(enabled),
    ])
    .gap(8.0)
    .paddings(7.0, 10.0, 7.0, 10.0)
    .surface(Part::Visiting)
    .rigid()
}

/// Something the owner should know before anything else in the window.
pub fn notice(app: &str, text: &str, again: bool) -> View {
    let mut strip = row([
        icon("warn", 16.0),
        paragraph(text).id(format!("{app}.notice")).grow(),
    ]);
    if again {
        strip = strip.child(button(format!("{app}.again"), "Try again"));
    }
    strip
        .gap(8.0)
        .paddings(7.0, 10.0, 7.0, 10.0)
        .surface(Part::Warning)
        .rigid()
}

/// How far something is. The width is its own, because text beside it changes.
pub fn how_far(id: impl Into<String>, name: &str, percent: u8, width: f32) -> View {
    progress(id, name, f64::from(percent.min(100)) / 100.0)
        .value(percent.to_string())
        .width(width)
        .rigid()
}

/// A line in [`lines`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    pub text: String,
    /// The setting it is about.
    pub key: String,
    /// What must not be missed.
    pub strong: bool,
}

/// So many changes are listed. Nobody reads more of them, and each one has to be laid out.
const LISTED: usize = 300;

/// What would change, one change after the other. A long one goes on in the next line, because it can be a command, and
/// nobody should agree to one whose end is missing. What takes more room than `most` lines scrolls.
pub fn lines(id: &str, name: &str, items: &[Item], most: usize, cx: &ViewCx) -> View {
    let look = cx.look();
    let side = look.size.list.item_padding;
    // A single line is as high as in any other list.
    let above = 3.0;
    let line = |words: View| {
        row([words.grow()])
            .min_height(look.size.row)
            .paddings(above, side, above, side)
            .role(Kit::ListItem)
            .rigid()
    };
    let shown = items.iter().take(LISTED).map(|item| {
        line(paragraph(breakable(&item.text)).when(item.strong, View::strong))
            .name(item.text.as_str())
            .when(!item.key.is_empty(), |view| {
                view.profile_key(item.key.as_str())
            })
    });
    let left_out = items.len().saturating_sub(LISTED);
    let more = (left_out > 0).then(|| line(text(format!("and {left_out} more")).strong()));
    // The design leaves 4 pixels above and below the lines, beside the border.
    scroll(id, column(shown.chain(more)).paddings(4.0, 0.0, 4.0, 0.0))
        .name(name)
        .role(Kit::List)
        .bar_when_needed()
        .surface(Part::Sunk)
        .max_height(most as f32 * look.size.row + 10.0)
        .share(0.0)
        .rigid()
}

/// The icon of an app, by its name in nixpkgs: `signal-desktop` has the one of Signal.
pub fn app_icon(app: &str) -> &'static str {
    let name = app.rsplit('.').next().unwrap_or(app);
    let first = name.split(['-', '_']).next().unwrap_or(name);
    let known = |name: &str| doma_look::icon_names().find(|icon| *icon == name);
    known(name).or_else(|| known(first)).unwrap_or("app")
}

/// How much of a window's size in the design is its frame.
pub fn frame(look: &Look) -> f32 {
    2.0 * (look.size.window.border + look.size.window.frame + look.size.window.well)
}

pub fn alert_view(alert: &Alert) -> View {
    let mut words = vec![paragraph(alert.text.as_str()).id("alert.question").strong()];
    for (at, part) in alert
        .more
        .split("\n\n")
        .filter(|part| !part.is_empty())
        .enumerate()
    {
        let id = if at == 0 { "alert.more" } else { "" };
        words.push(paragraph(part).id(id).soft().margins(7.0, 0.0, 0.0, 0.0));
    }
    let buttons = alert.buttons.iter().map(|b| alert_button(alert, b));
    dialog(alert.icon, words, buttons)
        .id("alert")
        .name(alert.text.as_str())
        .role(Kit::AlertDialog)
}

fn alert_button(alert: &Alert, own: &Button) -> View {
    let view = button(alert.id(own), own.label.as_str());
    // The first focus is where `Return` is, so that both keys agree on what is safe.
    view.when(own.main, |view| view.on_return().first_focus())
        .when(own.choice == Choice::Nothing, View::on_escape)
}

/// The window with a diff: the lines, and what it is a diff of.
pub fn diff_window(diff: &str, empty: &str, footer: &str) -> View {
    let lines = if diff.is_empty() {
        column([paragraph(empty).id("diff.empty").soft()])
            .padding(12.0)
            .surface(Part::Diff)
            .grow()
    } else {
        diff_view("diff.lines", diff)
    };
    column([lines, status_bar([label("diff.footer", footer).grow()])])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_have_an_icon() {
        for (app, icon) in [
            ("blender", "blender"),
            ("signal-desktop", "signal"),
            ("obs-studio", "obs"),
            ("kdePackages.kdenlive", "kdenlive"),
            ("something-nobody-drew", "app"),
            ("", "app"),
        ] {
            assert_eq!(app_icon(app), icon, "{app}");
        }
    }
}
