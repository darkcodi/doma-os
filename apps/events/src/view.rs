//! How the windows look: those of the Event Viewer of Windows 2000.

use crate::app::{Dialog, FROM, TO, Viewer};
use crate::journal::End;
use crate::line::{Kind, Line, Log};
use doma_toolkit::*;
use jiff::tz::TimeZone;

pub const MAIN: &str = "main";
pub const DIALOG: &str = "dialog";
pub const CHOOSER: &str = "chooser";
pub const TROUBLE: &str = "trouble";
pub const TREE: &str = "events.tree";
pub const LIST: &str = "events.list";
/// A row of the list, with its number behind.
pub const ROW: &str = "events.line.";
/// The box that opens one.
pub const FOLD: &str = "events.fold.";

pub fn spec() -> WindowSpec {
    let [width, height] = Look::built_in().size.open.events;
    WindowSpec::new(MAIN, "Event Viewer", width, height).min_size(480.0, 240.0)
}

pub fn dialog_spec(dialog: Dialog) -> WindowSpec {
    let sizes = &Look::built_in().size.events;
    let (title, width) = match dialog {
        Dialog::Properties => ("Event Properties", sizes.row),
        Dialog::Filter => ("Filter", sizes.filter),
        Dialog::Help => ("Copy for Help", sizes.help),
    };
    WindowSpec::dialog(DIALOG, title, MAIN, width)
}

/// Only the date sorts: the journal is read from one end or the other, and never as a whole.
pub fn columns() -> Columns {
    let sizes = &Look::built_in().size.events;
    let column = |id: &str, title: &str, width: f32| Column::new(id, title, width);
    Columns::new([
        column("type", "Type", sizes.kind).unsorted(),
        column("date", "Date", sizes.date),
        column("time", "Time", sizes.time).unsorted(),
        column("source", "Source", sizes.source).unsorted(),
        Column::growing("message", "Message", sizes.message).unsorted(),
    ])
}

/// `3,812`
fn number(count: usize) -> String {
    let digits = count.to_string();
    let mut number = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            number.push(',');
        }
        number.push(digit);
    }
    number
}

pub fn events(count: usize) -> String {
    match count {
        1 => "1 event".into(),
        _ => format!("{} events", number(count)),
    }
}

/// One line of the file that **Save** writes.
pub fn as_row(line: &Line, zone: &TimeZone) -> String {
    let when = line.when(zone).strftime("%Y-%m-%d\t%H:%M:%S").to_string();
    let (kind, log) = (line.kind.word(), line.log.word());
    format!("{kind}\t{when}\t{}\t{log}\t{}", line.source, line.text)
}

/// What **Copy** puts on the clipboard.
pub fn as_text(line: &Line, zone: &TimeZone) -> String {
    let when = line.when(zone);
    let facts = [
        ("Type", line.kind.word().to_owned()),
        ("Date", when.strftime("%Y-%m-%d").to_string()),
        ("Time", when.strftime("%H:%M:%S").to_string()),
        ("Source", line.source.clone()),
        ("Log", line.log.word().to_owned()),
    ];
    let facts: String = facts
        .iter()
        .map(|(name, value)| format!("{name}: {value}\n"))
        .collect();
    format!("{facts}Description:\n{}\n", line.text)
}

// --- The window ---------------------------------------------------------------------------------------------------------

pub fn main(app: &Viewer, cx: &ViewCx) -> View {
    let gap = cx.look().size.events.gap;
    let list = column(strip(app, cx).into_iter().chain([list(app, cx).grow()]));
    column([
        menus(app),
        tools(app),
        row([tree(cx, app.log), doma_toolkit::gap(gap), list.grow()])
            .align(Align::Stretch)
            .grow(),
        status(app, cx),
    ])
}

fn menus(app: &Viewer) -> View {
    let none = app.line().is_none();
    menu_bar([
        Menu::new(
            "events.menu.action",
            "Action",
            [
                MenuItem::new("events.properties", "Properties")
                    .keys("Alt+Return")
                    .disabled(none),
                MenuItem::new("events.copy", "Copy")
                    .keys("Ctrl+C")
                    .disabled(none),
                MenuItem::line(),
                MenuItem::new("events.save", "Save as..."),
                MenuItem::new("events.help", "Copy for help..."),
                MenuItem::line(),
                MenuItem::new("events.quit", "Close").keys("Alt+W"),
            ],
        ),
        Menu::new(
            "events.menu.view",
            "View",
            [
                MenuItem::new("events.filter", "Filter...").keys("Ctrl+F"),
                MenuItem::new("events.show-all", "Show all")
                    .disabled(app.filter == Default::default()),
                MenuItem::line(),
                MenuItem::new("events.fold", "One row for the same line").checked(app.folds),
                MenuItem::line(),
                MenuItem::new("events.refresh", "Refresh").keys("F5"),
            ],
        ),
        Menu::help("events"),
    ])
}

