use super::parts;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::shortcuts::{Does, Form, Row, Shortcuts};
use doma_toolkit::{
    Choice, Event, Key, List, Paint, Part, Selection, Track, Value, View, ViewCx, What, button,
    buttons, column, drop_down, group, header, icon, key_caps, keys_field, label, row, text,
};

const LIST: &str = "settings.shortcuts";
const KEYS: &str = "settings.shortcut.keys";
const OPEN: &str = "settings.shortcut.open";
/// The columns: keys, what they do, whose they are.
const KEYS_WIDE: f32 = 150.0;
const WHOSE_WIDE: f32 = 100.0;
/// With **Only on this computer** in it.
const WHOSE_WIDER: f32 = 146.0;
const ROW: f32 = 23.0;
const FIELD: f32 = 190.0;

pub fn view(page: &Shortcuts, desk: &Desk, cx: &ViewCx) -> View {
    let padding = cx.look().size.list.padding;
    let rows = page.rows(desk);
    let at = rows.iter().position(|r| Some(&*r.keys) == page.selected());
    let cell = |words: &str| text(words).paddings(0.0, padding, 0.0, padding);
    // Room for `Ctrl` + `Alt` + `Shift` + `Super` and a key, if somebody has one like that.
    let most = rows.iter().map(|row| row.keys.matches('+').count()).max();
    let keys_wide = match most.unwrap_or_default() {
        0..=2 => KEYS_WIDE,
        3 => KEYS_WIDE + 50.0,
        _ => KEYS_WIDE + 110.0,
    };
    let whose_wide = match rows.iter().any(|row| row.only_here) {
        true => WHOSE_WIDER,
        false => WHOSE_WIDE,
    };
    let list = List::new(LIST, rows.len())
        .name("Shortcuts")
        .selection(&Selection::maybe(at))
        .row_height(ROW)
        .header(header([
            cell("Keys").width(keys_wide).rigid(),
            cell("What they do").grow(),
            cell("").width(whose_wide).rigid(),
        ]))
        .show(cx, |at| line(at, &rows[at], (keys_wide, whose_wide), cx))
        .surface(Part::Sunk);
    let foot = buttons([
        button("settings.shortcut.remove", "Remove").enabled(page.can_remove(desk)),
        button("settings.shortcut.add", "Add…")
            .enabled(page.form().is_none() && desk.setup().is_some()),
    ]);
    let form = page.form().map(|form| self::form(page, form, desk, cx));
    column(
        [list, foot]
            .into_iter()
            .chain(form)
            .chain(parts::scope("cut", &page.scope, desk)),
    )
}

fn line(at: usize, shortcut: &Row, (keys_wide, whose_wide): (f32, f32), cx: &ViewCx) -> View {
    let look = cx.look();
    let padding = look.size.list.padding;
    let picture = shortcut
        .app
        .as_deref()
        .map(|app| icon(parts::app_icon(app), look.size.icon_small));
    let whose = match (shortcut.built_in, shortcut.only_here) {
        (true, _) => "Part of Doma",
        (_, true) => parts::ONLY_HERE,
        _ => "",
    };
    let does = text(shortcut.text.as_str()).grow();
    row([
        row([key_caps(&shortcut.keys, "+")])
            .paddings(0.0, padding, 0.0, padding)
            .width(keys_wide)
            .clip()
            .rigid(),
        row(picture.into_iter().chain([does]))
            .gap(6.0)
            .paddings(0.0, padding, 0.0, padding)
            .grow(),
        text(whose)
            .soft()
            .text_right()
            .paddings(0.0, padding, 0.0, padding)
            .width(whose_wide)
            .rigid(),
    ])
    .id(format!("settings.shortcut.{at}"))
    .name(format!("{} {}", shortcut.keys, shortcut.text))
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
        .min_width(FIELD);
    let note = label(
        "settings.shortcut.note",
        page.note(desk).unwrap_or_default(),
    );
    let foot = row([
        note.wrapped().ink(Paint::Warn).grow(),
        button("settings.shortcut.cancel", "Cancel").on_escape(),
        button("settings.shortcut.save", "Save")
            .on_return()
            .enabled(page.can_save(desk)),
    ])
    .gap(cx.look().size.button.between)
    .margins(10.0, 0.0, 0.0, 0.0);
    group(
        "settings.shortcut.new",
        "New shortcut",
        [
            parts::labeled(
                Track::Is(60.0.into()),
                [("Keys", keys), ("Opens", opens)],
                cx,
            ),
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
