//! Pieces of windows that Your changes, History and the confirmation prompt share.

use crate::alert::{Alert, Button};
use crate::diff::{File, Kind};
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
pub fn progress(id: impl Into<String>, name: &str, percent: u8, width: f32, look: &Look) -> View {
    let part = f32::from(percent.min(100)) / 100.0;
    row([View::new()
        .surface(Part::ProgressBar)
        .size(Len::Part(part), Len::Part(1.0))])
    .id(id)
    .role(Kit::ProgressIndicator)
    .name(name)
    .value(percent.to_string())
    .surface(Part::Progress)
    .size(width, look.size.progress.height)
    .rigid()
}

/// A window with an icon on a strip, words, and buttons at the lower right.
pub fn question(icon_name: &str, body: View, buttons: Vec<View>, look: &Look) -> View {
    let sizes = &look.size.alert;
    let [top, right, bottom, left] = sizes.body;
    stack([
        row([
            View::new()
                .surface(Part::AlertStrip)
                .width(sizes.strip)
                .rigid(),
            column([
                body.grow(),
                buttons_at_the_end(buttons, look).margins(12.0, 0.0, 0.0, 0.0),
            ])
            .paddings(top, right, bottom, left)
            .grow(),
        ])
        .align(Align::Stretch),
        row([icon(icon_name, look.size.icon)]).at(sizes.icon_left, sizes.icon_top),
    ])
}

/// Buttons in the lower right corner.
pub fn buttons_at_the_end(buttons: Vec<View>, look: &Look) -> View {
    row(buttons)
        .gap(look.size.button.between)
        .justify(Justify::End)
        .rigid()
}

/// The size of a window that asks something, inside its frame.
pub fn alert_window(alert: &Alert, look: &Look) -> WindowSpec {
    let width = look.size.alert.width - frame(look);
    WindowSpec::dialog("alert", alert.title.as_str(), "main", width)
}

/// How much of a window's size in the design is its frame.
pub fn frame(look: &Look) -> f32 {
    2.0 * (look.size.window.border + look.size.window.frame + look.size.window.well)
}

pub fn alert_view(alert: &Alert, look: &Look) -> View {
    let mut words = vec![paragraph(alert.text.as_str()).id("alert.text").strong()];
    for part in alert.more.split("\n\n").filter(|part| !part.is_empty()) {
        words.push(paragraph(part).soft());
    }
    let buttons = alert
        .buttons
        .iter()
        .map(|b| alert_button(alert, b))
        .collect();
    question(alert.icon, column(words).gap(7.0), buttons, look)
        .min_height(look.size.alert.height - frame(look))
}

fn alert_button(alert: &Alert, button: &Button) -> View {
    let view = doma_toolkit::button(alert.id(button), button.label.as_str());
    // The first focus is where `Return` is, so that both keys agree on what is safe.
    view.when(button.main, |view| view.on_return().first_focus())
}

/// The lines of a diff, file by file.
pub fn diff_view(id: &str, files: &[File], empty: &str, footer: &str, cx: &ViewCx) -> View {
    let mut lines: Vec<(Option<&File>, Kind, &str)> = Vec::new();
    for file in files {
        lines.push((Some(file), Kind::Note, ""));
        lines.extend(
            file.lines
                .iter()
                .map(|line| (None, line.kind, line.text.as_str())),
        );
    }
    let sizes = &cx.look().size.diff;
    let height = cx.look().text(Type::Diff).line;
    let list = if lines.is_empty() {
        column([paragraph(empty).id(format!("{id}.empty")).soft()])
            .padding(12.0)
            .surface(Part::Diff)
            .grow()
    } else {
        List::new(id, lines.len())
            .name("Diff")
            .row_height(height)
            .grip()
            .show(cx, |at| {
                let (file, kind, words) = lines[at];
                let (part, sign) = match kind {
                    _ if file.is_some() => (Part::DiffFile, ""),
                    Kind::Added => (Part::DiffAdded, "+ "),
                    Kind::Removed => (Part::DiffRemoved, "- "),
                    Kind::Same | Kind::Note => (Part::Diff, "  "),
                };
                let shown = match file {
                    Some(file) => file.header(),
                    None => format!("{sign}{words}"),
                };
                row([text(shown)
                    .when(kind == Kind::Note && file.is_none(), View::soft)
                    .grow()])
                .paddings(0.0, sizes.right, 0.0, sizes.left)
                .surface(part)
            })
            .surface(Part::Diff)
    };
    column([
        list,
        status_bar([label(format!("{id}.footer"), footer).grow()]),
    ])
}
