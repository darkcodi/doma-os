//! Keyboard Properties, after the property sheet of Windows 2000.

use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::keyboard::{ADD, HARDWARE_TAB, Keyboard, LAYOUTS_TAB, MOST_LAYOUTS, Msg, Slider};
use doma_devices::words as of_devices;
use doma_layouts::badge;
use doma_profile::{CapsLock, NextLayout};
use doma_toolkit::{
    Align, Column, Columns, Control, DrawCx, Event, List, Paint, Part, Picture, Role, Selection,
    Value, View, ViewCx, What, WindowSpec, button, buttons, check_box, column, drop_down, facts,
    group, icon, item_name, link, paragraph, radio, radios_across, row, slider, spacer, text,
    text_field,
};
use std::sync::Arc;

const AFTER: &str = "settings.keyboard.repeat-after";
const RATE: &str = "settings.keyboard.repeats-per-second";
pub const TRY: &str = "settings.keyboard.try";
const LIGHT: &str = "settings.keyboard.light";
const NUM_LOCK: &str = "settings.keyboard.num-lock";
const LAYOUTS: &str = "settings.keyboard.layouts";
const ADD_ONE: &str = "settings.keyboard.add";
const REMOVE: &str = "settings.keyboard.remove";
const FIRST: &str = "settings.keyboard.make-first";
const NEXT: &str = "settings.keyboard.next-layout";
const SHOW: &str = "settings.keyboard.show-layout";
const CAPS_LOCK: &str = "settings.keyboard.caps-lock";
const DEVICES: &str = "settings.keyboard.hardware";
const DEVICE_MANAGER: &str = "settings.keyboard.device-manager";
const REGION: &str = "settings.keyboard.region";
const SHORTCUTS: &str = "settings.keyboard.shortcuts";
const DO_ADD: &str = "settings.keyboard.add.ok";
const CANCEL: &str = "settings.keyboard.add.cancel";

/// The words before a drop-down, and the drop-down.
const WORDS: f32 = 94.0;
const WIDE: f32 = 150.0;
/// The picture of the keys in the window for one more layout, and that window.
const KEYS: f32 = 390.0;
const PADDING: f32 = 12.0;

/// The control of a place, by the last part of an address.
pub fn control(place: &str) -> Option<String> {
    let known = [
        AFTER, TRY, LIGHT, NUM_LOCK, LAYOUTS, ADD_ONE, NEXT, SHOW, CAPS_LOCK, DEVICES,
    ];
    let mut known = known.into_iter();
    known
        .find(|id| id.strip_prefix("settings.keyboard.") == Some(place))
        .map(str::to_owned)
}

pub fn view(page: &Keyboard, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
    match tab {
        LAYOUTS_TAB => layouts(page, desk, cx),
        HARDWARE_TAB => hardware(page, cx),
        _ => speed(page, desk),
    }
}

/// A drawing that only this page has.
#[derive(Debug, Clone, PartialEq)]
struct Drawn(&'static str);

impl Control for Drawn {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let (width, height) = (place.width as u32, place.height as u32);
        if let Some(picture) = Picture::from_svg(self.0, width, height) {
            cx.picture(Arc::new(picture), place);
        }
    }
}

fn drawn(svg: &'static str) -> View {
    View::of("", Role::None, Drawn(svg))
        .size(32.0, 32.0)
        .rigid()
}

