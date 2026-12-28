//! The tab **Sounds** of Sounds and Multimedia.

use super::chooser;
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::sound::events::CHOOSER;
use crate::pages::sound::{Msg, Sounds};
use doma_profile::{SoundChoice, SoundEvent};
use doma_toolkit::{
    Align, Choice, Event, List, Part as Surface, Selection, Value, View, ViewCx, What, WindowSpec,
    button, check_box, column, drop_down, group, icon, item_name, row, slider, text,
};

pub const EVENTS: &str = "settings.sound.sounds";
const CHOICE: &str = "settings.sound.choice";
const PLAY: &str = "settings.sound.play";
const BROWSE: &str = "settings.sound.browse";
const ON: &str = "settings.sound.on";
const LOUD: &str = "settings.sound.loud";

/// Seven events and a bit less than half of the next one, so that one sees that there are more.
const LIST: f32 = 132.0;

fn title(choice: &SoundChoice) -> &str {
    match choice {
        SoundChoice::None => "None",
        SoundChoice::Doma => "Doma",
        SoundChoice::File(file) => file.rsplit('/').next().unwrap_or(file),
    }
}

pub fn view(page: &Sounds, desk: &Desk, cx: &ViewCx) -> View {
    let there = desk.setup().is_some();
    let wishes = page.wishes(desk);
    let event = page.events().event;
    let at = SoundEvent::ALL.iter().position(|one| *one == event);
    let list = List::new(EVENTS, SoundEvent::ALL.len())
        .name("What happens")
        .selection(&Selection::maybe(at))
        .show(cx, |at| {
            let event = SoundEvent::ALL[at];
            let choice = wishes.of(event);
            let sign = match choice {
                SoundChoice::None => View::new().width(16.0).rigid(),
                _ => icon("tray-volume-2", 16.0),
            };
            row([sign, item_name(event.title())])
                .gap(5.0)
                .align(Align::Center)
                .paddings(0.0, 0.0, 0.0, 4.0)
                .id(format!("{EVENTS}.{}", event.name()))
                .name(event.title())
                .value(title(choice))
        })
        .surface(Surface::Sunk)
        .height(LIST);
    let choices = page.choices(desk);
    let chosen = wishes.of(event);
    let now = choices.iter().position(|choice| choice == chosen);
    let names = choices.iter().map(|choice| Choice::new(title(choice)));
    let sound = row([
        text("Sound:").rigid(),
        drop_down(CHOICE, now, names)
            .name(format!("Sound for “{}”", event.title()))
            .enabled(there)
            .min_width(0.0)
            .grow(),
        button(PLAY, "Play")
            .enabled(there && *chosen != SoundChoice::None && !page.is_hearing())
            .rigid(),
        button(BROWSE, "Browse…").enabled(there).rigid(),
    ])
    .gap(6.0);
    let loud = f64::from(wishes.volume);
    column([
        group(
            "settings.sound.events",
            "What happens, and how it sounds",
            [column([
                list,
                sound,
                check_box(ON, "Play these sounds", wishes.on).enabled(there),
            ])
            .gap(8.0)],
        ),
        group(
            "settings.sound.how-loud",
            "How loud they are",
            [row([
                icon("speaker", 32.0),
                text("Low").rigid(),
                slider(LOUD, "How loud Doma's sounds are", loud, 1.0..=100.0)
                    .value(format!("{}%", wishes.volume))
                    .enabled(there)
                    .grow(),
                text("High").rigid(),
            ])
            .gap(12.0)
            .align(Align::Center)],
        ),
    ])
}

pub fn windows(page: &Sounds) -> Vec<WindowSpec> {
    let title = "Choose a sound";
    let chooser = page
        .chooser()
        .map(|_| chooser::window(CHOOSER, title, WINDOW));
    chooser.into_iter().collect()
}

pub fn window_view(page: &Sounds, window: &str, cx: &ViewCx) -> View {
    match page.chooser().filter(|_| window == CHOOSER) {
        Some(chooser) => chooser::view(chooser, page.folders(), Vec::new(), cx),
        None => View::new(),
    }
}

/// `false` if this belongs to another tab.
pub fn event(page: &mut Sounds, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) -> bool {
    if event.window == CHOOSER {
        match chooser::event(page.chooser_mut(), event) {
            Some(chooser::Done::Close) => page.close_chooser(),
            Some(chooser::Done::Up) => page.up(cx),
            Some(chooser::Done::Choose(path)) => page.pick(&path, cx),
            None => {}
        }
        return true;
    }
    match (&event.what, event.id.as_str()) {
        (What::Select(selection), EVENTS) => {
            if let Some(event) = selection.single().and_then(|at| SoundEvent::ALL.get(at)) {
                page.choose_event(*event);
            }
        }
        // A double click plays it, as it always did.
        (What::Open(at), EVENTS) => {
            if let Some(event) = SoundEvent::ALL.get(*at) {
                page.choose_event(*event);
                page.play(desk, cx);
            }
        }
        (What::Change(Value::Choice(at)), CHOICE) => {
            if let Some(choice) = page.choices(desk).get(*at) {
                page.choose_sound(choice.clone(), desk, cx);
            }
        }
        (What::Activate, PLAY) => page.play(desk, cx),
        (What::Activate, BROWSE) => page.browse(cx),
        (What::Change(Value::Bool(on)), ON) => page.turn(*on, desk, cx),
        (What::Change(Value::Number(percent)), LOUD) => page.set_loud(percent.round() as u8, cx),
        _ => return false,
    }
    true
}
