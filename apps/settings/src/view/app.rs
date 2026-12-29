//! What the properties of an app look like, after `props-internet.png`, `props-folders.png`, `props-programs.png` and `app-page.png` in
//! `docs/images/app-isolation`.

use super::answers::{Small, answer, chosen, table};
use super::permissions::restart;
use super::program;
use super::{chooser, parts};
use crate::page::Cx;
use crate::pages::app::{
    AGAIN, CHOOSER, LIST as LISTS, Msg, OF, Properties, Rights, Row, SMALL, Sheet, Tab, Trial,
};
use crate::pages::permissions::lines::About;
use doma_permission_windows::{Draft, words};
use doma_permissions::{Change, From, Kind, Level};
use doma_toolkit::{
    Align, Column, Columns, Event, Look, Selection, Track, Value, View, ViewCx, What, WindowSpec,
    button, column, drop_down, form, group, label, line, named, named_with, row, sheet,
    sheet_buttons, spacer, text, text_field,
};

const SHEET: &str = "settings.app";
const LIST: &str = "settings.app.list";
const LEVEL: &str = "settings.app.level";
const OWN: &str = "settings.app.own-programs";
const EVERYTHING: &str = "settings.app.everything";
const FORGET: &str = "settings.app.forget";
const TYPED: &str = "settings.app.address";
const ALLOW: &str = "settings.app.allow";
const DENY: &str = "settings.app.dont-allow";
const ASK: &str = "settings.app.ask-me";
const FILE: &str = "settings.app.add-file";
const FOLDER: &str = "settings.app.add-folder";
const CHANGE: &str = "settings.app.change";
const REMOVE: &str = "settings.app.remove";
const CHANGED: &str = "settings.app.line";
const RESTART: &str = "settings.app.restart";
/// All rights in one list, with the chosen one below.
const KINDS: &str = "settings.app.kinds";
const OPEN: &str = "settings.app.open";
const DONE: &str = "settings.app.done";

/// The rights on the tab Permissions, in the order of its picture.
const RIGHTS: [(Kind, &str); 8] = [
    (Kind::Internet, "Internet"),
    (Kind::Home, "Devices at home"),
    (Kind::Folders, "Your folders"),
    (Kind::Programs, "Other programs"),
    (Kind::Screen, "Screen"),
    (Kind::Clipboard, "Clipboard"),
    (Kind::Camera, "Camera"),
    (Kind::Microphone, "Microphone"),
];

/// On the tab Programs, the answers have other words.
const PROGRAMS: [(Level, &str); 3] = [
    (Level::Yes, "Allow"),
    (Level::Ask, "Ask me"),
    (Level::No, "Don't allow"),
];

/// A list with the three levels.
fn level(id: String, now: Level, there: bool, width: f32) -> View {
    let at = words::LEVELS.iter().position(|level| *level == now);
    drop_down(id, at, words::LEVELS.map(words::level))
        .enabled(there)
        .width(width)
}

fn program_level(id: String, now: Level, there: bool) -> View {
    let at = PROGRAMS.iter().position(|(level, _)| *level == now);
    drop_down(id, at, PROGRAMS.map(|(_, words)| words))
        .enabled(there)
        .width(98.0)
}

fn level_id(kind: Kind) -> String {
    format!("{LEVEL}.{}", words::kind_key(kind))
}

pub fn windows(page: &Properties) -> Vec<WindowSpec> {
    let [width, _] = Look::built_in().size.sheets.app;
    let mut all = Vec::new();
    for own in page.sheets() {
        let (app, name) = (&own.app, page.name(own));
        let icon = page.faces.title(app);
        let main = format!("{OF}{app}");
        let title = format!("{name} Properties");
        all.push(WindowSpec::dialog(main.as_str(), title, "", width).icon(icon.as_str()));
        if let Some(small) = &own.small {
            let title = match own.rows().iter().any(|row| row.about == small.about) {
                true => "Change",
                false => "Add",
            };
            let key = format!("{SMALL}{app}");
            all.push(WindowSpec::dialog(key, title, main.as_str(), 340.0).icon(icon.as_str()));
        }
        if let Some((_, title)) = list_window(own) {
            let key = format!("{LISTS}{app}");
            let title = format!("{title} of {name}");
            all.push(WindowSpec::dialog(key, title, main.as_str(), 460.0).icon(icon.as_str()));
        }
        if let Some(chooser) = &own.chooser {
            let title = match chooser.wanted {
                crate::chooser::Wanted::Folder => "Choose a folder",
                _ => "Choose a file",
            };
            all.push(chooser::window(&format!("{CHOOSER}{app}"), title, &main));
        }
        if own.restart {
            let title = format!("{name} Properties");
            all.push(WindowSpec::alert(
                format!("{AGAIN}{app}"),
                title,
                main.as_str(),
            ));
        }
    }
    all
}

