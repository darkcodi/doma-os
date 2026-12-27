//! The properties of one device: how it is, its driver, and everything else that is known.

use crate::app::Sheet;
use crate::view::picture;
use crate::words;
use doma_hardware::devices::{Device, Devices, State};
use doma_toolkit::*;

/// In front of the ID of the device, in the name of the window.
pub const WINDOW: &str = "properties:";
const SHEET: &str = "device";

pub fn spec(id: &str, name: &str) -> WindowSpec {
    let [width, height] = Look::built_in().size.open.device;
    let title = format!("{name} Properties");
    let mut spec = WindowSpec::dialog(format!("{WINDOW}{id}"), title, crate::view::MAIN, width);
    spec.size = Extent::Fixed(width, height);
    spec
}

pub fn view(sheet: &Sheet, found: &Devices, device: &Device, cx: &ViewCx) -> View {
    // The computer itself has no driver.
    let mut tabs = vec![Choice::new("General").id("device.general")];
    if device.id != "computer" {
        tabs.push(Choice::new("Driver").id("device.driver"));
    }
    tabs.push(Choice::new("Details").id("device.details"));
    let tab = sheet.tab.min(tabs.len() - 1);
    let page = match tabs[tab].text.as_str() {
        "General" => general(device),
        "Driver" => driver(found, device),
        _ => details(sheet, device, cx),
    };
    let close = button("device.close", "Close").on_return().on_escape();
    doma_toolkit::sheet(SHEET, tab, tabs, page, [close])
}

pub fn heading(device: &Device) -> View {
    row([
        picture(device, 32.0),
        label("device.name", words::name(device)).wrapped().grow(),
    ])
    .gap(14.0)
    .rigid()
}

/// Names and values. An empty value is left out. The ID of each is `device.` and what it is called here.
pub fn lines<'a>(all: impl IntoIterator<Item = (&'a str, &'a str, String)>) -> View {
    let lines = all.into_iter().filter(|(_, _, value)| !value.is_empty());
    let lines = lines.map(|(id, name, value)| {
        let whole = value.clone();
        row([
            text(name)
                .width(Look::built_in().size.devices.label)
                .rigid(),
            label(format!("device.{id}"), value)
                .cut_middle()
                .tooltip(whole)
                .grow(),
        ])
        .height(16.0)
    });
    column(lines).gap(2.0).rigid()
}

pub fn facts(device: &Device) -> View {
    lines([
        ("sort", "Type:", words::sort(device).to_owned()),
        ("maker", "Maker:", device.maker.clone()),
        ("place", "Location:", words::place(&device.place)),
    ])
}

/// What is wrong, and what helps.
pub fn state(device: &Device) -> Vec<View> {
    let mut words = vec![paragraph(words::status(device)).id("device.status")];
    let advice = words::advice(device);
    if !advice.is_empty() {
        words.push(paragraph(advice).id("device.advice"));
    }
    words
}

/// The way to what helps, and the details for somebody who knows more.
pub fn ways(device: &Device) -> impl Iterator<Item = View> {
    let step = words::step(device).map(|step| button("device.step", step.words));
    step.into_iter()
        .chain([button("device.copy", "Copy as text")])
}

fn general(device: &Device) -> View {
    column([
        heading(device),
        facts(device).margins(12.0, 0.0, 4.0, 0.0),
        group(
            "device.state",
            "Device status",
            [
                column(state(device))
                    .gap(9.0)
                    .padding(6.0)
                    .surface(Part::Sunk)
                    .grow(),
                buttons(ways(device)).margins(8.0, 0.0, 0.0, 0.0),
            ],
        )
        .grow(),
    ])
    .grow()
}

fn driver(found: &Devices, device: &Device) -> View {
    let line = || separator().margins(10.0, 0.0, 10.0, 0.0).rigid();
    let more = match (&device.driver, &device.state) {
        (Some(driver), _) => vec![
            lines([
                ("driver", "Driver:", driver.name.clone()),
                ("version", "Version:", words::version(driver, &found.linux)),
                ("file", "File:", words::file(driver).to_owned()),
                ("firmware", "Firmware:", words::firmware(driver)),
            ]),
            line(),
            paragraph(
                "Drivers belong to Linux, and firmware is what runs on the device itself. Both come with Doma, so an \
                 update brings newer ones.",
            ),
            row([link("device.updates", "Doma Update")]).margins(6.0, 0.0, 0.0, 0.0),
        ],
        (None, State::Alone) => vec![paragraph(
            "This device needs no driver. Either there is nothing to drive, or programs talk to it by themselves.",
        )],
        (None, State::Works) => vec![paragraph("Another device drives this one.")],
        (None, _) => vec![column(state(device)).gap(9.0)],
    };
    column([heading(device), line(), column(more).gap(0.0)]).grow()
}

fn details(sheet: &Sheet, device: &Device, cx: &ViewCx) -> View {
    let name = Look::built_in().size.devices.fact;
    let columns = Columns::new([
        Column::new("name", "Property", name).unsorted(),
        Column::growing("value", "Value", name).unsorted(),
    ])
    .fit(cx, "device.facts");
    let list = List::new("device.facts", device.facts.len())
        .name("Details")
        .columns(&columns)
        .show(cx, |at| {
            let fact = &device.facts[at];
            columns
                .row(
                    cx,
                    [text(fact.name), text(fact.value.as_str()).cut_middle()],
                )
                .id(format!(
                    "device.fact.{}",
                    fact.name.to_lowercase().replace(' ', "-")
                ))
                .name(fact.name)
                .value(fact.value.as_str())
        })
        .bar_when_needed();
    let mut parts = vec![row([list]).align(Align::Stretch).surface(Part::Sunk).grow()];
    let has_private = device.facts.iter().any(|fact| fact.private);
    let tick = check_box(
        "device.private",
        "Copy serial numbers and addresses, too",
        sheet.private,
    );
    let copy = button("device.copy", "Copy as text");
    let foot = match has_private {
        true => row([tick, spacer(), copy]),
        false => row([spacer(), copy]),
    };
    parts.push(foot.gap(8.0).margins(8.0, 0.0, 0.0, 0.0).rigid());
    column(parts).grow()
}
