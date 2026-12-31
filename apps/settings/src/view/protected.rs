//! What Protected files looks like, after `docs/images/security-options/protected-files.png`.

use super::answers::table;
use super::{chooser, parts};
use crate::page::{Cx, WINDOW};
use crate::pages::protected::{Msg, ProtectedFiles};
use doma_protected_windows::picker::{self, Done};
use doma_protected_windows::who;
use doma_toolkit::{
    Align, Column, Columns, Event, Len, Selection, Value, View, ViewCx, What, WindowSpec, button,
    check_box, column, icon, label, link, named, paragraph, row, spacer, text,
};

pub const LIST: &str = "settings.protected-files.list";
pub const ON: &str = "settings.protected-files.on";
const ADD: &str = "settings.protected-files.add";
const ALLOW: &str = "settings.protected-files.allow";
const REMOVE: &str = "settings.protected-files.remove";
const REFUSED: &str = "settings.protected-files.refused";
const SAYS: &str = "settings.protected-files.says";
/// The boxes in both small windows.
const WHO: &str = "settings.protected-files.who";
const HIDDEN: &str = "settings.protected-files.hidden";
const OK: &str = "settings.protected-files.ok";
const CANCEL: &str = "settings.protected-files.cancel";

/// The windows of the page.
const CHOOSER: &str = "protected-files.choose";
const ADDING: &str = "protected-files.add";
const PROGRAMS: &str = "protected-files.programs";
const PICKER: &str = "protected-files.pick";

fn columns(page: &ProtectedFiles) -> Columns {
    let fresh = Columns::new([
        Column::new("what", "What", 150.0).least(60.0).unsorted(),
        Column::new("where", "Where", 214.0).least(60.0).unsorted(),
        Column::growing("who", "Only these may open it", 150.0)
            .least(60.0)
            .unsorted(),
    ]);
    match &page.columns {
        Some(own) => fresh.restored(&own.saved()),
        None => fresh,
    }
}

pub fn view(page: &ProtectedFiles, cx: &ViewCx) -> View {
    let rows = page.rows();
    let on = page.is_on();
    let columns = columns(page).fit(cx, LIST);
    let list = table(
        cx,
        LIST,
        "Protected files",
        &columns,
        rows.len(),
        page.at(),
        |at| {
            let line = &rows[at];
            let who = match on {
                true => line.who(),
                false => "every program".into(),
            };
            let cells = vec![
                named(line.icon.as_str(), line.name.as_str(), false),
                text(line.place.as_str()).cut_middle(),
                text(who),
            ];
            (cells, line.name.clone())
        },
    )
    .first_focus()
    .grow();
    let list = match &page.gone {
        Some(gone) if rows.is_empty() => doma_toolkit::stack([
            list,
            column([label("settings.protected-files.gone", gone.as_str())
                .soft()
                .wrapped()])
            .align(Align::Center)
            .pinned(36.0, 24.0, 24.0, Len::Auto),
        ])
        .grow(),
        _ => list,
    };
    let there = page.is_there();
    let line = page.row();
    // One of the usual things stays on the list, so that it can come back.
    let words = match line.is_some_and(|line| !line.is_protected) {
        true => "Protect",
        false => "Remove",
    };
    let buttons = row([
        button(ADD, "Add folder…").enabled(there),
        button(ALLOW, "Allow a program…").enabled(there && line.is_some()),
        button(REMOVE, words).enabled(there && line.is_some()),
        spacer(),
        check_box(ON, "Protect these files", on && page.state.is_some()).enabled(there),
    ])
    .gap(cx.look().size.button.between)
    .align(Align::Center)
    .rigid();
    column([list, buttons])
        .gap(8.0)
        .align(Align::Stretch)
        .grow()
}

/// What this is for, or what is wrong.
pub fn foot(page: &ProtectedFiles) -> Vec<View> {
    let state = page.state.as_ref();
    let trouble = state.map(|state| state.trouble.as_str());
    let of_line = page.row().map(|line| line.trouble.as_str());
    let trouble = page
        .gone
        .as_deref()
        .filter(|_| !page.rows().is_empty())
        .or(trouble.filter(|words| !words.is_empty()))
        .or(of_line.filter(|words| !words.is_empty()));
    let says = |words: &str| label(SAYS, words).wrapped();
    let refused = || link(REFUSED, "Show what was refused");
    let (picture, words) = match (trouble, page.is_on()) {
        (Some(trouble), _) => ("warning", column([says(trouble)])),
        (None, false) => (
            "info",
            column([
                says("Every program can open all of this now."),
                row([refused(), spacer()]),
            ]),
        ),
        (None, true) => (
            "info",
            column([
                says("All other programs are refused, also Claude Code, Codex and cargo."),
                row([text("Your projects stay open."), refused(), spacer()]).gap(8.0),
            ]),
        ),
    };
    vec![
        icon(picture, 16.0).rigid(),
        words.gap(3.0).width(440.0).rigid(),
    ]
}

