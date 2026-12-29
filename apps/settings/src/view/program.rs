//! The first tab in the properties of an app: where its program is, with **Open in Explorer**, and what else is known about it.
//!
//! **Unfinished.** Three designs, and the owner chooses one, see [`Trial`].

use super::parts;
use crate::pages::app::{First, Properties, Sheet, Trial};
use crate::program::{folder_of, is_domas};
use crate::words as own_words;
use doma_permission_windows::words;
use doma_permissions::Source;
use doma_toolkit::{
    Align, View, ViewCx, button, column, group, keys_field, label, note, row, separator, spacer,
    text, text_area, text_field,
};
use std::path::Path;

/// The path of the program.
pub const PROGRAM: &str = "settings.app.program";
pub const SHOW: &str = "settings.app.show";
pub const SHOW_HOME: &str = "settings.app.show-home";
pub const SHOW_ENTRY: &str = "settings.app.show-entry";
pub const KEYS: &str = "settings.app.keys";

/// Two lines of a path, so that all of an usual one from the Nix store shows.
const PATH: f32 = 42.0;
/// As many letters of a path always fit into one line.
const ONE_LINE: usize = 46;

/// Where the values stand beside their names.
const NAMES: f32 = 76.0;
const LONG_NAMES: f32 = 90.0;

pub fn first(page: &Properties, own: &Sheet, name: &str, cx: &ViewCx) -> Vec<View> {
    let mut parts = match Trial::now().first {
        First::General => general(page, own, name, cx),
        First::Shortcut => shortcut(page, own, name),
        First::Places => places(page, own, name, cx),
    };
    if page.tabs(own).len() == 1 && page.is_free(own) {
        parts.push(separator().rigid());
        parts.push(parts::words("settings.app.note", free(&own.app, name)));
    }
    parts
}

/// Why an app isn't isolated, and that nothing can be done about it.
pub fn free(app: &str, name: &str) -> String {
    match is_domas(app) {
        true => format!("{name} is a part of Doma, so it isn't isolated and may do everything."),
        false => format!(
            "{name} is a part of the system, so it can't be isolated and may do everything."
        ),
    }
}

fn kind(page: &Properties, own: &Sheet) -> &'static str {
    let app = own.draft.as_ref().map(|draft| draft.app().source);
    match app {
        _ if is_domas(&own.app) => "Part of Doma",
        _ if page.is_free(own) => "Part of the system",
        Some(Source::Flathub) => "App from Flathub",
        Some(Source::Download) => "App from a downloaded file",
        _ => "App from nixpkgs",
    }
}

fn head(page: &Properties, own: &Sheet, name: &str, more: Option<View>) -> View {
    row([
        page.faces.show(&own.app, 32.0),
        label("settings.app.name", name)
            .strong()
            .cut_middle()
            .grow(),
    ])
    .children(more)
    .gap(12.0)
    .rigid()
}

/// Names and values. An empty value is left out.
fn lines<'a>(width: f32, all: impl IntoIterator<Item = (&'a str, &'a str, String)>) -> View {
    let lines = all.into_iter().filter(|(_, _, value)| !value.is_empty());
    let lines = lines.map(|(id, name, value)| {
        row([
            text(name).width(width).rigid(),
            label(format!("settings.app.{id}"), value)
                .cut_middle()
                .grow(),
        ])
        .height(16.0)
    });
    column(lines).gap(2.0).rigid()
}

/// Whether a path fits into one line.
fn fits(path: Option<&Path>) -> bool {
    path.is_none_or(|path| path.display().to_string().chars().count() <= ONE_LINE)
}

/// A whole path, to read, select and copy.
/// It has two lines if it needs them, so that nothing has to be scrolled to read it.
fn path(id: &str, name: &str, path: Option<&Path>, lines: usize) -> View {
    let shown = path.map(|path| path.display().to_string());
    let shown = shown.unwrap_or_default();
    if lines == 1 && fits(path) {
        let field = text_field(id, shown.as_str()).name(name).read_only();
        return field.click_selects_all().grow();
    }
    let field = text_area(id, shown.as_str())
        .name(name)
        .read_only()
        .click_selects_all()
        .bar_when_needed()
        // `Ctrl+C` copies the path as soon as the window is there. Windows has it selected, too.
        .when(id == PROGRAM, View::first_focus);
    // What is in it says nothing about how wide it is.
    column([field]).width(0.0).height(PATH).grow()
}

fn show(id: &str, path: Option<&Path>) -> View {
    button(id, "Open in Explorer").enabled(path.is_some())
}

/// The path beside its name.
fn program(own: &Sheet, name: &str, width: f32) -> View {
    let program = own.program.path.as_deref();
    let field = path(PROGRAM, name, program, 2);
    row([
        text(format!("{name}:"))
            .width(width)
            .margins(3.0, 0.0, 0.0, 0.0)
            .rigid(),
        field,
    ])
    .align(Align::Start)
    .rigid()
}

