use super::parts;
use crate::desk::Desk;
use crate::disk::Item;
use crate::page::Cx;
use crate::pages::storage::{Msg, Stays, Storage};
use crate::words;
use doma_toolkit::{
    Align, Choice, Event, Justify, List, Paint, Part, Role, Selection, Track, Type, Value, View,
    ViewCx, What, button, column, drop_down, heading, icon, label, named, pie, row, swatch, text,
};

const TEMPORARY: &str = "settings.storage.temporary";
const VERSIONS: &str = "settings.storage.versions";
const CLEARED: &str = "settings.storage.cleared";
const KEEP: &str = "settings.storage.keep";
const LET_GO: &str = "settings.storage.let-go";
/// The list of what is gone after the next restart is never lower than this.
const LEAST: f32 = 58.0;

pub fn view(page: &Storage, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
    if tab == 1 {
        return stays(page, desk);
    }
    let sizes = page.parts();
    let free = page.space().map(|space| space.free);
    let parts = [
        ("kept", Paint::StorageKept, "Kept files", sizes.kept),
        (
            "temporary",
            Paint::StorageTemporary,
            "Temporary files",
            sizes.temporary,
        ),
        ("away", Paint::StorageCleared, "Cleared away", sizes.cleared),
        ("apps", Paint::StorageApps, "Apps and versions", sizes.apps),
        ("free", Paint::StorageFree, "Free space", free),
    ];
    let slices = parts
        .iter()
        .map(|(_, paint, _, size)| (*paint, size.unwrap_or(0)));
    let total = page.space().map_or(0, |space| space.total);
    let pie = pie("settings.storage.pie", total, slices)
        .name("What is on the disk")
        .value(page.space_words())
        .align_self(Align::Center);
    let disk = row([
        icon("storage", 32.0),
        column([
            text("Doma").strong(),
            label("settings.storage.space", page.space_words()),
        ]),
    ])
    .gap(8.0)
    .margins(0.0, 0.0, 6.0, 0.0);
    let legend = parts
        .iter()
        .map(|(id, paint, name, size)| key(id, *paint, name, *size));
    let above = row([
        column([disk].into_iter().chain(legend))
            .max_width(280.0)
            .grow(),
        pie.margins(0.0, 6.0, 0.0, 0.0),
    ])
    .gap(28.0)
    .rigid();
    let gone = column(
        [
            heading("Gone after the next restart")
                .margins(0.0, 0.0, 4.0, 0.0)
                .rigid(),
            items(page, cx),
        ]
        .into_iter()
        .chain(choices(page)),
    )
    .min_height(0.0)
    .grow();
    column([above, gone])
}

/// How long earlier versions and temporary files stay.
fn stays(page: &Storage, desk: &Desk) -> View {
    let away = row([
        days(page, CLEARED, Stays::Cleared, desk),
        button("settings.storage.show-cleared", "Show them…"),
    ])
    .gap(8.0);
    let stays = parts::labeled(
        Track::Fit,
        [
            (
                "Earlier versions",
                days(page, VERSIONS, Stays::Versions, desk),
            ),
            ("Temporary files of earlier boots", away),
        ],
    );
    let always = parts::words("", "The version before the current one always stays.")
        .soft()
        .margins(8.0, 0.0, 0.0, 0.0);
    // `nix/modules/journal.nix` says so.
    let journal = parts::words(
        "settings.storage.journal",
        "What Event Viewer shows stays for three months, and takes 1 GB at most.",
    )
    .soft()
    .margins(2.0, 0.0, 0.0, 0.0);
    column([stays, always, journal])
}

fn key(id: &str, paint: Paint, name: &str, size: Option<u64>) -> View {
    let size = size.map(words::size).unwrap_or_default();
    row([
        swatch(paint).size(11.0, 11.0).rigid(),
        text(name).grow(),
        label(format!("settings.storage.size.{id}"), size)
            .text(Type::Number)
            .rigid(),
    ])
    .gap(7.0)
    .height(18.0)
}