pub fn windows(page: &ProtectedFiles) -> Vec<WindowSpec> {
    let chooser = page
        .chooser
        .as_ref()
        .map(|_| chooser::window(CHOOSER, "Add folder", WINDOW));
    let adding = page.adding.as_ref().map(|adding| {
        let (title, icon) = match adding.is_file {
            true => ("Protect a file", "file"),
            false => ("Add folder", "folder"),
        };
        WindowSpec::dialog(ADDING, title, WINDOW, picker::WIDE).icon(icon)
    });
    let programs = page.who().map(|(line, _)| {
        WindowSpec::dialog(PROGRAMS, line.name.as_str(), WINDOW, picker::WIDE)
            .icon(line.icon.as_str())
    });
    let picker = page.picker.as_ref().map(|_| {
        let parent = match (&adding, &programs) {
            (Some(_), _) => ADDING,
            (None, Some(_)) => PROGRAMS,
            (None, None) => WINDOW,
        };
        WindowSpec::dialog(PICKER, picker::TITLE, parent, picker::WIDE).icon("programs")
    });
    [chooser, adding, programs, picker]
        .into_iter()
        .flatten()
        .collect()
}

pub fn window_view(page: &ProtectedFiles, window: &str, cx: &ViewCx) -> View {
    match window {
        CHOOSER => page.chooser.as_ref().map(|own| {
            let hidden = check_box(HIDDEN, "Show hidden folders", own.is_showing_hidden());
            chooser::view(own, page.folders(), vec![hidden], cx)
        }),
        ADDING => page.adding.as_ref().map(|adding| {
            let buttons = [
                button(ALLOW, "Allow a program…"),
                spacer(),
                button(OK, "OK").on_return(),
                button(CANCEL, "Cancel").on_escape(),
            ];
            let about = who::about(&adding.folder, adding.is_file);
            small(about, &adding.who, true, &adding.note, buttons, cx)
        }),
        PROGRAMS => page.who().map(|(line, who)| {
            let buttons = [
                button(ALLOW, "Allow a program…"),
                spacer(),
                button(CANCEL, "Close").on_return().on_escape(),
            ];
            let open = match line.is_protected {
                true => "",
                false => "It isn't protected now, so every program can open it.",
            };
            let about = who::about(&line.id, line.is_file);
            small(about, &who, line.is_protected, open, buttons, cx)
        }),
        PICKER => page.picker.as_ref().map(|own| own.view(page.apps(), cx)),
        _ => None,
    }
    .unwrap_or_default()
}

/// Who may open one thing, with a box for each.
fn small(
    about: String,
    who: &doma_protected_windows::Who,
    enabled: bool,
    note: &str,
    buttons: impl IntoIterator<Item = View>,
    cx: &ViewCx,
) -> View {
    let list = who
        .view(WHO, enabled)
        .height(cx.look().size.row * 8.0)
        .rigid();
    let note = (!note.is_empty()).then(|| parts::words("settings.protected-files.open", note));
    let buttons = row(buttons).gap(cx.look().size.button.between).rigid();
    column(
        [paragraph(about).rigid(), list]
            .into_iter()
            .chain(note)
            .chain([buttons]),
    )
    .gap(10.0)
    .padding(12.0)
}

pub fn event(page: &mut ProtectedFiles, event: &Event, cx: &mut Cx<Msg>) {
    match event.window.as_str() {
        CHOOSER => {
            if let (HIDDEN, What::Change(Value::Bool(hidden))) = (event.id.as_str(), &event.what) {
                return page.show_hidden(*hidden, cx);
            }
            match chooser::event(page.chooser.as_mut(), event) {
                Some(chooser::Done::Close) => page.chooser = None,
                Some(chooser::Done::Up) => page.up(cx),
                Some(chooser::Done::Choose(path)) => page.pick(&path, cx),
                None => {}
            }
        }
        PICKER => {
            let apps = page.apps_shared();
            let Some(own) = &mut page.picker else { return };
            match own.event(&event.id, &event.what, apps.as_deref()) {
                Done::Look(turn, wanted) => page.look(turn, wanted, cx),
                Done::Taken(seen) => page.take(seen, cx),
                Done::Closed => page.picker = None,
                Done::Nothing => {}
            }
        }
        ADDING => match (event.id.as_str(), &event.what) {
            (ALLOW, What::Activate) => page.allow(cx),
            (OK, What::Activate) => page.add(cx),
            (CANCEL, What::Activate) | ("", What::Close) => page.adding = None,
            _ => {
                if let Some(adding) = &mut page.adding {
                    adding.who.event(WHO, event);
                }
            }
        },
        PROGRAMS => match (event.id.as_str(), &event.what) {
            (ALLOW, What::Activate) => page.allow(cx),
            (CANCEL, What::Activate) | ("", What::Close) => page.open = None,
            _ => {
                let who = page.who().map(|(_, who)| who);
                if let Some(mut who) = who
                    && who.event(WHO, event)
                {
                    page.tick(&who, cx);
                }
            }
        },
        _ => match (event.id.as_str(), &event.what) {
            (LIST, What::Select(selection)) => page.select(selection),
            (LIST, What::Open(at)) => {
                page.select(&Selection::one(*at));
                page.show_programs();
            }
            (LIST, What::Typed(typed)) => {
                let rows = page.rows();
                let found = typed.find(page.at(), rows.len(), |at| &rows[at].name);
                if let Some(at) = found {
                    page.select(&Selection::one(at));
                    cx.reveal(LIST, at);
                }
            }
            (LIST, What::Columns(columns)) => page.columns = Some(columns.clone()),
            (ON, What::Change(Value::Bool(on))) => page.turn(*on, cx),
            (ADD, What::Activate) => page.browse(cx),
            (ALLOW, What::Activate) => page.allow(cx),
            (REMOVE, What::Activate) => page.remove(cx),
            (REFUSED, What::Activate) => page.show_refused(cx),
            _ => {}
        },
    }
}
