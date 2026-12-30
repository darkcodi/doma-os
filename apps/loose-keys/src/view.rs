//! The window, as in the approved picture `docs/images/security-options/keys-in-files.png`.

use crate::app::{APP, LooseKeys};
use doma_loose_keys::outside::Trouble;
use doma_loose_keys::{Key, way, words};
use doma_toolkit::*;

pub const MAIN: &str = "main";
pub const TROUBLE: &str = "trouble";
pub const LIST: &str = "keys.list";
pub const MOVE: &str = "keys.move";
pub const PROTECT: &str = "keys.protect";
pub const FINE: &str = "keys.fine";
pub const SHOW: &str = "keys.show";
pub const AGAIN: &str = "keys.again";
pub const CLOSE: &str = "keys.close";

const WIDTH: f32 = 540.0;
/// The list has room for four keys, and grows with more of them until this many.
const ROWS: (usize, usize) = (4, 12);
const HEIGHT: f32 = 112.0;
const ROW: f32 = 18.0;

pub fn spec() -> WindowSpec {
    WindowSpec::dialog(MAIN, APP.name, "", WIDTH).icon("key-file")
}

pub fn columns() -> Columns {
    Columns::new([
        Column::new("what", "What", 140.0).unsorted(),
        Column::new("where", "Where", 240.0).unsorted(),
        Column::new("since", "Since", 110.0).unsorted(),
    ])
}

pub fn main(app: &LooseKeys, cx: &ViewCx) -> View {
    let keys = app.keys.as_deref();
    let (picture, said) = match keys {
        Some([]) => ("info", words::sum(&[])),
        Some(keys) => ("warning", words::sum(keys)),
        None if app.is_long => (
            "info",
            "Doma is looking through your files. This can take a few minutes.".into(),
        ),
        None => ("info", "Doma is looking for keys in your files.".into()),
    };
    let head = row([icon(picture, 32.0), label("keys.sum", said)])
        .gap(10.0)
        .align(Align::Center)
        .rigid();
    let rows = keys.unwrap_or_default().len().clamp(ROWS.0, ROWS.1);
    let list = column([list(app, cx).grow()])
        .align(Align::Stretch)
        .surface(Part::Sunk)
        .height(HEIGHT + ROW * (rows - ROWS.0) as f32)
        .rigid();
    let line = label("keys.line", line(app))
        .margins(8.0, 0.0, 0.0, 0.0)
        .rigid();
    let chosen = !app.chosen().is_empty() && !app.moving;
    let foot = row([
        button(MOVE, "Move into Doma Keys").enabled(chosen && !app.movable().is_empty()),
        button(PROTECT, "Protect the file…").enabled(app.protectable().is_some()),
        button(FINE, "Don't warn again").enabled(chosen),
        spacer(),
        button(CLOSE, "Close").on_escape(),
    ])
    .gap(cx.look().size.button.between)
    .align(Align::Center)
    .margins(12.0, 0.0, 0.0, 0.0)
    .rigid();
    let above = column([head, list]).align(Align::Stretch).gap(10.0);
    column([above, line, foot])
        .align(Align::Stretch)
        .padding(12.0)
}

/// One key alone is a file, too, such as an SSH key.
fn picture(key: &Key) -> &'static str {
    match &*key.what {
        "SSH key" | "Private key" => "key-file",
        _ => "key",
    }
}

fn list(app: &LooseKeys, cx: &ViewCx) -> View {
    let keys = app.keys.as_deref().unwrap_or_default();
    let columns = app.columns.fit(cx, LIST);
    List::new(LIST, keys.len())
        .name(APP.name)
        .columns(&columns)
        .selection(&app.selection)
        .many()
        .menu_on_rows()
        .show(cx, |at| {
            let key = &keys[at];
            let (what, place) = (words::name(key, cx.now()), words::place(&key.path));
            let since = words::since(key.since, cx.now());
            let cells = [
                named(picture(key), what.as_str(), false),
                text(place.as_str()).cut_middle(),
                text(since),
            ];
            columns
                .row(cx, cells)
                .id(format!("keys.row.{at}"))
                .name(what)
                .value(place)
                .with_menu()
        })
        .with_menu()
        .bar_when_needed()
        .first_focus()
}

/// What a right-click on a key offers.
pub fn row_menu(app: &LooseKeys) -> Vec<MenuItem> {
    let chosen = app.chosen();
    let again = MenuItem::new(AGAIN, "Look again")
        .keys("F5")
        .disabled(app.is_long || app.moving);
    if chosen.is_empty() {
        return vec![again];
    }
    vec![
        MenuItem::new(SHOW, "Show in Explorer")
            .disabled(chosen.len() != 1)
            .bold(),
        MenuItem::line(),
        MenuItem::new(MOVE, "Move into Doma Keys").disabled(app.moving || app.movable().is_empty()),
        MenuItem::new(PROTECT, "Protect the file…").disabled(app.protectable().is_none()),
        MenuItem::new(FINE, "Don't warn again").disabled(app.moving),
        MenuItem::line(),
        again,
    ]
}

/// What a move changes for the chosen key, or why there is none.
fn line(app: &LooseKeys) -> String {
    if app.moving {
        return "On the way into Doma Keys…".into();
    }
    if let Some(said) = &app.said {
        return said.clone();
    }
    match (&app.chosen()[..], &app.can.vault) {
        ([], _) => String::new(),
        ([one], _) if !way::way_of(&one.path, &one.what).moves() => {
            way::way_of(&one.path, &one.what).says(&one.path)
        }
        (_, Err(Trouble::Locked)) => "Doma Keys is locked. Unlock it to move a key.".into(),
        (_, Err(_)) => "Doma Keys isn't there, so no key can move.".into(),
        ([one], _) if !app.can.moves(one) => {
            "Doma Keys can't give this key to its program yet, so it can't move.".into()
        }
        ([one], _) if one.tracked => {
            "Git keeps the old key in the history of the project. After a move, make a new one."
                .into()
        }
        ([one], _) => way::way_of(&one.path, &one.what).says(&one.path),
        (many, _) => match app.movable().len() {
            all if all == many.len() => {
                format!("{all} rows are selected, and all of them can move.")
            }
            some => format!(
                "{} rows are selected, and {some} of them can move.",
                many.len()
            ),
        },
    }
}