fn days(page: &Storage, id: &str, what: Stays, desk: &Desk) -> View {
    let now = page.days(what, desk);
    let choices = page.choices(what, desk);
    let chosen = choices.iter().position(|days| Some(*days) == now);
    let choices = choices
        .iter()
        .map(|days| Choice::new(words::days(*days)).id(format!("{id}.{days}")));
    drop_down(id, chosen, choices)
        .width(84.0)
        .enabled(now.is_some())
}

fn items(page: &Storage, cx: &ViewCx) -> View {
    let items = page.temporary().unwrap_or_default();
    if items.is_empty() {
        let words = match page.temporary() {
            Some(_) if !page.is_counting() => "Nothing that you would miss",
            _ => "Looking through your files",
        };
        return column([label("settings.storage.nothing", words)])
            .paddings(3.0, 6.0, 3.0, 6.0)
            .surface(Part::Sunk)
            .min_height(LEAST)
            .grow();
    }
    let at = items.iter().position(|i| Some(&*i.name) == page.selected());
    List::new(TEMPORARY, items.len())
        .name("Gone after the next restart")
        .selection(&Selection::maybe(at))
        .show(cx, |at| {
            let item = &items[at];
            let (picture, role) = match item.folder {
                true => ("folder", Role::Folder),
                false => ("text", Role::File),
            };
            let size = words::size(item.size);
            row([
                named(picture, item.name.as_str(), true).grow(),
                text(kind(item)).soft().rigid(),
                row([text(size.as_str())])
                    .justify(Justify::End)
                    .width(66.0)
                    .paddings(0.0, 6.0, 0.0, 6.0)
                    .rigid(),
            ])
            .id(format!("{TEMPORARY}.{}", item.name))
            .role(role)
            .name(item.name.as_str())
            .value(size)
            .tooltip("A double click shows it in Explorer")
        })
        .surface(Part::Sunk)
        .min_height(LEAST)
        .bar_when_needed()
}

/// What it is. Few people know the hidden ones, and nobody has made them by hand.
fn kind(item: &Item) -> &'static str {
    match (item.name.starts_with('.'), item.folder) {
        (true, true) => "Folder of an app",
        (true, false) => "File of an app",
        (false, true) => "Folder",
        (false, false) => "File",
    }
}

/// What can be done about the selected one. Nothing is there if the list is empty.
fn choices(page: &Storage) -> Option<View> {
    page.temporary().filter(|items| !items.is_empty())?;
    let chosen = page.chosen();
    Some(
        row([
            button(KEEP, "Keep after restart").enabled(chosen.is_some_and(|item| item.folder)),
            button(LET_GO, "Don't warn again").enabled(chosen.is_some()),
        ])
        .gap(8.0)
        .margins(6.0, 0.0, 0.0, 0.0)
        .rigid(),
    )
}

pub fn event(page: &mut Storage, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    let id = event.id.as_str();
    let what = match id {
        VERSIONS => Some(Stays::Versions),
        CLEARED => Some(Stays::Cleared),
        _ => None,
    };
    match (what, &event.what) {
        (Some(what), What::Change(Value::Choice(at))) => {
            if let Some(days) = page.choices(what, desk).get(*at) {
                page.set_days(what, *days, desk, cx);
            }
        }
        (None, What::Activate) if id == "settings.storage.show-cleared" => page.show_cleared(cx),
        (None, What::Activate) if id == KEEP => page.keep(cx),
        (None, What::Activate) if id == LET_GO => page.let_go(cx),
        (None, What::Select(selection)) if id == TEMPORARY => {
            if let Some(at) = selection.single() {
                page.select(at);
            }
        }
        (None, What::Open(at)) if id == TEMPORARY => page.show_item(*at, cx),
        _ => {}
    }
}

/// The row of something that is gone after the next restart.
pub fn row_of(page: &Storage, list: &str, name: &str) -> Option<usize> {
    let mut items = page.temporary()?.iter();
    items
        .position(|item| item.name == name)
        .filter(|_| list == TEMPORARY)
}