/// What a right-click on a row offers.
pub fn row_menu(app: &Viewer) -> Vec<MenuItem> {
    let row = app.row.and_then(|row| Some((row, app.rows.all.get(row)?)));
    let (Some((at, row)), Some(line)) = (row, app.line()) else {
        return Vec::new();
    };
    let mut items = vec![MenuItem::new("events.properties", "Properties").bold()];
    if let Some(open) = row.open {
        let words = if open {
            "Show as one row"
        } else {
            "Show all of them"
        };
        items.push(MenuItem::new(format!("{FOLD}{at}"), words));
    }
    items.push(MenuItem::new("events.copy", "Copy"));
    items.push(MenuItem::line());
    let only = format!("Only events from {}", line.source);
    items.push(MenuItem::new("events.only-source", only).disabled(app.filter.source.is_some()));
    items.push(MenuItem::new("events.help", "Copy for help..."));
    items
}

fn tools(app: &Viewer) -> View {
    tool_bar([
        tool("events.properties", "properties")
            .words("Properties")
            .disabled(app.line().is_none()),
        tool("events.filter", "eye")
            .words("Filter")
            .on(app.filter != Default::default()),
        tool("events.save", "save").words("Save"),
        tool_line(),
        tool("events.refresh", "refresh").tip("Refresh"),
    ])
}

/// The rows of the tree. The first one is all logs together.
pub fn places() -> Vec<Option<Log>> {
    std::iter::once(None).chain(Log::ALL.map(Some)).collect()
}