pub fn window_view(page: &Properties, window: &str, cx: &ViewCx) -> View {
    let Some((which, app)) = window.split_once(':') else {
        return View::new();
    };
    let Some(own) = page.sheet(app) else {
        return View::new();
    };
    let name = page.name(own);
    match (format!("{which}:").as_str(), &own.small, &own.chooser) {
        (OF, ..) => properties(page, own, &name, cx),
        (LISTS, ..) => one_list(page, own, cx),
        (SMALL, Some(small), _) => {
            let (what, value) = match &small.about {
                About::Address(address) => ("Address:", words::plain(address)),
                About::File { path, .. } => ("File or folder:", words::place(path)),
                _ => ("", String::new()),
            };
            Small {
                id: CHANGED,
                what: Some((what, &value)),
                app: &name,
                answer: match small.about {
                    About::File { .. } => "May:",
                    _ => "Answer:",
                },
                said: own.choices().iter().map(|said| said.words()).collect(),
                chosen: small.answer,
                problem: small.problem.as_deref(),
            }
            .show(cx)
        }
        (CHOOSER, _, Some(chooser)) => chooser::view(chooser, page.folders(), Vec::new(), cx),
        (AGAIN, ..) => restart(RESTART, &name),
        _ => View::new(),
    }
}

/// Whether something can be changed.
fn is_there(page: &Properties, own: &Sheet) -> bool {
    own.draft.is_some() && !own.busy && !page.is_free(own)
}

fn properties(page: &Properties, own: &Sheet, name: &str, cx: &ViewCx) -> View {
    let [_, height] = cx.look().size.sheets.app;
    // As high for each right, so that nothing jumps when another one is chosen.
    let is_low = own.tab == Tab::Permissions && Trial::now().rights == Rights::Below;
    let height = height + if is_low { 12.0 } else { 0.0 };
    let there = is_there(page, own);
    let mut parts = match own.tab {
        Tab::First => program::first(page, own, name, cx),
        Tab::Internet => internet(own, there, cx),
        Tab::Folders => folders(own, there, cx),
        Tab::Programs => programs(page, own, there, cx),
        Tab::Permissions => match Trial::now().rights {
            Rights::Below if !page.is_free(own) => below(page, own, name, there, cx),
            _ => rights(page, own, name, there),
        },
    };
    if let Some(trouble) = &own.trouble {
        parts.push(parts::warning("settings.app.trouble", trouble).rigid());
    }
    let buttons = sheet_buttons(SHEET, own.is_changed() && !own.busy);
    let buttons = buttons.map(|button| match button.id.ends_with(".ok") {
        // `Return` in the field for an address is about that one.
        true if types(own) => self::button(button.id, "OK").enabled(!own.busy),
        true => button.enabled(!own.busy),
        false => button,
    });
    let tabs = page.tabs(own);
    let at = tabs.iter().position(|tab| *tab == own.tab).unwrap_or(0);
    let titles = tabs.iter().map(|tab| tab.title());
    sheet(SHEET, at, titles, column(parts).gap(10.0), buttons).min_height(height)
}

/// `and 2 addresses`, beside the answer for the rest.
fn besides(own: &Sheet, kind: Kind) -> Option<View> {
    let id = format!("{}.lines", level_id(kind));
    Some(label(id, format!("and {}", exceptions(own, kind)?)).soft())
}

/// How many lines there are beside the answer for the rest: `2 addresses`.
fn exceptions(own: &Sheet, kind: Kind) -> Option<String> {
    let app = own.draft.as_ref().map(Draft::app)?;
    let words = match kind {
        _ if app.everything => return None,
        Kind::Internet => words::counted(app.addresses.len(), "address", "addresses"),
        Kind::Home => words::counted(app.at_home.len(), "device", "devices"),
        Kind::Folders => words::counted(app.files.len(), "file or folder", "files and folders"),
        Kind::Programs => {
            let answered = app.programs.iter().filter(|line| line.answer.is_some());
            words::counted(answered.count(), "program", "programs")
        }
        _ => return None,
    };
    if words.starts_with("0 ") {
        return None;
    }
    Some(words)
}

