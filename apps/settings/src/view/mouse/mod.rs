//! Mouse Properties, after the property sheet of Windows 2000.

mod drawn;
mod pointers;

use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::mouse::{Mouse, Msg, Slider, Tab};
use crate::view::parts::words;
use doma_devices::words as of_devices;
use doma_hardware::devices::{Device, Pointing};
use doma_profile::{MiddleButton, RightButton};
use doma_toolkit::{
    Align, Choice, Column, Columns, Event, Kit, List, Part, Selection, Value, View, ViewCx, What,
    button, check_box, column, drop_down, facts, group, icon, item_name, paragraph, radio, radios,
    radios_across, row, scroll, slider, spacer, text,
};
use drawn::{Drawing, drawn};

const HAND: &str = "settings.mouse.hand";
const OPENS: &str = "settings.mouse.opens";
const HOUSES: &str = "settings.mouse.houses";
const DEVICES: &str = "settings.mouse.devices";
const RIGHT_BUTTON: &str = "settings.mouse.right-button";
const SCROLLING: &str = "settings.mouse.scrolling";
const MIDDLE_BUTTON: &str = "settings.mouse.middle-button";
const ACCELERATION: &str = "settings.mouse.acceleration";

/// Where its switches are, by the end of their IDs, and the key of each in the profile.
const SWITCHES: [(&str, &str); 7] = [
    ("ctrl", "mouse.ctrl-shows-pointer"),
    ("wheel", "mouse.reverse-wheel"),
    ("touchpad", "touchpad.on"),
    ("off-with-mouse", "touchpad.off-with-mouse"),
    ("typing", "touchpad.ignore-while-typing"),
    ("tap", "touchpad.tap"),
    ("trackpoint", "trackpoint.on"),
];

pub fn view(page: &Mouse, tab: Tab, desk: &Desk, cx: &ViewCx) -> View {
    match tab {
        Tab::Buttons => buttons(page, desk),
        Tab::Pointers => pointers::view(page, desk, cx),
        Tab::Motion => motion(page, desk),
        Tab::Touchpad => touchpad(page, desk),
        Tab::TrackPoint => trackpoint(page, desk),
        Tab::Hardware => hardware(page, cx),
    }
}

fn switch(id: &str, words: &str, on: Option<bool>) -> View {
    check_box(format!("settings.mouse.{id}"), words, on == Some(true)).enabled(on.is_some())
}

/// Why something still works that is off. At the end of a tab, so that nothing moves away under the pointer.
fn stays_on(
    page: &Mouse,
    kind: Pointing,
    name: &str,
    on: Option<bool>,
    desk: &Desk,
) -> Option<View> {
    let stays = on == Some(false) && page.is_the_last(kind, desk);
    let says = format!("The {name} stays on while nothing else moves the pointer.");
    stays.then(|| words("settings.mouse.stays-on", says).soft())
}

/// Two choices, below each other or beside each other. Their IDs end with 0 and 1.
fn either(id: &str, name: &str, now: Option<usize>, words: [&str; 2], across: bool) -> View {
    let choices = words.into_iter().enumerate().map(|(at, words)| {
        radio(format!("{id}.{at}"), words, now == Some(at)).enabled(now.is_some())
    });
    match across {
        true => radios_across(id, name, choices),
        false => radios(id, name, choices).gap(4.0),
    }
}

/// A slider with a word at each end.
fn speed(page: &Mouse, which: Slider, width: f32, on: bool, desk: &Desk) -> View {
    let (id, name) = match which {
        Slider::Mouse => ("speed", "Speed of the mouse"),
        Slider::Touchpad => ("touchpad.speed", "Speed of the touchpad"),
        Slider::TrackPoint => ("trackpoint.speed", "Speed of the TrackPoint"),
        Slider::DoubleClick => ("double-click", "Speed of a double-click"),
    };
    let at = page.at(which, desk);
    let (least, most, step) = which.range();
    let now = at.unwrap_or(match which {
        Slider::DoubleClick => -400,
        _ => 0,
    });
    row([
        text("Slow").rigid(),
        slider(
            format!("settings.mouse.{id}"),
            name,
            now.into(),
            least.into()..=most.into(),
        )
        .steps(step.into())
        .value(which.words(now))
        .enabled(on && at.is_some())
        .width(width)
        .rigid(),
        text("Fast").rigid(),
    ])
    .gap(10.0)
}

fn beside(drawing: Drawing, inside: View) -> View {
    row([drawn(drawing, 32.0, 32.0), inside.grow()])
        .gap(12.0)
        .align(Align::Start)
}

