//! Sounds and Multimedia, and Volume Control, after the windows of Windows 2000.

use super::sound_events;
use crate::desk::Desk;
use crate::page::{Cx, Page as _};
use crate::pages::sound::{AUDIO_TAB, HARDWARE_TAB, Msg, Of, Part, Sounds, VOLUME};
use doma_platform::sound::{Sort, SoundApp, SoundDevice};
use doma_toolkit::{
    Align, Choice, Column, Columns, Event, Justify, List, Part as Surface, Selection, Type, Value,
    View, ViewCx, What, button, check_box, column, drop_down, facts, group, icon, item_name, meter,
    meter_upright, paragraph, row, scroll_across, slider, spacer, text,
};

const OUTPUT: &str = "settings.sound.output";
const OUTPUT_VOLUME: &str = "settings.sound.volume";
const OUTPUT_MUTE: &str = "settings.sound.mute";
const CONTROL: &str = "settings.sound.control";
const TEST: &str = "settings.sound.test";
const INPUT: &str = "settings.sound.input";
const INPUT_VOLUME: &str = "settings.sound.input-volume";
const INPUT_MUTE: &str = "settings.sound.input-mute";
const LEVEL: &str = "settings.sound.level";
const TRY: &str = "settings.sound.try";
const DEVICES: &str = "settings.sound.devices";
const MANAGER: &str = "settings.sound.device-manager";

/// The columns of Volume Control. What the ID of a tick ends with.
const ALL: &str = "settings.volume.all";
const MICROPHONE: &str = "settings.volume.microphone";
const APP: &str = "settings.volume.app.";
const MUTE: &str = ".mute";

/// A list of devices, and the number beside a slider.
const WIDE: f32 = 250.0;
const NUMBER: f32 = 30.0;
/// The list of the tab Hardware.
const LIST: f32 = 84.0;
const SORT: f32 = 104.0;
/// A column of Volume Control.
const ONE: f32 = 88.0;
const NAME: f32 = 84.0;

pub fn view(page: &Sounds, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
    match (page.key(), tab) {
        (VOLUME, _) => control(page),
        (_, HARDWARE_TAB) => hardware(page, cx),
        (_, AUDIO_TAB) => audio(page),
        _ => sound_events::view(page, desk, cx),
    }
}

// --- Sounds and Multimedia ---------------------------------------------------------------------------------------------

/// A picture, and beside it what belongs to it.
fn beside(sign: &str, parts: Vec<View>) -> View {
    row([icon(sign, 32.0), column(parts).gap(6.0).grow()])
        .gap(12.0)
        .align(Align::Start)
}

/// The devices to choose from.
fn devices(id: &str, name: &str, all: &[SoundDevice]) -> View {
    let chosen = all.iter().position(|device| device.chosen);
    drop_down(id, chosen, all.iter().map(|one| Choice::new(one.title())))
        .name(name)
        .enabled(!all.is_empty())
        .width(WIDE)
        .rigid()
}

fn volume(id: &str, name: &str, device: Option<(&SoundDevice, u8)>) -> View {
    let percent = device.map_or(0, |(_, percent)| percent);
    let says = format!("{percent}%");
    row([
        slider(id, name, percent.into(), 0.0..=100.0)
            .value(says.as_str())
            .enabled(device.is_some())
            .grow(),
        text(says).text(Type::Number).width(NUMBER).rigid(),
    ])
    .gap(8.0)
}

fn mute(id: &str, name: &str, muted: Option<bool>) -> View {
    check_box(id, "Mute", muted == Some(true))
        .name(name)
        .enabled(muted.is_some())
}

fn audio(page: &Sounds) -> View {
    let nothing = |words: &str, id: &str| paragraph(words).id(id).soft();
    if page.is_known() && !page.is_there() {
        return column([nothing("Sound isn't running.", "settings.sound.gone")]);
    }
    let output = page.output();
    let with = |device, of: fn(String) -> Of| {
        let device: &SoundDevice = device;
        (device, page.percent(&of(device.id.clone()), device.percent))
    };
    let plays = match page.is_known() && page.outputs().is_empty() {
        true => vec![nothing(
            "This computer has no loudspeakers.",
            "settings.sound.no-output",
        )],
        false => vec![
            text("Everything is played by:"),
            devices(OUTPUT, "Everything is played by", page.outputs()),
            volume(
                OUTPUT_VOLUME,
                "Volume",
                output.map(|one| with(one, Of::Output)),
            ),
            row([
                mute(OUTPUT_MUTE, "Mute", output.map(|one| one.muted)).grow(),
                button(CONTROL, "Volume…").rigid(),
                button(TEST, "Test")
                    .enabled(output.is_some() && !page.is_testing())
                    .rigid(),
            ])
            .gap(6.0),
        ],
    };
    let input = page.input();
    let hears = match page.is_known() && page.inputs().is_empty() {
        true => vec![beside(
            "microphone",
            vec![nothing(
                "This computer has no microphone.",
                "settings.sound.no-input",
            )],
        )],
        false => vec![
            beside(
                "microphone",
                vec![
                    text("Calls and recordings listen to:"),
                    devices(INPUT, "Calls and recordings listen to", page.inputs()),
                    volume(
                        INPUT_VOLUME,
                        "Volume of the microphone",
                        input.map(|one| with(one, Of::Input)),
                    ),
                    mute(
                        INPUT_MUTE,
                        "Mute the microphone",
                        input.map(|one| one.muted),
                    ),
                ],
            ),
            level(page).margins(8.0, 0.0, 0.0, 0.0),
        ],
    };
    column([
        group(
            "settings.sound.playback",
            "Playback",
            [beside("speaker", plays)],
        ),
        group("settings.sound.recording", "Recording", hears),
    ])
}