/// Every right in a line.
fn rights(page: &Properties, own: &Sheet, name: &str, there: bool) -> Vec<View> {
    let app = own.draft.as_ref().map(Draft::app);
    let everything = app.is_some_and(|app| app.everything);
    let has_buttons = Trial::now().rights == Rights::Buttons && !page.is_free(own);
    let rights = RIGHTS.map(|(kind, words)| {
        let now = level(
            level_id(kind),
            own.level(kind),
            there && !everything,
            if has_buttons { 120.0 } else { 200.0 },
        );
        let open = list_of(kind).filter(|_| has_buttons).map(|(words, _)| {
            button(format!("{OPEN}.{}", words::kind_key(kind)), words).width(92.0)
        });
        let more = match has_buttons {
            true => exceptions(own, kind).map(|words| text(words).soft()),
            false => besides(own, kind),
        };
        let parts = [now].into_iter().chain(open).chain(more);
        line(words, row(parts).gap(8.0))
    });
    let mut parts = vec![form(rights).label_width(Track::Fit)];
    // Nothing of a part of the system can be changed, so there is nothing to click.
    if !page.is_free(own) {
        parts.push(row(for_all(everything, there)).gap(6.0).rigid());
    }
    parts.extend(note(page, own, name));
    parts
}

/// The two buttons that count for every right.
fn for_all(everything: bool, there: bool) -> [View; 2] {
    let allow = match everything {
        true => "Don't allow everything",
        false => "Allow everything",
    };
    [
        button(EVERYTHING, allow).enabled(there),
        button(FORGET, "Forget all answers").enabled(there),
    ]
}

/// What there is to know before somebody changes something.
fn note(page: &Properties, own: &Sheet, name: &str) -> Option<View> {
    let app = own.draft.as_ref().map(Draft::app);
    let so = match app {
        _ if page.is_free(own) => Some(program::free(&own.app, name)),
        Some(app) if app.everything => Some(format!(
            "{name} isn't isolated, so it may do everything. To isolate it, choose Don't allow everything."
        )),
        Some(app) if !app.decided => {
            Some("The next time it opens, Doma asks what it may do.".into())
        }
        _ => None,
    };
    let draft = own.draft.as_ref();
    let next = draft.and_then(|draft| words::other_home(name, draft.was(), draft.app()));
    let words = |note| parts::words("settings.app.note", note);
    // What is about to happen stands out more than what is so.
    next.map(words)
        .or_else(|| so.map(|note| words(note).soft()))
}

fn columns(own: &Sheet, fresh: Columns) -> Columns {
    match own.list().and_then(|list| own.columns[list].as_ref()) {
        Some(kept) => kept.clone(),
        None => fresh,
    }
}

/// The columns of the three lists.
fn heads(list: usize) -> Columns {
    let column = |id: &str, title: &str, width: f32| Column::new(id, title, width).least(40.0);
    match list {
        0 => Columns::new([
            column("what", "Address", 200.0),
            column("answer", "Answer", 80.0),
            column("last", "Last used", 110.0),
        ]),
        1 => Columns::new([
            column("what", "File or folder", 190.0),
            column("answer", "May", 116.0),
            column("last", "Last used", 100.0),
        ]),
        _ => Columns::new([
            column("what", "Program", 110.0),
            column("from", "From", 120.0),
            column("answer", "Answer", 70.0),
            column("last", "Last started", 110.0),
        ]),
    }
}

fn list(own: &Sheet, cx: &ViewCx, first: impl Fn(&Row) -> View) -> View {
    let of = own.list().unwrap_or(0);
    let columns = columns(own, heads(of));
    let rows = own.rows();
    table(
        cx,
        LIST,
        ["Internet", "Folders", "Programs"][of],
        &columns,
        rows.len(),
        own.at(),
        |at| {
            let row = &rows[at];
            let mut cells = vec![first(row)];
            if of == 2 {
                cells.push(text(row.from.as_str()));
            }
            cells.push(answer(&row.answer()));
            cells.push(text(words::last(row.last, cx.now())));
            (cells, row.what.clone())
        },
    )
    .min_height(70.0)
    .grow()
}

/// Somebody is about to add an address.
fn types(own: &Sheet) -> bool {
    own.list() == Some(0) && !own.typed.trim().is_empty()
}

