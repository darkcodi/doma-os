//! What Starts by Itself looks like: a list on each tab, where the selected one is, and one button for it.

use super::answers::table;
use super::parts;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::starts::{AWAY, Msg, Starts};
use crate::words;
use doma_toolkit::{
    Align, Column, Columns, Event, Len, Value, View, ViewCx, What, button, check_box, column,
    label, named, paragraph, row, spacer, text,
};

const AWAY_LIST: &str = "settings.starts.away";
pub const ALLOWED_LIST: &str = "settings.starts.allowed";
const ON: &str = "settings.starts.on";
const ALLOW: &str = "settings.starts.allow";
const PUT_AWAY: &str = "settings.starts.put-away";
const SHOW: &str = "settings.starts.show";

fn columns(page: &Starts, tab: usize) -> Columns {
    let last = match tab {
        AWAY => "Put away",
        _ => "Allowed",
    };
    let fresh = Columns::new([
        Column::growing("name", "Name", 150.0)
            .least(60.0)
            .unsorted(),
        Column::new("about", "What", 176.0).least(40.0).unsorted(),
        Column::new("when", last, 96.0).least(40.0).unsorted(),
    ]);
    match &page.columns[tab] {
        Some(own) => fresh.restored(&own.saved()),
        None => fresh,
    }
}

pub fn view(page: &Starts, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
    let intro = match tab {
        AWAY => {
            "Nobody has declared these, so they were put away at the start of the computer. Allow what you know. It starts from the next sign-in on."
        }
        _ => {
            "These may start by themselves from your home folder. If one of them changes, it is put away at the next start."
        }
    };
    let on = Starts::is_on(desk);
    let mut parts = vec![paragraph(intro).rigid(), list(page, tab, desk, cx)];
    parts.push(about(page, tab));
    if tab == AWAY {
        let switch = check_box(ON, "Put away what isn't declared", on)
            .enabled(desk.setup().is_some())
            .rigid();
        let note = Starts::note(desk).map(|note| label("settings.starts.note", note).soft());
        parts.push(
            row([switch, spacer()].into_iter().chain(note))
                .align(Align::Center)
                .rigid(),
        );
    }
    column(parts).gap(8.0).align(Align::Stretch).grow()
}

fn list(page: &Starts, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
    let (on, now) = (Starts::is_on(desk), desk.now());
    let lines = page.lines(tab);
    let (id, name) = match tab {
        AWAY => (AWAY_LIST, "Put away"),
        _ => (ALLOWED_LIST, "Allowed"),
    };
    let columns = columns(page, tab).fit(cx, id);
    let list = table(
        cx,
        id,
        name,
        &columns,
        lines.len(),
        page.selected(tab),
        |at| {
            let line = &lines[at];
            let icon = match (tab, &line.failed) {
                (AWAY, None) => "shield-on",
                (AWAY, Some(_)) => "shield-warning",
                _ => "file",
            };
            let cells = vec![
                named(icon, line.name.as_str(), false),
                text(line.about.as_str()),
                text(words::day(&line.when, &now).unwrap_or_default()),
            ];
            (cells, line.name.clone())
        },
    );
    let trouble = page.list.as_ref().is_some_and(|list| list.trouble);
    let note = match (&page.gone, &page.list) {
        (Some(gone), _) => Some(gone.as_str()),
        (None, None) => None,
        (None, Some(_)) if tab == AWAY && trouble => {
            Some("Nobody could look at the last start of the computer. Restart to try again.")
        }
        (None, Some(_)) if !lines.is_empty() => None,
        (None, Some(_)) if !on => Some("Nobody looks at what starts by itself."),
        (None, Some(_)) if tab == AWAY => Some("Nothing is put away."),
        (None, Some(_)) => Some("Nothing starts by itself from your home folder."),
    };
    match note {
        Some(note) => doma_toolkit::stack([
            list,
            column([label("settings.starts.empty", note).soft().wrapped()])
                .align(Align::Center)
                .pinned(36.0, 24.0, 24.0, Len::Auto),
        ])
        .grow(),
        None => list.grow(),
    }
}

/// Where the selected one is, and what can be done with it.
fn about(page: &Starts, tab: usize) -> View {
    let line = page.line(tab);
    let path = line.map_or(String::new(), |line| match line.more {
        0 => line.path.clone(),
        1 => format!("{} and 1 more file", line.path),
        more => format!("{} and {more} more files", line.path),
    });
    let words = match line {
        Some(line) if line.failed.is_some() => parts::warning(
            "settings.starts.path",
            "It couldn't be put away, and still starts.",
        ),
        Some(line) if line.changed && tab == AWAY => {
            label("settings.starts.path", format!("{path}, changed")).cut_middle()
        }
        _ => label("settings.starts.path", path).cut_middle(),
    };
    let (id, name) = match tab {
        AWAY => (ALLOW, "Allow"),
        _ => (PUT_AWAY, "Put away"),
    };
    row([
        words.grow(),
        button(SHOW, "Show it").enabled(line.is_some()),
        button(id, name).enabled(line.is_some() && !page.busy),
    ])
    .gap(6.0)
    .align(Align::Center)
    .rigid()
}

pub fn event(page: &mut Starts, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    match (event.id.as_str(), &event.what) {
        (ON, What::Change(Value::Bool(on))) => Starts::turn(*on, desk, cx),
        (ALLOW | PUT_AWAY, What::Activate) => page.act(cx),
        (SHOW, What::Activate) => page.show_file(cx),
        (id @ (AWAY_LIST | ALLOWED_LIST), what) => {
            let tab = usize::from(id == ALLOWED_LIST);
            match what {
                What::Select(selection) => page.select(tab, selection),
                What::Columns(columns) => page.columns[tab] = Some(columns.clone()),
                What::Open(at) => {
                    page.select(tab, &doma_toolkit::Selection::one(*at));
                    page.show_file(cx);
                }
                What::Typed(typed) => {
                    let lines = page.lines(tab);
                    let found = typed.find(page.selected(tab), lines.len(), |at| &lines[at].name);
                    if let Some(at) = found {
                        page.select(tab, &doma_toolkit::Selection::one(at));
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}