fn buttons(page: &Mouse, desk: &Desk) -> View {
    let mouse = desk.setup().map(|setup| setup.mouse);
    let left_handed = mouse.is_some_and(|mouse| mouse.left_handed);
    let side = |id: &str, title: &str, chooses: bool| {
        let does: &[&str] = match chooses {
            true => &["  -  Choose", "  -  Drag"],
            false => &["  -  Menu"],
        };
        let lines = does.iter().map(|does| text(*does));
        column(std::iter::once(text(title)).chain(lines))
            .gap(1.0)
            .id(format!("settings.mouse.{id}"))
            .width(118.0)
            .rigid()
    };
    let hands = either(
        HAND,
        "Buttons",
        mouse.map(|mouse| mouse.left_handed.into()),
        ["Right-handed", "Left-handed"],
        true,
    );
    let sides = row([
        side("left", "Left button:", !left_handed),
        drawn(Drawing::Mouse { left_handed }, 84.0, 84.0),
        side("right", "Right button:", left_handed),
    ])
    .gap(12.0)
    .align(Align::Start)
    .margins(6.0, 0.0, 0.0, 6.0);
    let opens = either(
        OPENS,
        "Files and folders",
        mouse.map(|mouse| (!mouse.one_click).into()),
        [
            "One click opens an item (pointing at it selects it)",
            "A double-click opens an item (one click selects it)",
        ],
        false,
    );
    let houses = row([drawn(Drawing::Houses { lit: page.lights }, 48.0, 48.0)])
        .surface(Part::Sunk)
        .padding(6.0)
        .clickable()
        .id(HOUSES)
        .name(match page.lights {
            true => "Houses with their lights on",
            false => "Houses with their lights off",
        })
        .role(Kit::Button)
        .rigid();
    let double_click = row([
        column([
            speed(page, Slider::DoubleClick, 120.0, true, desk),
            text("Double-click the houses to try it.").soft(),
            text("Their lights go on, or off.").soft(),
        ])
        .gap(4.0)
        .grow(),
        houses,
    ])
    .gap(12.0);
    column([
        group("settings.mouse.buttons", "Buttons", [hands, sides]),
        group(
            "settings.mouse.files",
            "Files and folders",
            [beside(Drawing::File, opens)],
        ),
        group(
            "settings.mouse.double",
            "Speed of a double-click",
            [double_click],
        ),
        // The buttons themselves change for all apps.
        words(
            "settings.mouse.own-windows",
            "The last two count in Doma's own windows, not in other apps.",
        )
        .soft(),
    ])
}

fn motion(page: &Mouse, desk: &Desk) -> View {
    let mouse = desk.setup().map(|setup| setup.mouse);
    let elsewhere = match (page.has_touchpad(), page.has_trackpoint()) {
        (true, true) => Some("The touchpad and the TrackPoint have tabs of their own."),
        (true, false) => Some("The touchpad has a tab of its own."),
        (false, true) => Some("The TrackPoint has a tab of its own."),
        (false, false) => None,
    };
    let elsewhere = elsewhere.map(|says| words("settings.mouse.elsewhere", says).soft());
    let pace = [speed(page, Slider::Mouse, 160.0, true, desk)]
        .into_iter()
        .chain(elsewhere);
    let accelerates = either(
        ACCELERATION,
        "Acceleration",
        mouse.map(|mouse| mouse.acceleration.into()),
        ["Off", "On"],
        true,
    );
    column([
        group(
            "settings.mouse.pace",
            "Speed",
            [beside(Drawing::Pointer, column(pace).gap(8.0))],
        ),
        group(
            "settings.mouse.accelerates",
            "Acceleration",
            [beside(
                Drawing::Fast,
                column([
                    paragraph("When the hand moves faster, the pointer goes further."),
                    accelerates,
                ])
                .gap(8.0),
            )],
        ),
        group(
            "settings.mouse.turning",
            "Scrolling",
            [switch(
                "wheel",
                "Turn the direction of the wheel around",
                mouse.map(|mouse| mouse.reverse_wheel),
            )],
        ),
    ])
}

