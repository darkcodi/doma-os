//! The window with the tree of all devices.

use crate::app::{By, DeviceManager, Node, key};
use crate::words;
use doma_hardware::devices::{Device, State};
use doma_toolkit::*;

pub const MAIN: &str = "main";
pub const TROUBLE: &str = "trouble";
pub const LIST: &str = "devices.list";

pub fn spec() -> WindowSpec {
    let [width, height] = Look::built_in().size.open.devices;
    WindowSpec::new(MAIN, "Device Manager", width, height).min_size(260.0, 200.0)
}

pub fn main(app: &DeviceManager, cx: &ViewCx) -> View {
    column([
        menus(app),
        tools(app),
        row([tree(app, cx)])
            .align(Align::Stretch)
            .surface(Part::Sunk)
            .grow(),
        status(app),
    ])
}

fn menus(app: &DeviceManager) -> View {
    let none = app.device().is_none();
    let nothing = app.found.is_none();
    let by = |id: &str, words: &str, by: By| MenuItem::new(id, words).chosen(app.by == by);
    menu_bar([
        Menu::new(
            "devices.menu.action",
            "Action",
            [
                MenuItem::new("devices.scan", "Scan for changes").keys("F5"),
                MenuItem::line(),
                MenuItem::new("devices.copy", "Copy as text")
                    .keys("Ctrl+C")
                    .disabled(none),
                MenuItem::new("devices.copy-all", "Copy the whole list as text").disabled(nothing),
                MenuItem::line(),
                MenuItem::new("devices.properties", "Properties")
                    .keys("Alt+Return")
                    .disabled(none),
                MenuItem::line(),
                MenuItem::new("devices.close", "Close").keys("Alt+W"),
            ],
        ),
        Menu::new(
            "devices.menu.view",
            "View",
            [
                by("devices.by-sort", "Devices by type", By::Sort),
                by(
                    "devices.by-connection",
                    "Devices by connection",
                    By::Connection,
                ),
            ],
        ),
        Menu::help("devices"),
    ])
}

/// What a right-click on a device offers.
pub fn row_menu(app: &DeviceManager) -> Vec<MenuItem> {
    if app.device().is_none() {
        return vec![MenuItem::new("devices.scan", "Scan for changes")];
    }
    vec![
        MenuItem::new("devices.properties", "Properties").bold(),
        MenuItem::new("devices.copy", "Copy as text"),
    ]
}

fn tools(app: &DeviceManager) -> View {
    let none = app.device().is_none();
    tool_bar([
        tool("devices.properties", "properties")
            .words("Properties")
            .disabled(none),
        tool("devices.copy", "copy")
            .tip("Copy as text")
            .disabled(none),
        tool_line(),
        tool("devices.scan", "scan").tip("Scan for changes"),
    ])
}

/// What a row of the tree says.
pub fn name(app: &DeviceManager, node: &Node) -> String {
    let found = app.found.as_ref();
    match node {
        Node::Computer => found
            .map(|found| words::name(&found.computer))
            .unwrap_or_default(),
        Node::Group(group) => words::group(*group).0.into(),
        Node::Device(id) => {
            let device = found.and_then(|found| found.get(id));
            device.map(words::name).unwrap_or_default()
        }
    }
}

/// The icon of a device, with a yellow mark if something is wrong with it, and a red cross while it is off.
pub fn picture(device: &Device, size: f32) -> View {
    let plain = icon(words::icon(device), size);
    let badge = match device.state {
        State::Problem(_) => "badge-warning",
        State::Off { .. } => "badge-off",
        _ => return plain,
    };
    stack([plain, icon(badge, size)])
        .size(size, size)
        .rigid()
        .on_purpose(Flaw::Covered)
}

pub fn tree(app: &DeviceManager, cx: &ViewCx) -> View {
    let (rows, branches) = app.rows();
    let chosen = app.chosen.as_deref();
    let chosen = rows
        .iter()
        .position(|node| Some(key(node).as_str()) == chosen);
    List::new(LIST, rows.len())
        .name("Devices")
        .selection(&Selection::maybe(chosen))
        .tree(&branches)
        .typing()
        .menu_on_rows()
        .show(cx, |at| {
            let node = &rows[at];
            let name = name(app, node);
            let device = match node {
                Node::Device(id) => app.found.as_ref().and_then(|found| found.get(id)),
                _ => None,
            };
            let picture = match (node, device) {
                (_, Some(device)) => picture(device, 16.0),
                (Node::Group(group), _) => icon(words::group(*group).2, 16.0),
                _ => icon("computer", 16.0),
            };
            let row = named_with(picture, name.as_str())
                .id(format!("devices.{}", key(node)))
                .name(name);
            match device.map(words::short) {
                None | Some("") => row,
                Some(short) => row.value(short),
            }
            .with_menu()
        })
        .with_menu()
        .first_focus()
        .bar_when_needed()
}

fn status(app: &DeviceManager) -> View {
    let Some(found) = &app.found else {
        return status_bar([label("devices.status", "Looking for devices...")]);
    };
    let sum = label("devices.sum", words::sum(found));
    let sum = match found.problems().count() {
        0 => row([sum]),
        _ => row([icon("warning", 16.0), sum]).gap(4.0),
    };
    status_bar([
        label("devices.status", words::devices(found.all.len())),
        sum.width(Look::built_in().size.devices.sum),
    ])
}
