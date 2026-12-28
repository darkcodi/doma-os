//! Regional Options, after the property sheet of Windows 2000.

use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::locales::{LOCALES, position};
use crate::pages::region::Region;
use doma_toolkit::{
    Align, Choice, Event, Part, Track, Value, View, What, column, drop_down, grid, group, icon,
    label, link, paragraph, row, text,
};

const LANGUAGE: &str = "settings.region.language";
const FORMATS: &str = "settings.region.formats";
const KEYBOARD: &str = "settings.region.keyboard";
const WIDE: f32 = 250.0;

pub fn view(page: &Region, desk: &Desk) -> View {
    let ready = desk.setup().is_some();
    let names = || LOCALES.iter().map(|locale| Choice::new(locale.name));
    let language = page.language(desk);
    let list = drop_down(LANGUAGE, language.and_then(position), names());
    let list = list.unchosen(language.unwrap_or_default());
    let language = group(
        "settings.region.words",
        "Language of your apps",
        [column([
            list.name("Language of your apps")
                .enabled(ready)
                .width(WIDE)
                .rigid(),
            paragraph(
                "Apps that don't have it use English. Doma's own windows are in English for now.",
            )
            .soft(),
        ])
        .gap(6.0)],
    );
    let formats = page.formats(desk);
    // The first line stands for no choice of its own.
    let at = match formats {
        None => ready.then_some(0),
        Some(code) => position(code).map(|at| at + 1),
    };
    let own = [Choice::new("As in the language").id("settings.region.formats.same")];
    let list = drop_down(FORMATS, at, own.into_iter().chain(names()));
    let list = list.unchosen(formats.unwrap_or_default());
    let mut parts = vec![
        list.name("Numbers, times and dates")
            .enabled(ready)
            .width(WIDE)
            .rigid(),
    ];
    if let Some(shown) = page.shown(desk) {
        let sample = |words: &str, id: &str, value: &str| {
            let value = label(format!("settings.region.sample.{id}"), value);
            [
                text(words).paddings(2.0, 0.0, 2.0, 0.0),
                value.surface(Part::Tray).paddings(2.0, 6.0, 2.0, 6.0),
            ]
        };
        let cells = [
            sample("Number:", "number", shown.number),
            sample("Time:", "time", shown.time),
            sample("Date:", "date", shown.date),
            sample("Week from:", "week", shown.week_from),
            sample("Paper:", "paper", shown.paper),
        ];
        let tracks = [
            Track::Is(58.0.into()),
            Track::Is(112.0.into()),
            Track::Is(62.0.into()),
            Track::Share(1.0, 0.0.into()),
        ];
        parts.push(
            grid(tracks, cells.into_iter().flatten())
                .gap(8.0)
                .line_gap(6.0)
                .align(Align::Center),
        );
    }
    let formats = group(
        "settings.region.samples",
        "Numbers, times and dates",
        [column(parts).gap(6.0)],
    );
    let words = "Both need an activation. After that, apps have them when they are started again.";
    column([
        language,
        formats,
        row([icon("info", 16.0).rigid(), paragraph(words).soft().grow()])
            .gap(8.0)
            .align(Align::Start),
        row([
            text("The layout of the keys is in").rigid(),
            link(KEYBOARD, "Keyboard"),
        ])
        .gap(4.0),
    ])
}

pub fn event(page: &Region, event: &Event, desk: &Desk, cx: &mut Cx<()>) {
    match (event.id.as_str(), &event.what) {
        (LANGUAGE, What::Change(Value::Choice(at))) => page.choose_language(*at, desk, cx),
        (FORMATS, What::Change(Value::Choice(at))) => {
            let locale = at.checked_sub(1).and_then(|at| LOCALES.get(at));
            page.choose_formats(locale, desk, cx);
        }
        (KEYBOARD, What::Activate) => {
            cx.open("settings", vec!["doma:settings/keyboard/layouts".into()]);
        }
        _ => {}
    }
}