/// What the microphone hears. A headset without a cable is only listened to if somebody asks for it.
fn level(page: &Sounds) -> View {
    if page.can_try() {
        let why = "Music may sound worse meanwhile.";
        return row([
            button(TRY, "Try the microphone").rigid(),
            text(why).id("settings.sound.try.note").soft().rigid(),
        ])
        .gap(8.0);
    }
    let level = f32::from(page.level().unwrap_or(0)) / 100.0;
    row([
        text("Say something:").rigid(),
        meter(LEVEL, "Level of the microphone", level).grow(),
    ])
    .gap(8.0)
}

fn hardware(page: &Sounds, cx: &ViewCx) -> View {
    let parts = page.parts();
    let at = parts
        .iter()
        .position(|one| Some(&one.name) == page.part.as_ref());
    let at = at.unwrap_or(0);
    let columns = Columns::new([
        Column::growing("name", "Name", 150.0).unsorted(),
        Column::new("type", "Type", SORT).unsorted(),
    ])
    .fit(cx, DEVICES);
    let list = List::new(DEVICES, parts.len())
        .name("Devices")
        .selection(&Selection::maybe((!parts.is_empty()).then_some(at)))
        .columns(&columns)
        .show(cx, |at| {
            let Part {
                name,
                sort,
                icon: sign,
                ..
            } = &parts[at];
            let name_cell = row([icon(*sign, 16.0), item_name(name.as_str())]).gap(3.0);
            columns
                .row(cx, [name_cell, text(*sort)])
                .id(format!("{DEVICES}.{at}"))
                .name(name.as_str())
        })
        .surface(Surface::Sunk)
        .bar_when_needed()
        .height(LIST);
    let manager = row([spacer(), button(MANAGER, "Device Manager…").rigid()]);
    let about = match parts.get(at) {
        Some(part) => {
            let state = match part.works {
                true => "This device works.",
                false => "It has a problem. Device Manager knows more.",
            };
            let maker = (!part.maker.is_empty()).then_some(("Made by:", part.maker.as_str()));
            let lines = maker.into_iter();
            facts(lines.chain([("Place:", part.place), ("State:", state)]))
        }
        None => text("This computer has no sound devices.").soft(),
    };
    column([
        column([text("Devices:"), list]).gap(4.0),
        group(
            "settings.sound.device",
            "About this device",
            [about, manager.margins(14.0, 0.0, 0.0, 0.0)],
        ),
    ])
}

// --- Volume Control ----------------------------------------------------------------------------------------------------

/// What one of the columns is about.
struct Fader<'a> {
    id: String,
    sign: &'a str,
    title: &'a str,
    name: String,
    percent: u8,
    muted: bool,
}

fn fader(one: Fader<'_>, level: Option<View>) -> View {
    // What is cut off mustn't count for the bar below the columns: a film can have a long name.
    let line = |words: View| words.cut_end().text_center().clip().width(NAME);
    let says = format!("{}%", one.percent);
    let whole = match one.name.as_str() {
        "" => one.title.to_owned(),
        name => format!("{}, {name}", one.title),
    };
    let slides = slider(
        one.id.as_str(),
        whole.as_str(),
        one.percent.into(),
        0.0..=100.0,
    );
    let slides = slides.upright().value(says.as_str());
    column([
        line(text(one.title).strong()),
        icon(one.sign, 32.0),
        // The line stays without a name, so that all sliders are at the same height.
        line(text(one.name)).height(16.0),
        row([slides].into_iter().chain(level))
            .gap(6.0)
            .align(Align::Stretch)
            .justify(Justify::Center),
        text(says).text(Type::Number),
        check_box(format!("{}{MUTE}", one.id), "Mute", one.muted).name(format!("Mute {whole}")),
    ])
    .gap(6.0)
    .align(Align::Center)
    .width(ONE)
    .rigid()
}

/// What stands below a title that already says what it is.
fn short(device: &SoundDevice) -> String {
    match (device.built_in, device.sort) {
        (true, Sort::Speaker) => "Loudspeakers".into(),
        (true, Sort::Microphone) => "Built in".into(),
        _ => device.title(),
    }
}

