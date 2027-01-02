//! What App Permissions looks like, after `docs/images/app-isolation/cp-by-kind.png`.

use super::answers::{Small, above, answer, choices, chosen, foot as lower, table};
use super::{chooser, parts};
use crate::page::Cx;
use crate::pages::permissions::lines::{About, Line, has_things};
use crate::pages::permissions::{Dialog, KINDS, Msg, Permissions};
use doma_permission_windows::words;
use doma_permissions::Kind;
use doma_toolkit::{
    Align, Choice, Column, Columns, Event, Len, Track, Value, View, ViewCx, What, WindowSpec,
    alert, button, check_box, column, drop_down, form, label, line, named, named_with, row, text,
    text_field,
};

/// What the IDs begin with.
const ID: &str = "settings.permissions";
const WHAT: &str = "settings.permissions.what";
pub const LIST: &str = "settings.permissions.list";
pub const SEARCH: &str = "settings.permissions.search";
const OFF: &str = "settings.permissions.off";
const ADD: &str = "settings.permissions.add";
const CHANGE: &str = "settings.permissions.change";
const REMOVE: &str = "settings.permissions.remove";
const APP: &str = "settings.permissions.app";
const TYPED: &str = "settings.permissions.typed";
const PLACE: &str = "settings.permissions.place";
const FILE: &str = "settings.permissions.choose-file";
const FOLDER: &str = "settings.permissions.choose-folder";
const ANSWER: &str = "settings.permissions.answer";
const OK: &str = "settings.permissions.ok";
const CANCEL: &str = "settings.permissions.cancel";
const RESTART: &str = "settings.permissions.restart";

/// The windows of the page.
pub const DIALOG: &str = "permissions.answer";
pub const CHOOSER: &str = "permissions.choose";
pub const AGAIN: &str = "permissions.restart";

/// The names of the columns for what a line is about, and for the answer.
fn heads(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Internet => ("Address", "Answer"),
        Kind::Folders => ("Folder or file", "May"),
        Kind::Programs => ("Program", "Answer"),
        Kind::Home => ("Device", "Answer"),
        _ => ("App", "Answer"),
    }
}

fn columns(page: &Permissions) -> Columns {
    let things = has_things(page.kind);
    let (what, answer) = heads(page.kind);
    let fresh = match things {
        true => Columns::new([
            Column::new("what", what, 150.0).least(60.0),
            Column::new("app", "App", 110.0).least(40.0),
            Column::new("answer", answer, 116.0).least(40.0),
        ]),
        false => Columns::new([
            Column::new("app", what, 260.0).least(60.0),
            Column::new("answer", answer, 116.0).least(40.0),
        ]),
    };
    match &page.columns[usize::from(things)] {
        // The names differ from kind to kind, and the widths and the order stay.
        Some(own) => fresh.restored(&own.saved()),
        None => fresh,
    }
}

pub fn view(page: &Permissions, cx: &ViewCx) -> View {
    let kinds = Columns::new([Column::new("what", "What", 150.0).unsorted()]);
    let chosen = KINDS.iter().position(|kind| *kind == page.kind);
    let left = table(cx, WHAT, "What", &kinds, KINDS.len(), chosen, |at| {
        let kind = KINDS[at];
        let name = words::kind(kind);
        let cells = vec![named(words::kind_icon(kind), name, false)];
        (cells, name.to_owned())
    })
    .width(172.0)
    .rigid();
    let there = page.is_there();
    let search = row([
        text("Search:").rigid(),
        text_field(SEARCH, page.words.as_str())
            .name("Search")
            .enabled(there)
            .grow(),
    ])
    .gap(6.0)
    .rigid();
    let switch = words::switch(page.kind, &page.everywhere);
    let switch = switch.map(|(words, on)| check_box(OFF, words, on).enabled(there).rigid());
    let right = column([search, list(page, cx)].into_iter().chain(switch))
        .gap(8.0)
        .align(Align::Stretch)
        .grow();
    column([row([left, right]).gap(8.0).align(Align::Stretch).grow()])
}