fn touchpad(page: &Mouse, desk: &Desk) -> View {
    let touchpad = desk.setup().map(|setup| setup.touchpad);
    // What a touchpad does that is off can't be tried.
    let while_on = touchpad.filter(|touchpad| touchpad.on);
    let is_on = while_on.is_some();
    let corner = touchpad.is_none_or(|touchpad| touchpad.right_button == RightButton::Corner);
    let right = touchpad.and_then(|touchpad| {
        let all = &RightButton::ALL;
        all.iter().position(|one| *one == touchpad.right_button)
    });
    let rights = RightButton::ALL.map(|one| Choice::new(one.title()));
    let about = |on: fn(&doma_profile::Touchpad) -> bool| touchpad.as_ref().map(on);
    let of_an_active_one = |id: &str, words: &str, on: Option<bool>| {
        let view = switch(id, words, on);
        match is_on {
            true => view,
            false => view.enabled(false),
        }
    };
    let head = row([
        drawn(Drawing::Touchpad { corner }, 112.0, 78.0),
        column([
            switch("touchpad", "Use the touchpad", about(|it| it.on)),
            of_an_active_one(
                "off-with-mouse",
                "Off while a mouse is plugged in",
                about(|it| it.off_with_mouse),
            ),
            of_an_active_one(
                "typing",
                "Ignore it while I type",
                about(|it| it.ignore_while_typing),
            ),
            speed(page, Slider::Touchpad, 104.0, is_on, desk).margins(4.0, 0.0, 0.0, 0.0),
        ])
        .gap(4.0)
        .grow(),
    ])
    .gap(14.0)
    .align(Align::Start);
    let fingers = column([
        of_an_active_one(
            "tap",
            "A tap is a click, a tap with two fingers opens the menu",
            about(|it| it.tap),
        ),
        row([
            text("The right button is").rigid(),
            drop_down(RIGHT_BUTTON, right, rights)
                .name("The right button is")
                .enabled(is_on)
                .width(170.0)
                .rigid(),
        ])
        .gap(8.0),
    ])
    .gap(7.0);
    let follows = either(
        SCROLLING,
        "Scrolling with two fingers",
        touchpad.map(|touchpad| (!touchpad.page_follows_fingers).into()),
        [
            "The page follows the fingers, as on a phone",
            "The scroll bar follows the fingers, as with a wheel",
        ],
        false,
    );
    let parts = [
        head,
        group("settings.mouse.fingers", "Tap and click", [fingers]),
        group(
            "settings.mouse.scrolls",
            "Scrolling with two fingers",
            [match is_on {
                true => follows,
                false => follows.enabled(false),
            }],
        ),
    ];
    let on = about(|it| it.on);
    let why = stays_on(page, Pointing::Touchpad, "touchpad", on, desk);
    column(parts.into_iter().chain(why))
}

fn trackpoint(page: &Mouse, desk: &Desk) -> View {
    let trackpoint = desk.setup().map(|setup| setup.trackpoint);
    let is_on = trackpoint.is_some_and(|trackpoint| trackpoint.on);
    let scrolls = trackpoint.map(|trackpoint| trackpoint.middle_button == MiddleButton::Scroll);
    let head = row([
        drawn(
            Drawing::TrackPoint {
                middle: scrolls != Some(false),
            },
            150.0,
            104.0,
        ),
        column([
            switch(
                "trackpoint",
                "Use the TrackPoint",
                trackpoint.map(|trackpoint| trackpoint.on),
            ),
            text("Speed").margins(8.0, 0.0, 0.0, 0.0),
            speed(page, Slider::TrackPoint, 96.0, is_on, desk),
        ])
        .gap(4.0)
        .grow(),
    ])
    .gap(14.0)
    .align(Align::Start);
    let middle = either(
        MIDDLE_BUTTON,
        "The middle button",
        scrolls.map(|scrolls| (!scrolls).into()),
        [
            "Held down, it scrolls. A short press pastes or opens in a new tab",
            "It is only a button, so that something can be dragged with it",
        ],
        false,
    );
    let text_to_scroll = "Scroll this text with what you have just set. The boats come in at dawn, one after the other, and the gulls are already waiting on the pier. By nine the market is full, and by noon it is empty again. Then somebody washes the stones, and the cats come out of the boathouse to see what is left.";
    let try_it = row([
        text("Try it here:").rigid(),
        scroll("settings.mouse.try", paragraph(text_to_scroll).padding(4.0))
            .name("A text to scroll")
            .height(42.0)
            .surface(Part::Sunk)
            .grow(),
    ])
    .gap(8.0);
    let parts = [
        head,
        group(
            "settings.mouse.middle",
            "The middle button",
            [match is_on {
                true => middle,
                false => middle.enabled(false),
            }],
        ),
        try_it,
    ];
    let on = trackpoint.map(|trackpoint| trackpoint.on);
    let why = stays_on(page, Pointing::Stick, "TrackPoint", on, desk);
    column(parts.into_iter().chain(why))
}