fn internet(own: &Sheet, there: bool, cx: &ViewCx) -> Vec<View> {
    let can = there && own.is_limited();
    let typed = types(own);
    let kind = Kind::Internet;
    let other = [
        text("Other addresses:"),
        level(level_id(kind), own.level(kind), can, 130.0).name("Other addresses"),
    ];
    // There is less room below the list of all rights.
    let is_low = Trial::now().rights == Rights::Below;
    let (beside, below) = match is_low {
        true => {
            let buttons = change_and_remove(own, can).children;
            let buttons = buttons.into_iter().filter(|button| !button.id.is_empty());
            ([spacer()].into_iter().chain(buttons).collect(), None)
        }
        false => (Vec::new(), Some(change_and_remove(own, can))),
    };
    let mut parts = vec![
        row(other.into_iter().chain(beside)).gap(6.0).rigid(),
        list(own, cx, |row| named("web", row.what.as_str(), false)),
        row([
            text("Add:"),
            text_field(TYPED, own.typed.as_str())
                .name("Add")
                .invalid(own.typed_problem.is_some())
                .enabled(can)
                .width(170.0),
            button(ALLOW, "Allow")
                .enabled(can && typed)
                .when(can && typed, View::on_return),
            button(DENY, "Don't allow").enabled(can && typed),
        ])
        .gap(6.0)
        .rigid(),
    ];
    parts.extend(below);
    if let Some(why) = &own.typed_problem {
        parts.insert(
            3,
            parts::warning("settings.app.address.problem", why).rigid(),
        );
    }
    parts
}

fn change_and_remove(own: &Sheet, can: bool) -> View {
    let chosen = own.at().is_some();
    row([
        button(CHANGE, "Change…").enabled(can && chosen),
        button(REMOVE, "Remove").enabled(can && chosen),
        spacer(),
    ])
    .gap(6.0)
    .rigid()
}

fn folders(own: &Sheet, there: bool, cx: &ViewCx) -> Vec<View> {
    let can = there && own.is_limited();
    let kind = Kind::Folders;
    let mut buttons = change_and_remove(own, can);
    buttons.children.splice(
        0..0,
        [
            button(FILE, "Add file…").enabled(can),
            button(FOLDER, "Add folder…").enabled(can),
        ],
    );
    vec![
        row([
            text("Other files and folders:"),
            level(level_id(kind), own.level(kind), can, 130.0).name("Other files and folders"),
        ])
        .gap(6.0)
        .rigid(),
        list(own, cx, |row| {
            let icon = match &row.about {
                About::File { path, is_folder } => words::place_icon(path, *is_folder),
                _ => "file",
            };
            named(icon, row.what.as_str(), false)
        }),
        buttons,
    ]
}

fn programs(page: &Properties, own: &Sheet, there: bool, cx: &ViewCx) -> Vec<View> {
    let can = there && own.is_limited();
    let kind = Kind::Programs;
    let chosen = can && own.at().is_some();
    vec![
        row([
            text("What came with it:"),
            program_level(OWN.into(), own.own_programs(), can).name("What came with it"),
            text("Everything else:"),
            program_level(level_id(kind), own.level(kind), can).name("Everything else"),
        ])
        .gap(6.0)
        .rigid(),
        list(own, cx, |row| match &row.about {
            About::Program(program, From::YourApps) => {
                named_with(page.faces.show(program, 16.0), row.what.as_str())
            }
            _ => named("terminal", row.what.as_str(), false),
        }),
        row([
            button(ALLOW, "Allow").enabled(chosen),
            button(DENY, "Don't allow").enabled(chosen),
            button(ASK, "Ask me").enabled(chosen),
        ])
        .gap(6.0)
        .rigid(),
    ]
}

pub fn event(page: &mut Properties, event: &Event, cx: &mut Cx<Msg>) {
    let Some((which, app)) = event.window.split_once(':') else {
        return;
    };
    match format!("{which}:").as_str() {
        OF | LISTS => sheet_event(page, app, event, cx),
        SMALL => {
            let ok = event.id == "settings.app.line.ok";
            let Some(sheet) = page.sheet_mut(app) else {
                return;
            };
            match (&event.what, &mut sheet.small) {
                (What::Activate, _) if ok => page.finish_small(app),
                (What::Activate | What::Close, _) => sheet.small = None,
                (_, Some(small)) => {
                    if let Some(at) = chosen(CHANGED, event) {
                        small.answer = at;
                        small.problem = None;
                    }
                }
                _ => {}
            }
        }
        CHOOSER => {
            let Some(sheet) = page.sheet_mut(app) else {
                return;
            };
            match chooser::event(sheet.chooser.as_mut(), event) {
                Some(chooser::Done::Close) => sheet.chooser = None,
                Some(chooser::Done::Up) => page.up(app, cx),
                Some(chooser::Done::Choose(path)) => page.pick(app, &path, cx),
                None => {}
            }
        }
        AGAIN => match (event.id.as_str(), &event.what) {
            ("settings.app.restart.now", What::Activate) => page.answer_restart(app, true, cx),
            ("settings.app.restart.later", What::Activate) | ("", What::Close) => {
                page.answer_restart(app, false, cx);
            }
            _ => {}
        },
        _ => {}
    }
}