fn list(page: &Permissions, cx: &ViewCx) -> View {
    let note = match (&page.gone, page.lines().is_empty()) {
        (Some(gone), _) => Some(gone.clone()),
        (None, false) => None,
        (None, true) if page.is_loading() => None,
        (None, true) if page.words.trim().is_empty() => Some("No app has an answer yet.".into()),
        (None, true) => {
            let words = words::plain(page.words.trim());
            let more = page.elsewhere().map(words::kind);
            let more = more.map(|kind| format!(" There is something under {kind}."));
            Some(format!(
                "Nothing here is called “{words}”.{}",
                more.unwrap_or_default()
            ))
        }
    };
    let columns = columns(page);
    let things = has_things(page.kind);
    let lines = page.lines();
    let list = table(
        cx,
        LIST,
        "Answers",
        &columns,
        lines.len(),
        page.selected(),
        |at| {
            let line = &lines[at];
            let said = answer(&line.answer());
            match things {
                true => {
                    let first = match &line.about {
                        About::Program(program, doma_permissions::From::YourApps)
                        | About::OpenWith(program) => {
                            named_with(page.faces.show(program, 16.0), line.what.as_str())
                        }
                        _ => named(line.icon(page.kind), line.what.as_str(), false),
                    };
                    let cells = vec![first, text(line.name.as_str()), said];
                    (cells, format!("{}, {}", line.what, line.name))
                }
                false => {
                    let icon = page.faces.show(&line.app, 16.0);
                    (
                        vec![named_with(icon, line.name.as_str()), said],
                        line.name.clone(),
                    )
                }
            }
        },
    );
    match note {
        Some(note) => doma_toolkit::stack([
            list,
            column([label("settings.permissions.note", note).soft().wrapped()])
                .align(Align::Center)
                .pinned(36.0, 24.0, 24.0, Len::Auto),
        ])
        .grow(),
        None => list.grow(),
    }
}

pub fn foot(page: &Permissions) -> Vec<View> {
    let there = page.is_there();
    let can_go = page.line().is_some_and(Line::can_go);
    vec![
        // An app that isn't isolated has no use for an answer.
        button(ADD, "Add…").enabled(there && !page.could_have().is_empty()),
        button(CHANGE, "Change…").enabled(there && page.can_change()),
        button(REMOVE, "Remove").enabled(there && can_go),
    ]
}

pub fn windows(page: &Permissions, parent: &str) -> Vec<WindowSpec> {
    let dialog = page.dialog.as_ref().map(|dialog| {
        let title = if dialog.line.is_some() {
            "Change"
        } else {
            "Add"
        };
        let icon = words::kind_icon(page.kind);
        WindowSpec::dialog(DIALOG, title, parent, 340.0).icon(icon)
    });
    let chooser = page.chooser.as_ref().map(|chooser| {
        let title = match chooser.wanted {
            crate::chooser::Wanted::Folder => "Choose a folder",
            _ => "Choose a file",
        };
        chooser::window(CHOOSER, title, DIALOG)
    });
    let again = page
        .restart()
        .map(|_| WindowSpec::alert(AGAIN, "App Permissions", parent));
    dialog.into_iter().chain(chooser).chain(again).collect()
}

pub fn window_view(page: &Permissions, window: &str, cx: &ViewCx) -> View {
    match (window, &page.dialog, &page.chooser, page.restart()) {
        (DIALOG, Some(dialog), ..) => small(page, dialog, cx),
        (CHOOSER, _, Some(chooser), _) => chooser::view(chooser, page.folders(), Vec::new(), cx),
        (AGAIN, .., Some(name)) => restart(RESTART, name),
        _ => View::new(),
    }
}

/// An app has to be started again. **Later** is where the keyboard is, because the other one costs what isn't saved.
pub fn restart(id: &str, name: &str) -> View {
    let (question, more) = words::restart(name);
    alert(
        id,
        "restart",
        question,
        more,
        [
            button(format!("{id}.now"), "Restart now"),
            button(format!("{id}.later"), "Later")
                .on_escape()
                .first_focus(),
        ],
    )
}