fn tree(cx: &ViewCx, log: Option<Log>) -> View {
    let places = places();
    let (rows, branches) = tree_rows(
        [None],
        |place| place.is_none().then(|| Log::ALL.map(Some).to_vec()),
        |_| true,
    );
    List::new(TREE, rows.len())
        .name("Logs")
        .selection(&Selection::maybe(
            places.iter().position(|place| *place == log),
        ))
        .tree(&branches)
        .show(cx, |at| {
            let (picture, name) = match rows[at] {
                None => ("computer", "This computer"),
                Some(log) => ("text", log.word()),
            };
            named(picture, name, false).id(format!(
                "events.log.{}",
                name.to_lowercase().replace(' ', "-")
            ))
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .width(cx.look().size.events.tree)
        .share(0.0)
        .rigid()
}

/// What one has to know about the list: that something isn't in it.
fn strip(app: &Viewer, cx: &ViewCx) -> Vec<View> {
    let [above, left] = cx.look().size.events.strip;
    let strip = |parts: Vec<View>| {
        row(parts)
            .gap(6.0)
            .surface(Part::Tip)
            .paddings(above, left, above, left)
            .margins(0.0, 0.0, cx.look().size.events.gap, 0.0)
            .rigid()
    };
    let mut strips = Vec::new();
    if !app.is_whole {
        let words = "This is only what your own programs have written, because the rest is for administrators.";
        strips.push(strip(vec![paragraph(words).id("events.only-own").grow()]));
    }
    if let Some(unit) = &app.filter.unit {
        let words = format!("Only the lines of the service {}.", unit.name);
        strips.push(strip(vec![
            paragraph(words).id("events.only-service").grow(),
            link("events.show-all", "Show all").rigid(),
        ]));
    }
    if let Some(page) = app
        .page
        .as_ref()
        .filter(|page| !app.reading && (page.end == End::Late || app.has_stopped()))
    {
        let reached = page
            .reached
            .and_then(|at| jiff::Timestamp::from_microsecond(at).ok());
        let reached = reached.map(|at| at.to_zoned_datetime(cx.now().time_zone().clone()));
        let reached = reached.map(|at| at.strftime("%A, %-d %B, %H:%M").to_string());
        let reached = reached.unwrap_or_else(|| "the beginning".into());
        let words = match page.end {
            End::Late => format!("The search has stopped after 4 seconds, at {reached}."),
            _ => format!("The same line fills everything to {reached}."),
        };
        strips.push(strip(vec![
            paragraph(words).id("events.stopped").grow(),
            link("events.go-on", "Search on").rigid(),
        ]));
    }
    strips
}

fn list(app: &Viewer, cx: &ViewCx) -> View {
    if app.rows.all.is_empty() {
        let (what, more) = match &app.page {
            None => ("Reading the journal...", ""),
            Some(_) if app.reading => ("Searching...", ""),
            Some(_) if app.filter != Default::default() => ("Nothing fits the filter", ""),
            Some(_) => ("Nothing in here", ""),
        };
        return empty("events.empty", what, more).surface(Part::Sunk);
    }
    let columns = app.columns.fit(cx, LIST);
    let zone = cx.now().time_zone();
    let mut last = 0;
    let list = List::new(LIST, app.rows.all.len())
        .name("Events")
        .columns(&columns)
        .selection(&Selection::maybe(app.row))
        .menu_on_rows()
        .show(cx, |at| {
            last = last.max(at);
            let (row_, line) = (&app.rows.all[at], &app.lines[app.rows.all[at].lines.start]);
            let when = line.when(zone);
            let mut message = vec![text(line.text.as_str()).cut_end().grow()];
            if let Some(open) = row_.open {
                message.insert(0, fold_box(format!("{FOLD}{at}"), open));
                if !open {
                    message.push(
                        text(format!("{} times", number(row_.lines.len())))
                            .soft()
                            .rigid(),
                    );
                }
            }
            columns
                .row(
                    cx,
                    [
                        named(line.kind.icon(), line.kind.word(), false),
                        text(when.strftime("%Y-%m-%d").to_string()),
                        text(when.strftime("%H:%M:%S").to_string()),
                        text(line.source.as_str()).cut_end(),
                        row(message).gap(5.0).align(Align::Center),
                    ],
                )
                .id(format!("{ROW}{at}"))
                .name(line.text.as_str())
                .value(line.kind.word())
                .with_menu()
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .first_focus();
    app.shows(last);
    list
}

fn status(app: &Viewer, cx: &ViewCx) -> View {
    let count = events(app.lines.len());
    let words = match (&app.note, &app.page) {
        (Some(note), _) => note.clone(),
        (_, None) => "Reading...".into(),
        _ if app.has_more() => {
            let last = app.lines.last().map(|line| line.when(cx.now().time_zone()));
            let last = last.map(|at| at.strftime(", to %-d %B, %H:%M").to_string());
            let last = last.unwrap_or_default();
            // Otherwise, the line above the list says how it goes on.
            let is_easy =
                app.page.as_ref().is_some_and(|page| page.end == End::Full) && !app.has_stopped();
            let more = if is_easy {
                ". More come when you scroll"
            } else {
                ""
            };
            format!("{count} so far{last}{more}")
        }
        _ => count,
    };
    let words = label("events.status", words).cut_end().busy(app.reading);
    let is_filtered = app.filter != Default::default();
    let filter = is_filtered.then(|| label("events.filtered", "Filtered"));
    status_bar([words].into_iter().chain(filter))
}

// --- Dialogs ------------------------------------------------------------------------------------------------------------

/// The chosen line alone, with arrows to the one above and below it.
pub fn properties(app: &Viewer, cx: &ViewCx) -> View {
    let (Some(line), Some(at)) = (app.line(), app.row) else {
        return View::new();
    };
    let arrow = |id: &str, icon: &str, tip: &str| icon_button(id, icon, "").compact().tooltip(tip);
    let arrows = column([
        arrow("events.above", "arrow-up", "The one above").disabled(at == 0),
        arrow("events.below", "arrow-down", "The one below").disabled(at + 1 >= app.rows.all.len()),
        arrow("events.copy", "copy", "Copy"),
    ])
    .gap(4.0)
    .rigid();
    let zone = cx.now().time_zone();
    let when = line.when(zone);
    let (date, time) = (
        when.strftime("%A, %-d %B %Y").to_string(),
        when.strftime("%H:%M:%S").to_string(),
    );
    let kind = match line.said {
        Some(said) => format!(
            "{}. The kernel says {}, but it is harmless",
            line.kind.word(),
            said.word()
        ),
        None => line.kind.word().into(),
    };
    let lines = app.rows.all[at].lines.clone();
    let times = lines.len();
    let ends = [
        app.lines[lines.start].when(zone),
        app.lines[lines.end - 1].when(zone),
    ];
    let (first, last) = if ends[0] < ends[1] {
        (&ends[0], &ends[1])
    } else {
        (&ends[1], &ends[0])
    };
    let same = format!(
        "{} times, from {} to {}",
        number(times),
        first.strftime("%H:%M:%S"),
        last.strftime("%H:%M:%S")
    );
    let mut known = vec![
        ("Date:", date.as_str()),
        ("Time:", time.as_str()),
        ("Type:", kind.as_str()),
        ("Source:", line.source.as_str()),
        ("Log:", line.log.word()),
    ];
    if times > 1 {
        known.push(("Written:", &same));
    }
    let description = long_text("events.description", line.text.as_str())
        .name("Description")
        .wrapped()
        .height(cx.look().size.events.description);
    let page = column([
        row([facts(known).id("events.facts").grow(), arrows]).align(Align::Start),
        column([
            text("Description:").margins(0.0, 0.0, 2.0, 0.0),
            description,
        ]),
    ])
    .gap(9.0);
    let foot = [
        button("events.help", "Copy for help..."),
        button("events.close-dialog", "Close")
            .on_return()
            .on_escape(),
    ];
    sheet("events.sheet", 0, ["Event"], page, foot)
}

pub fn filter(app: &Viewer) -> View {
    let sizes = &Look::built_in().size.events;
    let filter = &app.filter;
    let kinds = Kind::ALL.map(|kind| {
        let at = kind as usize;
        let words = ["Errors", "Warnings", "Information"][at];
        row([
            icon(kind.icon(), 16.0),
            check_box(format!("events.kind.{at}"), words, filter.kinds[at]),
        ])
        .gap(6.0)
        .align(Align::Center)
    });
    let sources = std::iter::once("All".to_owned()).chain(app.sources.iter().cloned());
    let source = filter.source.as_ref();
    let chosen = source.map_or(Some(0), |source| {
        app.sources
            .iter()
            .position(|one| one == source)
            .map(|at| at + 1)
    });
    let page = column([
        group("events.kinds", "Types", [column(kinds).gap(4.0)]),
        form([
            line(
                "Source:",
                drop_down("events.source", chosen, sources)
                    .unchosen(source.map_or("", String::as_str))
                    .width(sizes.field),
            ),
            line(
                "Contains:",
                search_field("events.contains", filter.words.as_str())
                    .first_focus()
                    .width(sizes.field),
            ),
            line(
                "From:",
                drop_down("events.from", Some(filter.from), FROM).width(sizes.field),
            ),
            line(
                "To:",
                drop_down("events.to", Some(filter.to), TO).width(sizes.field),
            ),
        ])
        .label_width(Track::Fit),
    ])
    .gap(10.0);
    let foot = [
        button("events.show-all", "Show all").disabled(*filter == Default::default()),
        button("events.close-dialog", "OK").on_return().on_escape(),
    ];
    sheet("events.filter-sheet", 0, ["Filter"], page, foot)
}

/// The one button for whoever helps: it shows what would be copied, and says what isn't in it.
pub fn help(app: &Viewer) -> View {
    let height = Look::built_in().size.events.text;
    let choices = app.abouts.iter().map(|about| about.words());
    let about = drop_down("events.about-what", Some(app.about), choices);
    let made = app.help.as_ref().and_then(|help| help.as_ref().ok());
    let shown = match &app.help {
        Some(Ok(help)) => long_text("events.text", help.text.as_str())
            .wrapped()
            .name("Text")
            .height(height),
        Some(Err(why)) => empty("events.text", "The journal can't be read", why.as_str())
            .surface(Part::Sunk)
            .height(height),
        None => empty("events.text", "Reading the journal...", "")
            .surface(Part::Sunk)
            .height(height),
    };
    let left_out = made.map_or("", |help| help.left_out.as_str());
    let mut notes = vec![
        paragraph(left_out).id("events.left-out"),
        note(
            "The same name always has the same number. Look through the text all the same: only you know what else is private in it.",
        ),
    ];
    if made.is_some_and(|help| help.misses_networks) {
        let words = "The names of your networks couldn't be asked for, so look for them, too.";
        notes.push(
            paragraph(words)
                .id("events.misses-networks")
                .ink(Paint::Warn),
        );
    }
    let content = [
        paragraph("Give this text to whoever helps you. Nothing is sent from here."),
        form([line("About:", about)])
            .label_width(Track::Fit)
            .margins(8.0, 0.0, 8.0, 0.0),
        shown,
        row([text("Left out:").strong(), column(notes).gap(2.0).grow()])
            .align(Align::Start)
            .gap(6.0)
            .margins(8.0, 0.0, 0.0, 0.0),
    ];
    let count = made.map(|help| help.text.lines().count());
    let count = count.map_or(String::new(), |count| format!("{} lines", number(count)));
    let foot = [
        text(count).soft().grow(),
        button("events.save-help", "Save as file...").disabled(made.is_none()),
        button("events.close-dialog", "Cancel").on_escape(),
        button("events.copy-help", "Copy")
            .on_return()
            .disabled(made.is_none()),
    ];
    dialog("copy", content, foot)
}