fn sheet_event(page: &mut Properties, app: &str, event: &Event, cx: &mut Cx<Msg>) {
    // Every change that a click here makes is one that can be.
    let change = |page: &mut Properties, change: Change| {
        let _ = page.change(app, change);
    };
    let programs = page.sheet(app).is_some_and(|sheet| sheet.list() == Some(2));
    let in_list = event.window.starts_with(LISTS);
    match (event.id.as_str(), &event.what) {
        ("" | DONE, What::Close | What::Cancel | What::Activate) if in_list => {
            if let Some(sheet) = page.sheet_mut(app) {
                sheet.opened = false;
            }
        }
        ("", What::Close | What::Cancel) | ("settings.app.cancel", What::Activate) => {
            page.close(app);
        }
        ("settings.app.ok", What::Activate) => page.apply(app, true, cx),
        ("settings.app.apply", What::Activate) => page.apply(app, false, cx),
        (SHEET, What::Change(Value::Choice(tab))) => {
            let tabs = page.sheet(app).map(|sheet| page.tabs(sheet));
            let tab = tabs.and_then(|tabs| tabs.get(*tab).copied());
            if let Some((sheet, tab)) = page.sheet_mut(app).zip(tab) {
                sheet.tab = tab;
            }
        }
        (program::SHOW | program::SHOW_HOME | program::SHOW_ENTRY, What::Activate) => {
            let facts = page.sheet(app).map(|sheet| &sheet.program);
            let file = facts.and_then(|facts| match event.id.as_str() {
                program::SHOW => facts.path.clone(),
                program::SHOW_HOME => facts.home.clone(),
                _ => facts.entry.clone(),
            });
            if let Some(file) = file {
                page.show_file(app, file, cx);
            }
        }
        (KINDS, What::Select(selection)) => {
            let kind = selection.single().and_then(|at| RIGHTS.get(at));
            if let Some((sheet, (kind, _))) = page.sheet_mut(app).zip(kind) {
                sheet.kind = *kind;
            }
        }
        (id, What::Activate) if id.starts_with(OPEN) => {
            let kind = RIGHTS.iter().find(|(kind, _)| {
                id.strip_prefix(OPEN) == Some(&format!(".{}", words::kind_key(*kind)))
            });
            if let Some((sheet, (kind, _))) = page.sheet_mut(app).zip(kind) {
                (sheet.kind, sheet.opened) = (*kind, true);
            }
        }
        (LIST, What::Select(selection)) => {
            if let Some(sheet) = page.sheet_mut(app) {
                sheet.select(selection.single());
            }
        }
        (LIST, What::Open(at)) => {
            if let Some(sheet) = page.sheet_mut(app) {
                sheet.select(Selection::one(*at).single());
                if sheet.is_limited() && !programs {
                    page.change_row(app);
                }
            }
        }
        (LIST, What::Typed(typed)) => {
            let Some(sheet) = page.sheet_mut(app) else {
                return;
            };
            let rows = sheet.rows();
            let found = typed.find(sheet.at(), rows.len(), |at| &rows[at].what);
            if let Some(at) = found {
                sheet.select(Some(at));
                cx.reveal_in(event.window.as_str(), LIST, at);
            }
        }
        (LIST, What::Columns(columns)) => page.set_columns(app, columns.clone()),
        (TYPED, What::Change(Value::Text(typed))) => {
            if let Some(sheet) = page.sheet_mut(app) {
                sheet.typed = typed.clone();
                sheet.typed_problem = None;
            }
        }
        (ALLOW, What::Activate) if programs => page.answer_program(app, Level::Yes),
        (DENY, What::Activate) if programs => page.answer_program(app, Level::No),
        (ASK, What::Activate) => page.answer_program(app, Level::Ask),
        (ALLOW, What::Activate) => page.add_address(app, true),
        (DENY, What::Activate) => page.add_address(app, false),
        (FILE, What::Activate) => page.browse(app, false, cx),
        (FOLDER, What::Activate) => page.browse(app, true, cx),
        (CHANGE, What::Activate) => page.change_row(app),
        (REMOVE, What::Activate) => page.remove_row(app),
        (EVERYTHING, What::Activate) => {
            let on = page.sheet(app).is_some_and(Sheet::is_limited);
            change(page, Change::Everything { on });
        }
        (FORGET, What::Activate) => change(page, Change::Forget),
        (OWN, What::Change(Value::Choice(at))) => {
            if let Some((level, _)) = PROGRAMS.get(*at).copied() {
                change(page, Change::OwnPrograms { level });
            }
        }
        (id, What::Change(Value::Choice(at))) => {
            let kind = RIGHTS.iter().find(|(kind, _)| level_id(*kind) == id);
            let level = match programs {
                true => PROGRAMS.get(*at).map(|(level, _)| *level),
                false => words::LEVELS.get(*at).copied(),
            };
            if let Some((&(kind, _), level)) = kind.zip(level) {
                change(page, Change::Level { kind, level });
            }
        }
        _ => {}
    }
}

