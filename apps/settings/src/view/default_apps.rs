//! What Default Programs looks like, after option 1A of the choice of 1 January 2027.

use super::answers::table;
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::default_apps::{ASK, DefaultApps, FILES, GROUPS, Group, Msg, Now};
use doma_taskbar::installed::Opener;
use doma_taskbar::model::apps::Icon;
use doma_taskbar::open_with::{self, app_icon};
use doma_toolkit::{
    Align, Choice, Column, Columns, Event, Selection, Track, Value, View, ViewCx, What, WindowSpec,
    button, check_box, column, drop_down, form, line, named, paragraph, row, spacer, text,
};

pub const LIST: &str = "settings.default-apps.files";
const CHANGE: &str = "settings.default-apps.change";
const ASKS: &str = "settings.default-apps.ask";
/// The window with the list of programs.
pub const OPEN_WITH: &str = "default-apps.open-with";

pub fn view(page: &DefaultApps, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
    match tab {
        FILES => files(page, desk, cx),
        _ => programs(page, desk),
    }
}

fn programs(page: &DefaultApps, desk: &Desk) -> View {
    let fields = GROUPS.iter().map(|group| {
        line(
            format!("{}:", group.name).as_str(),
            field(page, group, desk),
        )
    });
    let words = "Ask me when an app wants to change one of these";
    let asks = check_box(ASKS, words, DefaultApps::asks(desk))
        .enabled(desk.setup().is_some())
        .profile_key(ASK);
    column([
        paragraph("Choose the app that opens each of these.").rigid(),
        form(fields)
            .label_width(Track::Is(96.0.into()))
            .gap(8.0)
            .line_gap(7.0)
            .rigid(),
        asks.rigid(),
    ])
}

fn field(page: &DefaultApps, group: &Group, desk: &Desk) -> View {
    let now = page.now(group, desk);
    let apps = page.choices(group, desk);
    let at = match &now {
        Now::App(id) => apps.iter().position(|app| app.app.id == *id),
        _ => None,
    };
    let words = match &now {
        Now::Unknown => String::new(),
        Now::None => "None".into(),
        Now::Several => "Several programs".into(),
        Now::App(id) => page.name_of(id),
    };
    let choices = apps.into_iter().map(|app| choice(page, app));
    drop_down(group.id(), at, choices)
        .unchosen(words.as_str())
        .value(words)
        .enabled(page.is_ready(desk))
        .grow()
}

fn choice(page: &DefaultApps, app: &Opener) -> Choice {
    let choice = Choice::new(app.app.name.as_str());
    match &app.app.icon {
        Icon::Look(name) => choice.icon(name.as_str()),
        Icon::File(file) => match page.pictures.get(file) {
            Some(picture) => choice.picture(picture),
            None => choice.icon("app"),
        },
    }
}

fn columns(page: &DefaultApps) -> Columns {
    let fresh = Columns::new([
        Column::new("kind", "Kind", 168.0).least(60.0).unsorted(),
        Column::new("ending", "Ending or link", 104.0)
            .least(40.0)
            .unsorted(),
        Column::growing("app", "Opens with", 120.0)
            .least(60.0)
            .unsorted(),
    ]);
    match &page.columns {
        Some(own) => fresh.restored(&own.saved()),
        None => fresh,
    }
}

fn files(page: &DefaultApps, desk: &Desk, cx: &ViewCx) -> View {
    let rows = page.rows();
    let columns = columns(page).fit(cx, LIST);
    let list = table(
        cx,
        LIST,
        "Files and links",
        &columns,
        rows.len(),
        page.at(),
        |at| {
            let line = &rows[at];
            let app = match &line.app {
                Some(id) => row([
                    match page.app(id) {
                        Some(app) => app_icon(&app.app.icon, 16.0, &page.pictures),
                        None => doma_toolkit::icon("app", 16.0),
                    },
                    text(page.name_of(id)).cut_end().grow(),
                ])
                .gap(4.0)
                .align(Align::Center),
                None => text(""),
            };
            let cells = vec![
                named(line.icon(), line.name.as_str(), false),
                text(line.ending.as_str()),
                app,
            ];
            (cells, line.name.clone())
        },
    );
    let can_change = page.is_ready(desk) && page.at().is_some();
    column([
        list.grow(),
        row([spacer(), button(CHANGE, "Change…").enabled(can_change)]).rigid(),
    ])
    .align(Align::Stretch)
    .grow()
}

pub fn windows(page: &DefaultApps) -> Vec<WindowSpec> {
    let window = page.question.as_ref().map(|_| {
        WindowSpec::dialog(OPEN_WITH, open_with::TITLE, WINDOW, open_with::WIDE).icon("programs")
    });
    window.into_iter().collect()
}

pub fn open_with(page: &DefaultApps, cx: &ViewCx) -> View {
    let Some(question) = &page.question else {
        return View::new();
    };
    let what = in_a_sentence(&question.row.name);
    open_with::view(
        &what,
        &question.programs,
        question.chosen,
        None,
        &page.pictures,
        cx,
    )
}

/// `text files`, but `PNG pictures`, `Claude links` and `E-mail addresses`.
fn in_a_sentence(name: &str) -> String {
    let small = ["Web", "Text", "Folders", "Files", "Phone", "Icons", "Logs"];
    let first = name.split(' ').next().unwrap_or_default();
    match small.contains(&first) {
        true => name[..1].to_lowercase() + &name[1..],
        false => name.to_owned(),
    }
}

pub fn event(page: &mut DefaultApps, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    if event.window == OPEN_WITH {
        return question_event(page, event, desk, cx);
    }
    match (event.id.as_str(), &event.what) {
        (ASKS, What::Change(Value::Bool(on))) => DefaultApps::set_asks(*on, desk, cx),
        (LIST, What::Select(selection)) => page.select(selection),
        (LIST, What::Open(at)) => {
            page.select(&Selection::one(*at));
            page.change(desk);
        }
        (LIST, What::Columns(columns)) => page.columns = Some(columns.clone()),
        (LIST, What::Typed(typed)) => {
            let rows = page.rows();
            if let Some(at) = typed.find(page.at(), rows.len(), |at| &rows[at].name) {
                page.select(&Selection::one(at));
                cx.reveal(LIST, at);
            }
        }
        (CHANGE, What::Activate) => page.change(desk),
        (id, What::Change(Value::Choice(at))) => {
            if let Some(group) = GROUPS.iter().find(|group| group.id() == id) {
                page.choose(group, *at, desk, cx);
            }
        }
        _ => {}
    }
}

fn question_event(page: &mut DefaultApps, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    let Some(question) = &mut page.question else {
        return;
    };
    match (event.id.as_str(), &event.what) {
        (open_with::LIST, What::Select(selection)) => question.chosen = selection.single(),
        (open_with::LIST, What::Open(at)) => {
            question.chosen = Some(*at);
            page.answer(desk, cx);
        }
        (open_with::LIST, What::Typed(typed)) => {
            let programs = &question.programs;
            let name = |at: usize| programs[at].name.as_str();
            if let Some(at) = typed.find(question.chosen, programs.len(), name) {
                question.chosen = Some(at);
                cx.reveal_in(OPEN_WITH, open_with::LIST, at);
            }
        }
        (open_with::OK, What::Activate) => page.answer(desk, cx),
        (open_with::CANCEL, What::Activate) | ("", What::Close) => page.question = None,
        (open_with::SOFTWARE, What::Activate) => {
            page.question = None;
            cx.open("software", Vec::new());
        }
        _ => {}
    }
}
