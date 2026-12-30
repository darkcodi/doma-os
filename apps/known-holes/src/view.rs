//! How the window looks: a list, what is known about the chosen one below it, and what to do with it.

use crate::app::KnownHoles;
use doma_known_holes::{Entry, Item, words};
use doma_lookout::balloon::clean;
use doma_toolkit::*;
use jiff::civil::Date;
use std::path::Path;

pub const MAIN: &str = "known-holes";
pub const TROUBLE: &str = "known-holes.trouble";
pub const LIST: &str = "holes.list";

/// So many letters of a paragraph from the list, and so many paragraphs.
const LETTERS: usize = 700;
const PARAGRAPHS: usize = 8;

pub fn spec() -> WindowSpec {
    let [width, height] = Look::built_in().size.open.known_holes;
    WindowSpec::new(MAIN, "Known holes", width, height)
        .icon("shield-warning")
        .min_size(460.0, 390.0)
}

pub fn columns() -> Columns {
    let sizes = &Look::built_in().size.known_holes;
    Columns::new([
        Column::new("package", "Package", sizes.package).unsorted(),
        Column::growing("what", "What is wrong", sizes.what).unsorted(),
        Column::new("fixed", "Fixed in", sizes.fixed).unsorted(),
        Column::new("project", "Project", sizes.project).unsorted(),
    ])
}

/// `today`, `yesterday`, `28 December`
fn day(day: Date, today: Date) -> String {
    match day {
        _ if day >= today => "today".into(),
        _ if today.yesterday().ok() == Some(day) => "yesterday".into(),
        _ if day.year() == today.year() => day.strftime("%-d %B").to_string(),
        _ => day.strftime("%-d %B %Y").to_string(),
    }
}

pub fn main(app: &KnownHoles, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.known_holes;
    let report = app.report.as_ref();
    let as_of = report.and_then(|report| report.as_of);
    let count = report.map_or(0, |report| report.found.ignored.len());
    let rows = app.rows().count();
    let intro = row([
        icon("shield-warning", 32.0),
        paragraph(
            "Doma compares the packages in your projects with the public list of holes. It can't tell whether a program uses the \
             broken part.",
        )
        .min_width(0.0)
        .grow(),
    ])
    .gap(12.0)
    .align(Align::Center)
    .rigid();
    let content = match (rows, as_of) {
        (0, None) => empty(
            "holes.empty",
            "Doma hasn't looked yet",
            "It does that a few minutes after you sign in.",
        )
        .surface(Part::Sunk)
        .grow(),
        (0, Some(_)) => empty(
            "holes.empty",
            "No known hole",
            "No package in your projects is on the list.",
        )
        .surface(Part::Sunk)
        .grow(),
        _ => column([
            list(app, cx),
            column([about(app, cx)]).height(sizes.about).rigid(),
        ])
        .gap(8.0)
        .min_height(0.0)
        .grow(),
    };
    let chosen = app.chosen();
    let is_ignored = chosen.is_some_and(|(_, is_ignored)| is_ignored);
    let act = |id: &str, words: &str| button(id, words).disabled(chosen.is_none());
    let acts = row([
        check_box(
            "holes.ignored",
            format!("Show ignored ones ({count})"),
            app.shows_ignored,
        )
        .disabled(count == 0 && !app.shows_ignored),
        spacer(),
        act("holes.page", "Open the page"),
        act("holes.copy", "Copy for the agent"),
        act(
            "holes.ignore",
            if is_ignored {
                "Warn again"
            } else {
                "Ignore this one"
            },
        ),
    ])
    .gap(6.0)
    .align(Align::Center)
    .rigid();
    let list_from = match as_of {
        Some(as_of) => format!("The list is from {}.", day(as_of, cx.now().date())),
        None => String::new(),
    };
    let bottom = row([
        check_box("holes.daily", "Look once a day", app.daily.unwrap_or(true))
            .disabled(app.daily.is_none()),
        text(list_from).soft().id("holes.as-of").cut_end().grow(),
        button(
            "holes.now",
            if app.is_looking {
                "Looking..."
            } else {
                "Look now"
            },
        )
        .disabled(app.is_looking),
        button("holes.close", "Close").on_escape(),
    ])
    .gap(10.0)
    .align(Align::Center)
    .rigid();
    column([intro, content, acts, separator(), bottom])
        .gap(9.0)
        .padding(11.0)
}

