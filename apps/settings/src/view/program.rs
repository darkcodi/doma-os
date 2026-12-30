//! The first tab in the properties of an app: what it is and where its program is, with **Open in Explorer**. It looks like **General** of
//! a program in Windows 2000.

use super::parts;
use crate::pages::app::{Properties, Sheet, is_domas};
use crate::program::{is_from_store, shown};
use crate::words as own_words;
use doma_permission_windows::words;
use doma_permissions::Source;
use doma_toolkit::{
    Align, View, ViewCx, button, column, label, row, separator, text, text_area, text_field,
};

/// The path of the program.
pub const PROGRAM: &str = "settings.app.program";
/// Why there is none.
pub const UNKNOWN: &str = "settings.app.program.unknown";
pub const SHOW: &str = "settings.app.show";

/// Two lines of a path, so that all of a usual one from the Nix store shows.
const PATH: f32 = 42.0;
/// As many letters always fit into one line.
const ONE_LINE: usize = 46;
/// Where the values stand beside their names.
const NAMES: f32 = 76.0;

/// Why an app isn't isolated, and that nothing can be done about it.
pub fn free(own: &Sheet, name: &str) -> String {
    if own.is_stranger {
        format!(
            "{name} wasn't opened from the Start menu, so it isn't isolated and may do everything."
        )
    } else if let Some(limits) = own.limits() {
        let what = match limits.opens_others {
            true => "the internet and devices at home",
            false => "the internet, devices at home and other programs",
        };
        format!(
            "{name} is a part of Doma, so it isn't isolated. Each time it opens, it gives up {what}. It may do everything else."
        )
    } else if is_domas(&own.app) {
        format!("{name} is a part of Doma, so it isn't isolated and may do everything.")
    } else {
        format!("{name} is a part of the system, so it can't be isolated and may do everything.")
    }
}

fn kind(page: &Properties, own: &Sheet) -> &'static str {
    let source = own.draft.as_ref().map(|draft| draft.app().source);
    let path = own
        .program
        .as_ref()
        .and_then(|program| program.path.as_ref().ok());
    match (path, source) {
        (None, _) if own.is_stranger => "",
        (Some(path), _) if own.is_stranger && is_from_store(path) => "Program from the Nix store",
        _ if own.is_stranger => "Program that Doma hasn't installed",
        _ if is_domas(&own.app) => "Part of Doma",
        _ if page.is_free(own) => "Part of the system",
        _ if own.app.starts_with("flathub.") => "App from Flathub",
        _ if own.app.starts_with("download.") => "App from a downloaded file",
        (_, Some(Source::Flathub)) => "App from Flathub",
        (_, Some(Source::Download)) => "App from a downloaded file",
        (Some(path), _) if is_from_store(path) => "App from nixpkgs",
        (Some(_), _) => "App that Doma hasn't installed",
        (None, _) => "",
    }
}

/// Names and values. An empty value is left out, and `None` is what is left of none.
fn lines(all: &[(&str, &str, String)]) -> Option<View> {
    let mut lines = all
        .iter()
        .filter(|(_, _, value)| !value.is_empty())
        .peekable();
    lines.peek()?;
    let lines = lines.map(|(id, name, value)| {
        row([
            text(*name).width(NAMES).rigid(),
            label(format!("settings.app.{id}"), value.as_str())
                .cut_middle()
                .grow(),
        ])
        .height(16.0)
    });
    Some(column(lines).gap(2.0).rigid())
}

/// The whole path, to read, select and copy, or why there is none.
fn program(own: &Sheet) -> View {
    let path = own.program.as_ref().map(|program| &program.path);
    if let Some(Err(why)) = path {
        let why = parts::words(UNKNOWN, why.to_string());
        return row([text("Program:").width(NAMES).rigid(), why.grow()])
            .align(Align::Start)
            .min_height(PATH)
            .rigid();
    }
    let path = path.and_then(|path| path.as_ref().ok());
    let path = path.map_or_else(String::new, |path| shown(path));
    if (1..=ONE_LINE).contains(&path.chars().count()) {
        let field = text_field(PROGRAM, path).name("Program").read_only();
        let field = field.click_selects_all().first_focus();
        return row([text("Program:").width(NAMES).rigid(), field.grow()]).rigid();
    }
    let field = text_area(PROGRAM, path)
        .name("Program")
        .read_only()
        .click_selects_all()
        .bar_when_needed()
        // `Ctrl+C` copies the path as soon as the window is there. Windows has it selected, too.
        .first_focus();
    row([
        text("Program:")
            .width(NAMES)
            .margins(4.0, 0.0, 0.0, 0.0)
            .rigid(),
        // What is in it says nothing about how wide it is.
        column([field]).width(0.0).height(PATH).grow(),
    ])
    .align(Align::Start)
    .rigid()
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
    let size = own.numbers.size.map(own_words::size).unwrap_or_default();
    match own.numbers.with_all {
        true if !size.is_empty() => format!("{size} with everything it needs"),
        _ => size,
    }
}

fn last_opened(own: &Sheet, cx: &ViewCx) -> String {
    let app = own.draft.as_ref().map(|draft| draft.app());
    let at = app.and_then(|app| app.last_opened);
    at.map_or_else(String::new, |at| words::last(Some(at), cx.now()))
}

pub fn first(page: &Properties, own: &Sheet, name: &str, cx: &ViewCx) -> Vec<View> {
    let facts = own.program.as_ref();
    let show = button(SHOW, "Open in Explorer");
    let show = show.enabled(facts.is_some_and(|facts| facts.path.is_ok()));
    let (about, version) = facts.map_or_else(Default::default, |facts| {
        (facts.about.clone(), facts.version.clone())
    });
    let title = label("settings.app.name", name).strong().cut_middle();
    let head = row([page.faces.show(&own.app, 32.0), title.grow()]);
    let what = lines(&[
        ("type", "Type:", kind(page, own).into()),
        ("about", "Description:", about),
    ]);
    // The button is below the path, where the values stand.
    let place = [
        program(own),
        row([text("").width(NAMES).rigid(), show]).rigid(),
    ];
    let place = place
        .into_iter()
        .chain(lines(&[("size", "Size:", size(own))]));
    let when = lines(&[
        ("version", "Version:", version),
        ("since", "Installed:", time(own.numbers.since, cx)),
        ("opened", "Last opened:", last_opened(own, cx)),
    ]);
    // With a line between them, and none for what isn't there.
    let mut parts = vec![head.gap(12.0).rigid()];
    for group in [Vec::from_iter(what), place.collect(), Vec::from_iter(when)] {
        if !group.is_empty() {
            parts.push(separator().rigid());
            parts.extend(group);
        }
    }
    parts
}
