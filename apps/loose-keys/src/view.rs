//! The window, as in the approved picture `docs/images/security-options/keys-in-files.png`.

use crate::app::{APP, LooseKeys};
use doma_loose_keys::outside::Trouble;
use doma_loose_keys::{Key, way, words};
use doma_toolkit::*;

pub const MAIN: &str = "main";
pub const TROUBLE: &str = "trouble";
pub const WORDS: &str = "words";
pub const TYPE: &str = "words.type";
pub const LIST: &str = "keys.list";
pub const MOVE: &str = "keys.move";
pub const PROTECT: &str = "keys.protect";
pub const FINE: &str = "keys.fine";
pub const SHOW: &str = "keys.show";
pub const AGAIN: &str = "keys.again";
pub const DAILY: &str = "keys.daily";
pub const CLOSE: &str = "keys.close";

/// The list has room for so many keys, and grows with more of them.
const ROOM: usize = 4;

pub fn spec() -> WindowSpec {
    WindowSpec::dialog(MAIN, APP.name, "", Look::built_in().size.loose_keys.width).icon("key-file")
}

pub fn columns() -> Columns {
    let sizes = &Look::built_in().size.loose_keys;
    Columns::new([
        Column::new("what", "What", sizes.what).unsorted(),
        Column::new("where", "Where", sizes.place[0])
            .gives(sizes.place[1])
            .unsorted(),
        Column::new("since", "Since", sizes.since).unsorted(),
    ])
}

pub fn main(app: &LooseKeys, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.loose_keys;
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
    let rows = keys
        .unwrap_or_default()
        .len()
        .clamp(ROOM, sizes.most as usize);
    let list = column([list(app, cx).grow()])
        .align(Align::Stretch)
        .surface(Part::Sunk)
        .height(sizes.list + cx.look().size.row * (rows - ROOM) as f32)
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

/// Doma Keys has the key, and the file, too. Without the words, one forgotten password would lose what is only in Doma Keys.
pub fn words_first(keys: usize) -> View {
    let (what, more) = match keys {
        1 => (
            "The key is in Doma Keys, and still in its file".into(),
            "It leaves the file once you have typed your 24 words and moved it again. Until then, one forgotten password would lose it.",
        ),
        keys => (
            format!("{keys} keys are in Doma Keys, and still in their files"),
            "They leave their files once you have typed your 24 words and moved them again. Until then, one forgotten password would lose them.",
        ),
    };
    alert(
        "alert",
        "info",
        what,
        more,
        [
            button(TYPE, "Type the 24 words...").on_return(),
            button("alert.ok", "Later").on_escape(),
        ],
    )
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
    let daily = MenuItem::new(DAILY, "Look once a day")
        .checked(app.daily == Some(true))
        .disabled(app.daily.is_none());
    if chosen.is_empty() {
        return vec![again, daily];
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
        daily,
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
            "Doma Keys is turned off for the GitHub command in your profile, so this key can't move.".into()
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