pub fn row_menu(app: &KnownHoles) -> Vec<MenuItem> {
    let Some((_, is_ignored)) = app.chosen() else {
        return Vec::new();
    };
    let ignore = if is_ignored {
        "Warn again"
    } else {
        "Ignore this one"
    };
    vec![
        MenuItem::new("holes.page", "Open the page").bold(),
        MenuItem::new("holes.copy", "Copy for the agent"),
        MenuItem::line(),
        MenuItem::new("holes.ignore", ignore),
    ]
}

fn list(app: &KnownHoles, cx: &ViewCx) -> View {
    let columns = app.columns.fit(cx, LIST);
    let rows: Vec<(&Item, bool)> = app.rows().collect();
    List::new(LIST, rows.len())
        .name("Known holes")
        .columns(&columns)
        .selection(&Selection::maybe(app.chosen_at()))
        .menu_on_rows()
        .show(cx, |at| {
            let (item, is_ignored) = rows[at];
            let pale = |view: View| if is_ignored { view.soft() } else { view };
            let what = words::plain_title(&item.first().title, clean);
            let projects = words::projects(item, clean);
            let fixed = item.fixed.as_deref().unwrap_or("Not yet");
            columns
                .row(
                    cx,
                    [
                        pale(item_name(words::version(item))),
                        pale(text(what.as_str()).tooltip(what.as_str())).cut_end(),
                        pale(text(fixed)).cut_end(),
                        pale(text(projects.as_str())).cut_end(),
                    ],
                )
                .id(format!("holes.row.{}", item.package.name))
                .name(words::version(item))
                .value(format!("{what}, {projects}"))
                .with_menu()
        })
        .bar_when_needed()
        .first_focus()
        .surface(Part::Sunk)
        .grow()
}

/// Everything about the chosen one.
fn about(app: &KnownHoles, cx: &ViewCx) -> View {
    let mut parts = Vec::new();
    if let Some((item, _)) = app.chosen() {
        let today = cx.now().date();
        for entry in &item.entries {
            parts.extend(one(entry, today));
        }
        let home = std::env::home_dir().unwrap_or_default();
        for lock in &item.locks {
            parts.push(paragraph(format!("In {}", short(lock, &home))).soft());
        }
    }
    scroll("holes.about", column(parts).gap(4.0).padding(8.0))
        .bar_when_needed()
        .surface(Part::Sunk)
}

fn one(entry: &Entry, today: Date) -> Vec<View> {
    let from = match entry.published {
        Some(published) => format!("{}, from {}", entry.id, day(published, today)),
        None => entry.id.clone(),
    };
    let mut parts = vec![
        paragraph(words::plain_title(&entry.title, clean))
            .text(Type::Strong)
            .role(Role::None),
        paragraph(from).soft(),
    ];
    parts.extend(
        paragraphs(&entry.details)
            .into_iter()
            .take(PARAGRAPHS)
            .map(paragraph),
    );
    parts.push(gap(4.0));
    parts
}

/// The text of an entry has a few signs of Markdown. Each point of a list is a paragraph of its own here.
fn paragraphs(text: &str) -> Vec<String> {
    let mut paragraphs = vec![String::new()];
    for line in text.lines() {
        let line = line.trim();
        let is_point = line.starts_with("- ") || line.starts_with("* ");
        if line.is_empty() || is_point {
            paragraphs.push(String::new());
        }
        let line = line
            .trim_start_matches(['#', '*', '-', ' '])
            .replace('`', "");
        let last = paragraphs.last_mut().expect("there is always one");
        *last = format!("{last} {}{line}", if is_point { "• " } else { "" });
    }
    let paragraphs = paragraphs.iter().map(|text| clean(text, LETTERS));
    paragraphs.filter(|text| !text.is_empty()).collect()
}

fn short(path: &Path, home: &Path) -> String {
    let path = match path.strip_prefix(home) {
        Ok(rest) if home != Path::new("") => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    };
    clean(&path, 500)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_of_an_entry_reads_like_text() {
        let text = "# Impact\n\nAffected versions of `zbus`\nstop reading:\n\n- One, with a\n  second line\n- Two\u{202e}\n\n\n";
        assert_eq!(
            paragraphs(text),
            [
                "Impact",
                "Affected versions of zbus stop reading:",
                "• One, with a second line",
                "• Two?"
            ]
        );
        assert_eq!(paragraphs(""), Vec::<String>::new());
    }
}