/// Below the path, where the values stand.
fn show_below(own: &Sheet, width: f32) -> View {
    let show = show(SHOW, own.program.path.as_deref());
    row([text("").width(width).rigid(), show]).rigid()
}

/// `19 December 2026, 15:40`
fn time(at: Option<i64>, cx: &ViewCx) -> String {
    let at = at.and_then(|at| jiff::Timestamp::from_second(at).ok());
    let at = at.map(|at| at.to_zoned_datetime(cx.now().time_zone().clone()));
    at.map_or_else(String::new, |at| {
        at.strftime("%-d %B %Y, %H:%M").to_string()
    })
}

fn size(own: &Sheet) -> String {
    let size = own.program.size.map(own_words::size);
    size.map_or_else(String::new, |size| {
        format!("{size} with everything it needs")
    })
}

fn last_opened(own: &Sheet, cx: &ViewCx) -> String {
    let app = own.draft.as_ref().map(|draft| draft.app());
    let at = app.and_then(|app| app.last_opened);
    at.map_or_else(String::new, |at| words::last(Some(at), cx.now()))
}

/// After **General** of a program in Windows 2000.
fn general(page: &Properties, own: &Sheet, name: &str, cx: &ViewCx) -> Vec<View> {
    let facts = &own.program;
    vec![
        head(page, own, name, None),
        separator().rigid(),
        lines(
            NAMES,
            [
                ("type", "Type:", kind(page, own).into()),
                ("about", "Description:", facts.about.clone()),
            ],
        ),
        separator().rigid(),
        program(own, "Program", NAMES),
        show_below(own, NAMES),
        lines(NAMES, [("size", "Size:", size(own))]),
        separator().rigid(),
        lines(
            NAMES,
            [
                ("version", "Version:", facts.version.clone()),
                ("since", "Installed:", time(facts.since, cx)),
                ("opened", "Last opened:", last_opened(own, cx)),
            ],
        ),
    ]
}

/// After **Shortcut** in Windows 2000, with what means something here: no folder to start in, no size of the window, no other icon.
fn shortcut(page: &Properties, own: &Sheet, name: &str) -> Vec<View> {
    let facts = &own.program;
    let place = facts.path.as_deref().map(folder_of);
    let keys = row([
        text("Shortcut key:").width(LONG_NAMES).rigid(),
        keys_field(KEYS, facts.keys.as_str())
            .name("Shortcut key")
            .hint("None")
            .grow(),
    ]);
    vec![
        head(page, own, name, None),
        separator().rigid(),
        lines(
            LONG_NAMES,
            [
                ("type", "Target type:", kind(page, own).into()),
                ("place", "Target location:", place.unwrap_or_default()),
            ],
        ),
        program(own, "Target", LONG_NAMES),
        // Windows has it at the bottom, far from the path.
        row([spacer(), show(SHOW, facts.path.as_deref())]).rigid(),
        separator().rigid(),
        keys.rigid(),
        lines(LONG_NAMES, [("about", "Comment:", facts.about.clone())]),
    ]
}

/// A path in a box of its own, with its button.
fn place(id: &str, title: &str, button: &str, at: Option<&Path>, words: Option<&str>) -> View {
    let field = path(&format!("settings.app.{id}"), title, at, 1);
    let line = match fits(at) {
        true => row([field, show(button, at)]),
        // Beside the first of two lines.
        false => row([field, show(button, at).margins(1.0, 0.0, 0.0, 0.0)]).align(Align::Start),
    };
    let words = words.map(|words| note(words).margins(4.0, 0.0, 0.0, 0.0));
    let line = line.gap(8.0);
    group(
        format!("settings.app.{id}.box"),
        title,
        [line].into_iter().chain(words),
    )
}

/// The three places of an app, each with its button.
fn places(page: &Properties, own: &Sheet, name: &str, cx: &ViewCx) -> Vec<View> {
    let facts = &own.program;
    let from = own.draft.as_ref().map(|draft| draft.app().source);
    let from = match from {
        _ if page.is_free(own) => kind(page, own),
        from => words::source(from.unwrap_or_default()),
    };
    let what = match facts.version.as_str() {
        "" => from.to_owned(),
        version => format!(
            "Version {version}, {}{}",
            from[..1].to_lowercase(),
            &from[1..]
        ),
    };
    let mut parts = vec![
        head(page, own, name, Some(text(what).rigid())),
        place("program", "Program", SHOW, facts.path.as_deref(), None),
    ];
    if let Some(home) = facts.home.as_deref() {
        let words = format!("{name} keeps its settings and its cache in here.");
        parts.push(place(
            "home",
            "Its own files",
            SHOW_HOME,
            Some(home),
            Some(&words),
        ));
    }
    if let Some(entry) = facts.entry.as_deref() {
        let title = "Entry in the Start menu";
        parts.push(place("entry", title, SHOW_ENTRY, Some(entry), None));
    }
    parts.push(lines(
        NAMES,
        [
            ("since", "Installed:", time(facts.since, cx)),
            ("opened", "Last opened:", last_opened(own, cx)),
        ],
    ));
    parts
}