fn app_column(page: &Sounds, app: &SoundApp) -> View {
    let known = |name: &&String| doma_look::icon_names().any(|known| known == name.as_str());
    let one = Fader {
        id: format!("{APP}{}", app.id),
        sign: app.icons.iter().find(known).map_or("app", String::as_str),
        title: &app.name,
        name: app.title.clone().unwrap_or_default(),
        percent: page.percent(&Of::App(app.id.clone()), app.percent),
        muted: app.muted,
    };
    fader(one, None)
}

fn control(page: &Sounds) -> View {
    if page.is_known() && !page.is_there() {
        let gone = text("Sound isn't running.")
            .id("settings.volume.gone")
            .soft();
        return column([gone]);
    }
    let line = || {
        View::new()
            .width(2.0)
            .align_self(Align::Stretch)
            .surface(Surface::SeparatorDown)
            .rigid()
    };
    let output = page.output().map(|device| {
        let one = Fader {
            id: ALL.into(),
            sign: "speaker",
            title: "Volume",
            name: short(device),
            percent: page.percent(&Of::Output(device.id.clone()), device.percent),
            muted: device.muted,
        };
        fader(one, None)
    });
    let input = page.input().map(|device| {
        let one = Fader {
            id: MICROPHONE.into(),
            sign: "microphone",
            title: "Microphone",
            name: short(device),
            percent: page.percent(&Of::Input(device.id.clone()), device.percent),
            muted: device.muted,
        };
        let level = page.level().map(|level| {
            let share = f32::from(level) / 100.0;
            meter_upright("settings.volume.level", "Level of the microphone", share)
        });
        fader(one, level)
    });
    let apps = match page.apps() {
        [] => {
            let words =
                "Nothing is playing right now. Apps show up here while they play something.";
            let words = paragraph(words).id("settings.volume.nothing").soft();
            column([words]).padding(12.0).grow()
        }
        apps => {
            let columns = apps.iter().map(|app| app_column(page, app));
            let columns = row(columns).gap(8.0).align(Align::Start);
            // A little room above the bar that comes with a third one.
            let below = if apps.len() > 2 { 4.0 } else { 0.0 };
            let columns = columns.paddings(0.0, 0.0, below, 0.0);
            scroll_across("settings.volume.apps", columns)
        }
    };
    let output = output.into_iter().flat_map(|output| [output, line()]);
    let input = input.into_iter().flat_map(|input| [line(), input]);
    let columns = output.chain([apps]).chain(input);
    let columns = row(columns).gap(8.0).align(Align::Start);
    column([columns.paddings(4.0, 4.0, 0.0, 4.0)])
}

// --- What a click does -------------------------------------------------------------------------------------------------

pub fn event(page: &mut Sounds, event: &Event, cx: &mut Cx<Msg>) {
    let id = event.id.as_str();
    match (&event.what, id) {
        (What::Activate, CONTROL) => {
            cx.open("settings", vec![format!("doma:settings/{VOLUME}")]);
        }
        (What::Activate, TEST) => page.test(cx),
        (What::Activate, TRY) => page.try_microphone(cx),
        (What::Activate, MANAGER) => cx.open("devices", Vec::new()),
        (What::Change(Value::Choice(at)), OUTPUT | INPUT) => {
            let all = if id == OUTPUT {
                page.outputs()
            } else {
                page.inputs()
            };
            if let Some(device) = all.get(*at) {
                page.choose(device.id.clone(), cx);
            }
        }
        (What::Select(selection), DEVICES) => {
            let parts = page.parts();
            let part = selection.single().and_then(|at| parts.get(at));
            page.part = part.map(|part| part.name.clone());
        }
        (What::Change(Value::Number(percent)), id) => {
            if let Some(of) = about(page, id) {
                page.pull(id, of, percent.round().clamp(0.0, 100.0) as u8, cx);
            }
        }
        (What::Submit, _) => page.let_go(),
        (What::Shown(shown), "") => page.rest(!shown, cx),
        (What::Change(Value::Bool(muted)), id) => {
            // Only the ticks of Volume Control are called after their sliders.
            let slider = id
                .strip_suffix(MUTE)
                .filter(|id| id.starts_with("settings.volume."));
            if let Some(of) = about(page, slider.unwrap_or(id)) {
                page.set_muted(of, *muted, cx);
            }
        }
        _ => {}
    }
}

/// What a slider or a tick belongs to.
fn about(page: &Sounds, id: &str) -> Option<Of> {
    match id {
        OUTPUT_VOLUME | OUTPUT_MUTE | ALL => page.output().map(|one| Of::Output(one.id.clone())),
        INPUT_VOLUME | INPUT_MUTE | MICROPHONE => page.input().map(|one| Of::Input(one.id.clone())),
        id => id.strip_prefix(APP).map(|app| Of::App(app.to_owned())),
    }
}
