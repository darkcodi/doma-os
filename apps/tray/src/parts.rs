//! Pieces of windows that Your changes, History and the confirmation prompt share.

use crate::alert::{Alert, Button, Choice};
use doma_toolkit::*;

/// *You are looking at …*, with the two ways out. `app` begins the IDs: `tray.return` and `tray.keep`.
pub fn visit_bar(app: &str, title: &str, enabled: bool) -> View {
    let words = RichText::new().plain("You are looking at ").strong(title);
    row([
        row([rich(format!("{app}.visiting"), words)
            .wrapped()
            .value(title)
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

/// What would change, one line each. A few lines stand there as they are, and more of them scroll.
pub fn lines(id: &str, name: &str, items: &[Item], most: usize, cx: &ViewCx) -> View {
    let look = cx.look();
    let side = look.size.list.item_padding;
    let line = |at: usize| {
        let item = &items[at];
        row([text(item.text.as_str())
            .when(item.strong, View::strong)
            .grow()])
        .paddings(0.0, side, 0.0, side)
        .name(item.text.as_str())
        .when(!item.key.is_empty(), |view| {
            view.profile_key(item.key.as_str())
        })
    };
    let few = items.len() <= most;
    let list = if few {
        let lines = (0..items.len()).map(|at| line(at).height(look.size.row).role(Kit::ListItem));
        column(lines)
            .id(id)
            .name(name)
            .role(Kit::List)
            .paddings(4.0, 0.0, 4.0, 0.0)
    } else {
        List::new(id, items.len()).name(name).show(cx, line)
    };
    // The design leaves 4 pixels above and below the lines, beside the border.
    let height = items.len().min(most) as f32 * look.size.row + if few { 10.0 } else { 2.0 };
    list.surface(Part::Sunk).height(height).share(0.0).rigid()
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