fn small(page: &Permissions, dialog: &Dialog, cx: &ViewCx) -> View {
    let said = page.choices().into_iter().map(|said| said.words());
    let said: Vec<&'static str> = said.collect();
    let (what, may) = heads(page.kind);
    let (what, may) = (format!("{what}:"), format!("{may}:"));
    if let Some(own) = &dialog.line {
        return Small {
            id: ID,
            what: has_things(page.kind).then_some((&what, &own.what)),
            app: &own.name,
            answer: &may,
            said,
            chosen: dialog.answer,
            problem: dialog.problem.as_deref(),
        }
        .show(cx);
    }
    let answers = choices(ANSWER, "Answer", &said, dialog.answer);
    let mut lines = Vec::new();
    let apps = page.could_have().into_iter();
    let apps = apps.map(|app| Choice::new(app.name));
    let apps = drop_down(APP, dialog.app, apps).unchosen("Choose an app");
    lines.push(line("App:", apps.width(Len::Part(1.0))));
    match page.kind {
        Kind::Folders => {
            let place = dialog.place.as_ref();
            let words = match place {
                Some((path, _)) => page.folders().short(path),
                None => "Nothing chosen yet".into(),
            };
            let place = label(PLACE, words::plain(&words)).cut_middle();
            let buttons = row([
                button(FILE, "Choose file…"),
                button(FOLDER, "Choose folder…"),
            ])
            .gap(cx.look().size.button.between);
            lines.push(line(above(&what), column([place, buttons]).gap(6.0)));
        }
        kind if has_things(kind) => {
            let field = text_field(TYPED, dialog.typed.as_str()).invalid(dialog.problem.is_some());
            lines.push(line(what.as_str(), field));
        }
        _ => {}
    }
    lines.push(line(above(&may), answers));
    let problem = dialog.problem.as_deref();
    let problem = problem.map(|why| parts::warning("settings.permissions.problem", why));
    let buttons = lower(
        cx,
        [
            button(OK, "OK").on_return().enabled(page.is_complete()),
            button(CANCEL, "Cancel").on_escape(),
        ],
    );
    let lines = form(lines).label_width(Track::Fit);
    column([lines].into_iter().chain(problem).chain([buttons]))
        .gap(12.0)
        .padding(12.0)
}

pub fn event(page: &mut Permissions, event: &Event, cx: &mut Cx<Msg>) {
    match event.window.as_str() {
        CHOOSER => {
            match chooser::event(page.chooser.as_mut(), event) {
                Some(chooser::Done::Close) => page.chooser = None,
                Some(chooser::Done::Up) => page.up(cx),
                Some(chooser::Done::Choose(path)) => page.pick(&path, cx),
                None => {}
            }
            return;
        }
        AGAIN => {
            match (event.id.as_str(), &event.what) {
                ("settings.permissions.restart.now", What::Activate) => {
                    page.answer_restart(true, cx);
                }
                ("settings.permissions.restart.later", What::Activate) | ("", What::Close) => {
                    page.answer_restart(false, cx);
                }
                _ => {}
            }
            return;
        }
        DIALOG => return small_event(page, event, cx),
        _ => {}
    }
    match (event.id.as_str(), &event.what) {
        (WHAT, What::Select(selection)) => {
            if let Some(kind) = selection.single().and_then(|at| KINDS.get(at)) {
                page.choose_kind(*kind);
            }
        }
        (WHAT, What::Typed(typed)) => {
            let at = KINDS.iter().position(|kind| *kind == page.kind);
            let found = typed.find(at, KINDS.len(), |at| words::kind(KINDS[at]));
            if let Some(at) = found {
                page.choose_kind(KINDS[at]);
            }
        }
        (LIST, What::Select(selection)) => page.select(selection),
        (LIST, What::Open(at)) => {
            page.select(&doma_toolkit::Selection::one(*at));
            page.open_app(cx);
        }
        (LIST, What::Typed(typed)) => {
            let things = has_things(page.kind);
            let lines = page.lines();
            let found = typed.find(page.selected(), lines.len(), |at| match things {
                true => &lines[at].what,
                false => &lines[at].name,
            });
            if let Some(at) = found {
                page.select(&doma_toolkit::Selection::one(at));
                cx.reveal(LIST, at);
            }
        }
        (LIST, What::Columns(columns)) => page.set_columns(columns.clone()),
        (SEARCH, What::Change(Value::Text(words))) => page.search(words.clone(), cx),
        (SEARCH, What::Cancel) => page.search(String::new(), cx),
        (OFF, What::Change(Value::Bool(off))) => page.turn_off(*off, cx),
        (ADD, What::Activate) => page.add(),
        (CHANGE, What::Activate) => page.change(cx),
        (REMOVE, What::Activate) => page.remove(cx),
        _ => {}
    }
}

fn small_event(page: &mut Permissions, event: &Event, cx: &mut Cx<Msg>) {
    let Some(dialog) = &mut page.dialog else {
        return;
    };
    match (event.id.as_str(), &event.what) {
        (APP, What::Change(Value::Choice(at))) => dialog.app = Some(*at),
        (TYPED, What::Change(Value::Text(typed))) => {
            dialog.typed = typed.clone();
            dialog.problem = None;
        }
        (FILE, What::Activate) => page.browse(false, cx),
        (FOLDER, What::Activate) => page.browse(true, cx),
        (OK, What::Activate) => page.finish(cx),
        (CANCEL, What::Activate) | ("", What::Close) => page.close_dialog(),
        _ => {
            if let Some(at) = chosen(ID, event) {
                dialog.answer = at;
            }
        }
    }
}
