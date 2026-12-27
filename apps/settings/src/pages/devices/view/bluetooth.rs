//! The page Bluetooth as it looks.

use doma_toolkit::{
    Column, Columns, Event, Kit, List, Paint, Part, Selection, Value, View, ViewCx, What, column,
    group, named, paragraph, row, switch, text, text_field,
};

use super::{foot, inner_gap, instead};
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::devices::Body;
use crate::pages::devices::bluetooth::{self, Bluetooth, Near, Row, Sort};
use crate::pages::devices::bluetooth_page::{BluetoothPage, Msg};
use crate::view::parts::warning;

/// How wide the percents of a battery are.
const BATTERY: f32 = 60.0;
/// So many devices nearby show at once.
const NEARBY: usize = 4;

pub(crate) fn view(page: &BluetoothPage, cx: &ViewCx) -> View {
    let model = &page.model;
    let devices = match model.body() {
        Body::Rows(rows) => devices(bluetooth::DEVICES, "Devices", &rows, model.is_dimmed(), cx)
            .min_height(high(1, cx)),
        Body::Words { text, again } => {
            let again = again.then_some(bluetooth::AGAIN);
            instead("settings.bluetooth.state", text, again, cx)
        }
    };
    let on = model.switched();
    let trouble = model.trouble();
    let buttons = model.buttons();
    let content = [
        Some(switch(bluetooth::ON, "Bluetooth", on.on).enabled(on.enabled)),
        Some(devices),
        trouble.map(|text| warning(bluetooth::TROUBLE, text)),
        (!buttons.is_empty()).then(|| foot(buttons)),
        model.near().map(|near| box_of(near, model, cx)),
        Some(paragraph(
            "Paired devices belong to this computer. They are not part of your profile.",
        )),
    ];
    column(content.into_iter().flatten())
}

fn box_of(near: Near, model: &Bluetooth, cx: &ViewCx) -> View {
    let found = (!near.found.is_empty()).then(|| {
        let rows = near.found.len().min(NEARBY);
        devices(bluetooth::NEAR, "Near you", &near.found, false, cx)
            .height(high(rows, cx))
            .min_height(high(1, cx))
    });
    let code = near.code.then(|| {
        row([text_field(bluetooth::CODE, model.code())
            .name("Code")
            .width(120.0)])
    });
    let line = paragraph(near.text)
        .id("settings.bluetooth.question")
        .role(Kit::Label);
    let trouble = near.trouble;
    let content = [
        Some(line),
        code,
        found,
        trouble.map(|text| warning("settings.bluetooth.pair-trouble", &text)),
        (!near.buttons.is_empty()).then(|| foot(near.buttons)),
    ];
    group(
        "settings.bluetooth.near-you",
        "Near you",
        content.into_iter().flatten(),
    )
    .gap(inner_gap(cx))
    // Where there isn't enough room, the list in it gives way, and the one above keeps a row.
    .share(0.0)
    .min_height(0.0)
}

/// How high a list with so many rows is.
fn high(rows: usize, cx: &ViewCx) -> f32 {
    let sizes = &cx.look().size;
    // The edge has two lines above and two below.
    sizes.list.header + sizes.list.top + 4.0 + rows as f32 * sizes.row
}

/// Does what a click or a key asks for.
pub(crate) fn event(page: &mut BluetoothPage, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    match (event.id.as_str(), &event.what) {
        (bluetooth::ON, What::Change(Value::Bool(on))) => {
            page.act(cx, |bluetooth| bluetooth.switch(*on));
        }
        (bluetooth::DEVICES, What::Select(selection)) => {
            if let Some(row) = selection.single() {
                page.model.select(row);
            }
        }
        (bluetooth::DEVICES, What::Open(row)) => {
            page.model.select(*row);
            page.act(cx, Bluetooth::toggle);
        }
        (bluetooth::NEAR, What::Select(selection)) => {
            if let Some(row) = selection.single() {
                page.model.select_near(row);
            }
        }
        (bluetooth::NEAR, What::Open(row)) => {
            page.model.select_near(*row);
            page.act(cx, Bluetooth::pair);
        }
        (bluetooth::DISCONNECT, What::Activate) => page.act(cx, Bluetooth::toggle),
        (bluetooth::FORGET, What::Activate) => page.act(cx, Bluetooth::forget),
        (bluetooth::ADD, What::Activate) => page.act(cx, Bluetooth::add),
        (bluetooth::PAIR, What::Activate) => page.act(cx, Bluetooth::pair),
        (bluetooth::CODE, What::Change(Value::Text(text))) => page.model.type_code(text),
        (bluetooth::CODE, What::Submit) | (bluetooth::YES, What::Activate) => {
            page.act(cx, Bluetooth::yes);
        }
        (bluetooth::NO, What::Activate) => page.act(cx, Bluetooth::no),
        (bluetooth::AGAIN, What::Activate) => page.again(desk, cx),
        _ => {}
    }
}

/// Where a device is in one of the lists, by its name or control ID.
pub(crate) fn row_of(page: &BluetoothPage, list: &str, name: &str) -> Option<usize> {
    match list {
        bluetooth::DEVICES => page.model.row_of(name),
        bluetooth::NEAR => {
            let found = page.model.near()?.found;
            found
                .iter()
                .position(|row| row.id == name || row.name == name)
        }
        _ => None,
    }
}

fn devices(id: &str, name: &str, rows: &[Row], dimmed: bool, cx: &ViewCx) -> View {
    let selected = rows.iter().position(|row| row.selected);
    // Of a device nearby, only its name is known.
    let more = [
        Column::new("status", "Status", 150.0).unsorted(),
        Column::new("battery", "Battery", BATTERY)
            .right()
            .unsorted(),
    ];
    let more = more.into_iter().filter(|_| id != bluetooth::NEAR);
    let first = Column::growing("name", "Device", 160.0).unsorted();
    let columns = Columns::new(std::iter::once(first).chain(more)).fit(cx, id);
    List::new(id, rows.len())
        .name(name)
        .selection(&Selection::maybe(selected))
        .columns(&columns)
        .show(cx, |at| {
            let device = &rows[at];
            let cells = [
                named(icon_of(device.sort), device.name.as_str(), false).cut_end(),
                text(device.status.as_str()),
                text(device.battery.as_deref().unwrap_or_default()),
            ];
            columns
                .row(cx, cells)
                .id(device.id.as_str())
                .name(device.name.as_str())
                .value(device.status.as_str())
                .when(dimmed && !device.selected, |view| view.ink(Paint::InkOff))
        })
        .surface(Part::Sunk)
        .bar_when_needed()
}

fn icon_of(sort: Sort) -> &'static str {
    match sort {
        Sort::Speaker => "speaker",
        Sort::Headphones => "headphones",
        Sort::Keyboard => "keyboard",
        Sort::Mouse => "mouse",
        Sort::Gamepad => "gamepad",
        Sort::Phone => "phone",
        Sort::Computer => "laptop",
        Sort::Other => "bluetooth",
    }
}