fn kind(device: &Device) -> &'static str {
    match device.pointing {
        Some(Pointing::Touchpad) => "Touchpad",
        Some(Pointing::Stick) => "TrackPoint",
        _ => "Mouse",
    }
}

/// What there is, and more about the one that is chosen. Device Manager has the rest.
fn hardware(page: &Mouse, cx: &ViewCx) -> View {
    let devices = page.devices();
    let columns = Columns::new([
        Column::growing("name", "Name", 150.0).unsorted(),
        Column::new("type", "Type", 104.0).unsorted(),
    ])
    .fit(cx, DEVICES);
    let list = List::new(DEVICES, devices.len())
        .name("Devices")
        .selection(&Selection::maybe(page.chosen()))
        .columns(&columns)
        .show(cx, |at| {
            let device = &devices[at];
            let name = of_devices::name(device);
            let first = row([icon("mouse", 16.0), item_name(name.as_str())]).gap(3.0);
            columns
                .row(cx, [first, text(kind(device))])
                .id(format!("settings.mouse.device.{at}"))
                .name(name)
        })
        .surface(Part::Sunk)
        .bar_when_needed()
        .height(98.0);
    let chosen = page.chosen().map(|at| &devices[at]);
    let about = match chosen {
        Some(device) => {
            let maker = match device.maker.as_str() {
                "" => "Not known",
                maker => maker,
            };
            let (place, status) = (of_devices::place(&device.place), of_devices::status(device));
            facts([("Made by:", maker), ("Place:", &place), ("State:", &status)])
        }
        None => words("settings.mouse.none", "Nothing here moves the pointer.").soft(),
    };
    let more = row([
        spacer(),
        button("settings.mouse.device-manager", "Device Manager…").rigid(),
    ])
    .margins(14.0, 0.0, 0.0, 0.0);
    column([
        column([text("Devices:"), list]).gap(4.0),
        group("settings.mouse.device", "About this device", [about, more]),
    ])
}

pub fn event(page: &mut Mouse, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    let id = event.id.as_str();
    if pointers::event(page, event, desk, cx) {
        return;
    }
    match (id, &event.what) {
        (HOUSES, What::Open(_)) => page.lights = !page.lights,
        (DEVICES, What::Select(chosen)) => {
            if let Some(at) = chosen.lead {
                page.choose(at);
            }
        }
        (DEVICES, What::Open(_)) | ("settings.mouse.device-manager", What::Activate) => {
            cx.open("devices", Vec::new());
        }
        (RIGHT_BUTTON, What::Change(Value::Choice(at))) => {
            if let Some(button) = RightButton::ALL.get(*at) {
                page.set("touchpad.right-button", button, desk, cx);
            }
        }
        (_, What::Change(Value::Number(to))) => {
            if let Some(slider) = slider_named(id) {
                page.slide(slider, *to);
            }
        }
        (_, What::Submit) if slider_named(id).is_some() => page.let_go(desk, cx),
        (_, What::Change(Value::Bool(on))) => {
            let (group, second) = match id.rsplit_once('.') {
                Some((group, "0")) => (group, false),
                Some((group, "1")) => (group, true),
                _ => (id, *on),
            };
            match group {
                HAND => page.set("mouse.left-handed", second, desk, cx),
                OPENS => page.set("mouse.one-click", !second, desk, cx),
                ACCELERATION => page.set("mouse.acceleration", second, desk, cx),
                SCROLLING => page.set("touchpad.page-follows-fingers", !second, desk, cx),
                MIDDLE_BUTTON => {
                    let button = MiddleButton::ALL[usize::from(second)];
                    page.set("trackpoint.middle-button", button, desk, cx);
                }
                _ => {
                    let name = id.strip_prefix("settings.mouse.").unwrap_or_default();
                    if let Some((_, key)) = SWITCHES.iter().find(|(end, _)| *end == name) {
                        page.set(key, *on, desk, cx);
                    }
                }
            }
        }
        _ => {}
    }
}

fn slider_named(id: &str) -> Option<Slider> {
    match id.strip_prefix("settings.mouse.")? {
        "speed" => Some(Slider::Mouse),
        "touchpad.speed" => Some(Slider::Touchpad),
        "trackpoint.speed" => Some(Slider::TrackPoint),
        "double-click" => Some(Slider::DoubleClick),
        _ => None,
    }
}
