use super::parts;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::shortcuts::{Does, Form, Row, Shortcuts, pictures};
use doma_toolkit::{
    Choice, Column, Columns, Event, Key, List, Paint, Part, Selection, Track, Value, View, ViewCx,
    What, button, buttons, column, drop_down, group, icon, item_name, keys_field, label, row, text,
};

const LIST: &str = "settings.shortcuts";
const KEYS: &str = "settings.shortcut.keys";
const OPEN: &str = "settings.shortcut.open";
/// The columns: keys, and whose they are. What they do gets the room that is left.
const KEYS_WIDE: f32 = 122.0;
const WHOSE_WIDE: f32 = 134.0;
const FIELD: f32 = 190.0;

pub fn view(page: &Shortcuts, desk: &Desk, cx: &ViewCx) -> View {
    let rows = page.rows(desk);
    let at = rows.iter().position(|r| Some(&*r.keys) == page.selected());
    // Room for `Ctrl`, `Alt`, `Shift`, `Super` and a key, if somebody has one like that.
    let most = rows.iter().map(|row| row.keys.matches('+').count()).max();
    let keys = match most.unwrap_or_default() {
        0..=3 => KEYS_WIDE,
        _ => KEYS_WIDE + 50.0,
    };
    let columns = Columns::new([
        Column::new("keys", "Keys", keys).unsorted(),
        Column::growing("does", "What they do", 120.0).unsorted(),
        Column::new("whose", "Comment", WHOSE_WIDE).unsorted(),
    ])
    .fit(cx, LIST);
    let list = List::new(LIST, rows.len())
        .name("Shortcuts")
        .selection(&Selection::maybe(at))
        .columns(&columns)
        .show(cx, |at| line(at, &rows[at], &columns, cx))
        .surface(Part::Sunk)
        .bar_when_needed();
    let foot = buttons([
        button("settings.shortcut.add", "Add…")
            .enabled(page.form().is_none() && desk.setup().is_some()),
        button("settings.shortcut.remove", "Remove").enabled(page.can_remove(desk)),
    ]);
    let form = page.form().map(|form| self::form(page, form, desk, cx));
    // The buttons belong to the list, so they stand closer to it.
    let list = column([list, foot]).gap(8.0).min_height(0.0).grow();
    column(
        [list]
            .into_iter()
            .chain(form)
            .chain(parts::scope("cut", &page.scope, desk)),
    )
}

fn line(at: usize, shortcut: &Row, columns: &Columns, cx: &ViewCx) -> View {
    let look = cx.look();
    let picture = shortcut.app.as_deref();
    let picture = picture.map(|app| icon(parts::app_icon(app), look.size.icon_small));
    let whose = match (shortcut.built_in, shortcut.only_here) {
        (true, _) => "Part of Doma",
        (_, true) => parts::ONLY_HERE,
        _ => "",
    };
    let does = text(shortcut.text.as_str()).grow();
    let keys = pictures::written(&shortcut.keys);
    let cells = [
        item_name(keys.as_str()),
        row(picture.into_iter().chain([does])).gap(4.0),
        text(whose),
    ];
    columns
        .row(cx, cells)
        .id(format!("settings.shortcut.{at}"))
        .name(format!("{keys} {}", shortcut.text))
        .value(shortcut.keys.as_str())
}

fn form(page: &Shortcuts, form: &Form, desk: &Desk, cx: &ViewCx) -> View {
    let all = page.choices(desk);
    let chosen = all.iter().position(|does| Some(does) == form.does.as_ref());
    let choices = all.iter().map(|does| {
        let choice = Choice::new(does.name()).id(format!("{OPEN}.{}", does.id()));
        match does {
            Does::Open(app) => choice.icon(parts::app_icon(app)),
            Does::Do(_) => choice,
        }
    });
    let keys = keys_field(KEYS, form.keys.as_str())
        .hint("Press the keys")
        .invalid(form.problem.is_some())
        .width(FIELD);
    let opens = drop_down(OPEN, chosen, choices)
        .unchosen("Choose an app")
        .width(FIELD);
    let note = label(
        "settings.shortcut.note",
        page.note(desk).unwrap_or_default(),
    );
    let foot = row([
        note.wrapped().ink(Paint::Warn).grow(),
        button("settings.shortcut.save", "Save")
            .on_return()
            .enabled(page.can_save(desk)),
        button("settings.shortcut.cancel", "Cancel").on_escape(),
    ])
    .gap(cx.look().size.button.between)
    .margins(10.0, 0.0, 0.0, 0.0);
    group(
        "settings.shortcut.new",
        "New shortcut",
        [
            parts::labeled(Track::Is(60.0.into()), [("Keys", keys), ("Opens", opens)]),
            foot,
        ],
    )
}

pub fn event(page: &mut Shortcuts, event: &Event, desk: &Desk, cx: &mut Cx<()>) {
    let id = event.id.as_str();
    if let Some(reach) = parts::scope_choice(id, &event.what) {
        return page.choose(reach);
    }
    match (id, &event.what) {
        (LIST, What::Select(selection)) => {
            let rows = page.rows(desk);
            if let Some(row) = selection.single().and_then(|at| rows.get(at)) {
                page.select(&row.keys);
            }
        }
        (LIST, What::Key(press)) if press.is(Key::Delete) => page.remove(desk, cx),
        (KEYS, What::Change(Value::Text(keys))) => page.set_keys(keys.as_str()),
        // The field has recorded what was pressed.
        (KEYS, What::Custom(keys)) => {
            if let Some(keys) = keys.as_str() {
                page.set_keys(keys);
            }
        }
        (KEYS, What::Submit) => page.save(desk, cx),
        (KEYS, What::Cancel) => page.cancel(),
        (OPEN, What::Change(Value::Choice(at))) => {
            if let Some(does) = page.choices(desk).into_iter().nth(*at) {
                page.set_does(does);
            }
        }
        ("settings.shortcut.remove", What::Activate) => page.remove(desk, cx),
        ("settings.shortcut.add", What::Activate) => page.add(cx),
        ("settings.shortcut.cancel", What::Activate) => page.cancel(),
        ("settings.shortcut.save", What::Activate) => page.save(desk, cx),
        ("settings.same-as-others", What::Activate) => page.scope.same_as_others(desk, cx),
        _ => {}
    }
}

/// For tests that look for a line by its keys.
pub fn row_of(page: &Shortcuts, list: &str, name: &str, desk: &Desk) -> Option<usize> {
    let rows = page.rows(desk);
    let named = |row: &Row| row.keys == name || format!("{} {}", row.keys, row.text) == name;
    rows.iter().position(named).filter(|_| list == LIST)
}