fn speed(page: &Keyboard, desk: &Desk) -> View {
    let ready = desk.setup().is_some();
    let one = |svg, words: &str, id: &str, which: Slider, ends: [&str; 2]| {
        let (at, value) = page.slider(which, desk).unwrap_or_default();
        let value = match which {
            Slider::After => format!("{value} milliseconds"),
            Slider::Rate => format!("{value} times a second"),
        };
        let knob = slider(id, words, at as f64, 0.0..=10.0)
            .steps(1.0)
            .value(value)
            .enabled(ready)
            .width(190.0)
            .rigid();
        let line = row([
            text(ends[0]).width(32.0).rigid(),
            knob,
            text(ends[1]).rigid(),
        ])
        .gap(8.0);
        row([drawn(svg), column([text(words), line]).gap(3.0)]).gap(14.0)
    };
    let held = column([
        one(
            include_str!("../../assets/keyboard/delay.svg"),
            "Until a held key repeats:",
            AFTER,
            Slider::After,
            ["Long", "Short"],
        ),
        one(
            include_str!("../../assets/keyboard/rate.svg"),
            "How fast it repeats:",
            RATE,
            Slider::Rate,
            ["Slow", "Fast"],
        ),
        column([
            text("Click here and hold a key to try it:"),
            text_field(TRY, page.tried.as_str()).name("Click here and hold a key to try it"),
        ])
        .gap(3.0),
    ])
    .gap(10.0);
    let mut parts = vec![group("settings.keyboard.held", "Held keys", [held])];
    let lights = page.lights();
    if !lights.is_empty() {
        let now = page.light();
        let choices = lights.iter().enumerate();
        let choices =
            choices.map(|(at, (name, _))| radio(format!("{LIGHT}.{at}"), *name, now == Some(at)));
        let light = row([
            icon("tray-keyboard-light", 16.0),
            radios_across(LIGHT, "Light of the keys", choices),
        ]);
        parts.push(group(
            "settings.keyboard.lights",
            "Light of the keys",
            [light.gap(14.0)],
        ));
    }
    let num_lock = desk.setup().is_some_and(|setup| setup.keyboard.num_lock);
    parts.push(group(
        "settings.keyboard.numbers",
        "Keys with numbers",
        [check_box(NUM_LOCK, "Num Lock is on after the start", num_lock).enabled(ready)],
    ));
    column(parts)
}

fn layouts(page: &Keyboard, desk: &Desk, cx: &ViewCx) -> View {
    let all = page.layouts(desk);
    let chosen = page.chosen(desk);
    let list = List::new(LAYOUTS, all.len())
        .name("Keyboard layouts")
        .selection(&Selection::maybe(chosen))
        .rows_like(Part::Row)
        .show(cx, |at| {
            let name = page.name(&all[at]).unwrap_or_default();
            let first = if at == 0 { "First after the start" } else { "" };
            row([
                badge(&name),
                text(name.as_str()).grow(),
                text(first).rigid(),
            ])
            .gap(6.0)
            .paddings(0.0, 6.0, 0.0, 4.0)
            .id(format!("settings.keyboard.layout.{}", all[at]))
            .name(name)
        })
        .surface(Part::Sunk)
        .bar_when_needed()
        .height(60.0);
    let add = button(ADD_ONE, "Add…").enabled(page.can_add(desk));
    let add = match all.len() < MOST_LAYOUTS {
        true => add,
        false => add.tooltip("A keyboard has room for four layouts."),
    };
    let buttons = row([
        add,
        button(REMOVE, "Remove").enabled(all.len() > 1),
        button(FIRST, "Make it the first").enabled(chosen.is_some_and(|at| at > 0)),
    ])
    .gap(6.0);
    let (sign, words) = match page.first_without_latin(desk) {
        Some(name) if page.has_no_latin(desk) => (
            "warning",
            format!("{name} has no Latin letters, so English (US) is there, too, for passwords. The passphrase of the disk is typed with {name} after an activation and a restart."),
        ),
        Some(name) => (
            "warning",
            format!("{name} has no Latin letters. If the passphrase of the disk has some, you can't type it after an activation and a restart."),
        ),
        None => (
            "lock",
            "The passphrase of the disk is typed with the first one. A change of that needs an activation and a restart.".into(),
        ),
    };
    let about = paragraph(words).id("settings.keyboard.disk").soft().grow();
    let disk = row([icon(sign, 16.0).rigid(), about])
        .gap(8.0)
        .align(Align::Start);
    column([
        group(
            "settings.keyboard.all",
            "Keyboard layouts",
            [column([list, buttons, disk]).gap(8.0)],
        ),
        group(
            "settings.keyboard.change-over",
            "Change over to the next one",
            [change_over(page, desk)],
        ),
        group(
            "settings.keyboard.caps",
            "Caps Lock",
            [caps_lock(page, desk)],
        ),
        row([
            text("The language of your apps is in").rigid(),
            link(REGION, "Regional Options"),
        ])
        .gap(4.0),
    ])
}