// Unfinished: two other ways to the lists.

/// The rights that have a list: the words on its button, and what its window is called.
fn list_of(kind: Kind) -> Option<(&'static str, &'static str)> {
    match kind {
        Kind::Internet => Some(("Addresses…", "Internet addresses")),
        Kind::Folders => Some(("Folders…", "Files and folders")),
        Kind::Programs => Some(("Programs…", "Other programs")),
        _ => None,
    }
}

/// The list that is open in a window of its own.
fn list_window(own: &Sheet) -> Option<(&'static str, &'static str)> {
    let has_windows = Trial::now().rights == Rights::Buttons && own.tab == Tab::Permissions;
    list_of(own.kind).filter(|_| has_windows && own.opened)
}

/// What is in the window of one list, and on the lower half of **Permissions**.
fn of_the_kind(page: &Properties, own: &Sheet, there: bool, cx: &ViewCx) -> Vec<View> {
    match own.kind {
        Kind::Internet => internet(own, there, cx),
        Kind::Folders => folders(own, there, cx),
        Kind::Programs => programs(page, own, there, cx),
        kind => {
            let can = there && own.is_limited();
            let answer = level(level_id(kind), own.level(kind), can, 130.0);
            vec![
                row([text("Answer:"), answer.name("Answer")])
                    .gap(6.0)
                    .rigid(),
            ]
        }
    }
}

fn one_list(page: &Properties, own: &Sheet, cx: &ViewCx) -> View {
    let mut parts = of_the_kind(page, own, is_there(page, own), cx);
    parts.push(super::answers::foot(
        cx,
        [button(DONE, "Close").on_escape()],
    ));
    column(parts).gap(10.0).padding(12.0).min_height(300.0)
}

/// All rights above, and the answer for the chosen one below, as **Security** in Windows 2000 has users and their rights.
fn below(page: &Properties, own: &Sheet, name: &str, there: bool, cx: &ViewCx) -> Vec<View> {
    let app = own.draft.as_ref().map(Draft::app);
    let everything = app.is_some_and(|app| app.everything);
    let column_of = |id: &str, title: &str, width: f32| Column::new(id, title, width).least(40.0);
    let columns = Columns::new([
        column_of("what", "Permission", 104.0),
        column_of("answer", "Answer", 60.0),
        column_of("besides", "Exceptions", 120.0),
    ]);
    let at = RIGHTS.iter().position(|(kind, _)| *kind == own.kind);
    let all = table(cx, KINDS, "Permissions", &columns, RIGHTS.len(), at, |at| {
        let (kind, words) = RIGHTS[at];
        let answer = answer(words::level(own.level(kind)));
        let besides = exceptions(own, kind).unwrap_or_default();
        (vec![text(words), answer, text(besides)], words.to_owned())
    });
    let title = at.map_or("", |at| RIGHTS[at].1);
    let above = row([
        all.height(168.0).grow(),
        column(for_all(everything, there))
            .gap(6.0)
            .align(Align::Stretch),
    ])
    .gap(8.0)
    .align(Align::Start)
    .rigid();
    let chosen = column(of_the_kind(page, own, there, cx)).gap(6.0).grow();
    [above, group("settings.app.chosen", title, [chosen]).grow()]
        .into_iter()
        .chain(note(page, own, name))
        .collect()
}