/// Words, and what to choose for them.
fn choose(words: &str, list: View) -> View {
    row([
        text(words).width(WORDS).rigid(),
        list.name(words).width(WIDE).rigid(),
    ])
    .gap(8.0)
}

fn change_over(page: &Keyboard, desk: &Desk) -> View {
    let keys = desk.setup().map(|setup| setup.keyboard);
    let now = keys.map(|keys| keys.next_layout);
    let at = NextLayout::ALL.iter().position(|one| Some(*one) == now);
    let list = drop_down(NEXT, at, NextLayout::ALL.map(NextLayout::title));
    let mut parts = vec![choose("With the keys", list.enabled(keys.is_some()))];
    if let Some(keys) = page.taken(desk) {
        let words = format!("{keys} belongs to");
        parts.push(
            row([
                text(words)
                    .id("settings.keyboard.taken")
                    .ink(Paint::Warn)
                    .rigid(),
                link(SHORTCUTS, "a shortcut of your own"),
            ])
            .gap(4.0),
        );
    }
    let shows = keys.is_some_and(|keys| keys.show_layout);
    let show = check_box(SHOW, "Show the layout in the taskbar", shows);
    parts.push(show.enabled(keys.is_some()));
    column(parts).gap(6.0)
}

fn caps_lock(page: &Keyboard, desk: &Desk) -> View {
    let changes_over = page.caps_lock_changes_over(desk);
    let now = desk.setup().map(|setup| setup.keyboard.caps_lock);
    let at = CapsLock::ALL.iter().position(|one| Some(*one) == now);
    let list = drop_down(
        CAPS_LOCK,
        at.filter(|_| !changes_over),
        CapsLock::ALL.map(CapsLock::title),
    );
    let list = match changes_over {
        true => list.unchosen("Changes the layout"),
        false => list,
    };
    choose("This key", list.enabled(now.is_some() && !changes_over))
}

/// What there is to type on, and more about the one that is chosen. Device Manager has the rest.
fn hardware(page: &Keyboard, cx: &ViewCx) -> View {
    let devices = &page.devices;
    let chosen = (page.device < devices.len()).then_some(page.device);
    let columns = Columns::new([
        Column::growing("name", "Name", 150.0).unsorted(),
        Column::new("type", "Type", 104.0).unsorted(),
    ])
    .fit(cx, DEVICES);
    let list = List::new(DEVICES, devices.len())
        .name("Devices")
        .selection(&Selection::maybe(chosen))
        .columns(&columns)
        .show(cx, |at| {
            let name = of_devices::name(&devices[at]);
            let first = row([icon("keyboard", 16.0), item_name(name.as_str())]).gap(3.0);
            columns
                .row(cx, [first, text(of_devices::sort(&devices[at]))])
                .id(format!("settings.keyboard.device.{at}"))
                .name(name)
        })
        .surface(Part::Sunk)
        .bar_when_needed()
        .height(98.0);
    let about = match chosen.map(|at| &devices[at]) {
        Some(device) => {
            let maker = match device.maker.as_str() {
                "" => "Not known",
                maker => maker,
            };
            let place = of_devices::place(&device.place);
            let status = of_devices::status(device);
            facts([("Made by:", maker), ("Place:", &place), ("State:", &status)])
        }
        None => text("There is no keyboard.")
            .id("settings.keyboard.none")
            .soft(),
    };
    let more = row([spacer(), button(DEVICE_MANAGER, "Device Manager…").rigid()])
        .margins(14.0, 0.0, 0.0, 0.0);
    column([
        column([text("Devices:"), list]).gap(4.0),
        group(
            "settings.keyboard.device",
            "About this device",
            [about, more],
        ),
    ])
}

pub fn add_window() -> WindowSpec {
    WindowSpec::dialog(ADD, "Add a layout", WINDOW, KEYS + 2.0 * PADDING).icon("keyboard")
}

/// One more layout. The picture shows it before anybody has to type with it.
pub fn add_view(page: &Keyboard, desk: &Desk, cx: &ViewCx) -> View {
    let Some(add) = &page.add else {
        return View::new();
    };
    let legend = match (page.new_layout(desk), add.name()) {
        (None, Some(name)) => format!("You have {name} already."),
        _ => add.legend(),
    };
    let foot = buttons([
        button(DO_ADD, "Add")
            .on_return()
            .enabled(page.new_layout(desk).is_some()),
        button(CANCEL, "Cancel").on_escape(),
    ]);
    let mut parts = vec![add.search(), add.rows(94.0, cx)];
    parts.extend(add.picture(KEYS));
    // The line is there before it says something, so that nothing moves.
    let legend = text(legend).id("settings.keyboard.add.legend").soft();
    parts.push(legend.height(16.0));
    parts.push(foot.margins(4.0, 0.0, 0.0, 0.0));
    column(parts).gap(9.0).padding(PADDING)
}

pub fn event(page: &mut Keyboard, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    if event.window == ADD {
        match (event.id.as_str(), &event.what) {
            (DO_ADD, What::Activate) => page.add_layout(desk, cx),
            (id, What::Open(_)) if page.add.as_ref().is_some_and(|add| add.list_id() == id) => {
                page.add_layout(desk, cx);
            }
            (CANCEL, What::Activate) | ("", What::Close | What::Cancel) => page.add = None,
            _ => {
                if let Some(add) = &mut page.add
                    && add.event(event)
                    && let Some(row) = add.row()
                {
                    cx.reveal_in(ADD, add.list_id(), row);
                }
            }
        }
        return;
    }
    let slider = |id: &str| match id {
        AFTER => Some(Slider::After),
        RATE => Some(Slider::Rate),
        _ => None,
    };
    match (event.id.as_str(), &event.what) {
        (id, What::Change(Value::Number(to))) => {
            if let Some(slider) = slider(id) {
                page.slide(slider, *to);
            }
        }
        (AFTER | RATE, What::Submit) => page.let_go(desk, cx),
        (TRY, What::Change(Value::Text(typed))) => page.tried.clone_from(typed),
        (TRY, What::Cancel) => page.tried.clear(),
        (NUM_LOCK, What::Change(Value::Bool(on))) => {
            page.set("keyboard.num-lock", *on, desk, cx);
        }
        (SHOW, What::Change(Value::Bool(on))) => page.set("keyboard.show-layout", *on, desk, cx),
        (LAYOUTS, What::Select(rows)) => {
            if let Some(row) = rows.lead.or(rows.single()) {
                page.row = row;
            }
        }
        (ADD_ONE, What::Activate) => page.ask_for_layout(desk, cx),
        (REMOVE, What::Activate) => page.remove(desk, cx),
        (FIRST, What::Activate) => page.make_first(desk, cx),
        (NEXT, What::Change(Value::Choice(at))) => {
            if let Some(next) = NextLayout::ALL.get(*at) {
                page.set_next(*next, desk, cx);
            }
        }
        (CAPS_LOCK, What::Change(Value::Choice(at))) => {
            if let Some(caps_lock) = CapsLock::ALL.get(*at) {
                page.set_caps_lock(*caps_lock, desk, cx);
            }
        }
        (DEVICES, What::Select(rows)) => {
            if let Some(row) = rows.lead.or(rows.single()) {
                page.device = row;
            }
        }
        (DEVICES, What::Open(_)) | (DEVICE_MANAGER, What::Activate) => {
            cx.open("devices", Vec::new());
        }
        (REGION, What::Activate) => cx.open("settings", vec!["doma:settings/region".into()]),
        (SHORTCUTS, What::Activate) => cx.open("settings", vec!["doma:settings/shortcuts".into()]),
        (id, What::Change(Value::Bool(true))) => {
            let light = id
                .strip_prefix(LIGHT)
                .and_then(|end| end.strip_prefix('.')?.parse().ok());
            if let Some(at) = light {
                page.set_light(at, cx);
            }
        }
        _ => {}
    }
}
