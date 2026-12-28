//! The tab **Screen saver** of Display Properties, as in Windows 2000, with a line of time below it.

mod line;
mod photos;

pub use photos::window_view;

use super::monitor::monitor;
use super::{chooser, parts};
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::saver::{Field, Glass, Msg, Saver};
use doma_lock::{clock::Clock, scene};
use doma_profile::Scene;
use doma_toolkit::{
    Align, Choice, Control, DrawCx, Event, Fit, Flaw, Paint, Value, View, ViewCx, What, WindowSpec,
    button, check_box, column, drop_down, group, icon, image, number_field, row, spacer, text,
};
use std::rc::Rc;

pub const SHOWS: &str = "settings.screen-saver.shows";
pub const WAIT: &str = "settings.screen-saver.wait";
/// Whether a password is needed, and after how many minutes.
pub const PASSWORD: &str = "settings.screen-saver.password";
const AFTER: &str = "settings.screen-saver.password-after";
const SETTINGS: &str = "settings.screen-saver.settings";
const PREVIEW: &str = "settings.screen-saver.preview";
const LOCK: &str = "settings.screen-saver.lock";
const POWER: &str = "settings.screen-saver.power";

/// Where the display and the sleep are set.
const POWER_OPTIONS: &str = "doma:settings/power";

/// How wide a field for minutes is, and the longest time there is.
const NUMBER: f32 = 44.0;
const DAY: f64 = 1440.0;

/// The number that a field is for.
pub fn field(id: &str) -> Option<Field> {
    match id {
        WAIT => Some(Field::Wait),
        AFTER => Some(Field::Password),
        _ => None,
    }
}

/// `desktop` draws the desktop as it is, for a glass of this size.
pub fn view(
    page: &Saver,
    desktop: impl FnOnce([f32; 2]) -> Vec<View>,
    desk: &Desk,
    cx: &ViewCx,
) -> View {
    let sizes = &cx.look().size.settings;
    let scope = parts::scope("screen-saver", &page.scope, desk);
    // Closer together than on other pages, because there is much on this one.
    let gap = if scope.is_some() { 8.0 } else { 10.0 };
    let size = match page.times(desk).len() {
        2 if scope.is_some() => sizes.saver_low,
        _ => sizes.saver,
    };
    let glass = match page.glass(desk) {
        Glass::Desktop => desktop(size),
        Glass::Photo(photo) => vec![image(photo.clone(), Fit::Fill).pinned(0.0, 0.0, 0.0, 0.0)],
        Glass::Scene(scene) => vec![small(scene, desk)],
        Glass::Nothing => Vec::new(),
    };
    let screen = monitor(
        "settings.screen-saver.monitor",
        "What the display shows",
        glass,
        size,
    );
    let moments = group(
        "settings.screen-saver.moments",
        "When nobody is there",
        [line::view(page, desk), below(page, desk)],
    )
    .gap(8.0);
    let parts = [screen, saver(page, desk), moments].into_iter();
    column([column(parts.chain(scope)).gap(gap)])
}

/// The picture as the lock screen draws it, on the small glass. This is the only place that knows where it comes from.
fn small(scene: Scene, desk: &Desk) -> View {
    let picture = Small(scene, Clock::at(&desk.now()));
    View {
        control: Some(Rc::new(picture)),
        ..View::new()
    }
    .pinned(0.0, 0.0, 0.0, 0.0)
    // The glass cuts off what has no room on it, as a real one does.
    .on_purpose(Flaw::Cut)
    .on_purpose(Flaw::Outside)
}

#[derive(Debug, PartialEq)]
struct Small(Scene, Clock);

impl Control for Small {
    fn draw(&self, cx: &mut DrawCx) {
        scene::draw(cx, self.0, &self.1);
    }
}

fn faint(words: &str, on: bool) -> View {
    text(words).when(!on, |words| words.ink(Paint::InkOff))
}

/// The box of the original.
fn saver(page: &Saver, desk: &Desk) -> View {
    let ready = desk.setup().is_some();
    let shows = page.shows(desk);
    let some = ready && shows != Scene::None;
    let at = Scene::ALL.iter().position(|scene| *scene == shows);
    let choices = Scene::ALL.map(|scene| {
        let name = serde_json::to_value(scene).unwrap_or_default();
        let id = format!("{SHOWS}.{}", name.as_str().unwrap_or_default());
        Choice::new(scene.title()).id(id)
    });
    let choose = row([
        drop_down(SHOWS, at.filter(|_| ready), choices)
            .name("Screen saver")
            .profile_key("screen-saver.shows")
            .enabled(ready)
            .grow(),
        button(SETTINGS, "Settings…").enabled(some && shows == Scene::Photos),
        button(PREVIEW, "Preview").enabled(some),
        button(LOCK, "Lock now"),
    ])
    .gap(6.0)
    .align(Align::Center);
    let minutes = |id: &str, name: &str, value: u32, on: bool| {
        row([
            number_field(id, f64::from(value), 1.0..=DAY)
                .tells_leave()
                .name(name)
                .width(NUMBER)
                .enabled(on),
            faint("minutes", on),
        ])
        .gap(6.0)
        .align(Align::Center)
    };
    let password = page.password(desk);
    let on = ready && password.is_some();
    let after = password.unwrap_or_else(|| page.password_again(desk));
    let times = row([
        faint("Wait", some),
        minutes(WAIT, "Wait", page.wait(desk), some).profile_key("away.picture"),
        spacer(),
        check_box(PASSWORD, "Password after", on)
            .profile_key("away.password")
            .enabled(ready),
        minutes(AFTER, "Password after", after, on).profile_key("away.password"),
    ])
    .gap(6.0)
    .align(Align::Center);
    group("settings.screen-saver.box", "Screen saver", [choose, times]).gap(9.0)
}

/// What isn't as it was meant, and the way to what is set elsewhere.
fn below(page: &Saver, desk: &Desk) -> View {
    let trouble = page.missing(desk);
    let trouble = trouble.or_else(|| line::too_late(page, desk));
    let trouble = trouble.or_else(|| line::only_after_sleep(page, desk));
    let said = match trouble {
        Some(trouble) => row([
            icon("warning", 16.0),
            parts::warning("settings.screen-saver.trouble", &trouble)
                .min_width(0.0)
                .grow(),
        ])
        .gap(6.0)
        .align(Align::Start),
        None => parts::words(
            "settings.screen-saver.about-power",
            "The display and sleep are set in Power Options.",
        ),
    };
    row([said.min_width(0.0).grow(), button(POWER, "Power…")])
        .gap(12.0)
        .align(Align::Center)
}

pub fn event(page: &mut Saver, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    if event.window == photos::CHOOSER {
        if event.id == photos::THIS_FOLDER && event.what == What::Activate {
            return page.pick_folder(desk, cx);
        }
        match chooser::event(page.chooser_mut(), event) {
            Some(chooser::Done::Close) => page.close_chooser(),
            Some(chooser::Done::Up) => page.up(cx),
            Some(chooser::Done::Choose(path)) => page.pick(&path, desk, cx),
            None => {}
        }
        return;
    }
    if event.window == photos::WINDOW {
        return photos::event(page, event, desk, cx);
    }
    if let Some(reach) = parts::scope_choice(&event.id, &event.what) {
        return page.choose_reach(reach, desk, cx);
    }
    if let Some(field) = field(&event.id) {
        match &event.what {
            What::Change(Value::Number(minutes)) => page.type_number(field, *minutes as u32, cx),
            What::Submit | What::Leave => page.finish(desk, cx),
            What::Cancel => page.undo(field),
            _ => {}
        }
        return;
    }
    match (event.id.as_str(), &event.what) {
        (SHOWS, What::Change(Value::Choice(at))) => {
            if let Some(scene) = Scene::ALL.get(*at) {
                page.choose(*scene, desk, cx);
            }
        }
        (PASSWORD, What::Change(Value::Bool(on))) => page.need_password(*on, desk, cx),
        (SETTINGS, What::Activate) => page.open_photos(desk, cx),
        (PREVIEW, What::Activate) => page.preview(desk, cx),
        (LOCK, What::Activate) => page.lock(desk, cx),
        (POWER, What::Activate) => cx.open("settings", vec![POWER_OPTIONS.into()]),
        ("settings.same-as-others", What::Activate) => page.scope.same_as_others(desk, cx),
        _ => {}
    }
}

pub fn windows(page: &Saver) -> Vec<WindowSpec> {
    let photos = page.in_photos().then(|| {
        WindowSpec::dialog(photos::WINDOW, "My photos", WINDOW, photos::WIDE).icon("pictures")
    });
    let title = "Choose a picture or a folder";
    let chooser = page.chooser().filter(|_| page.in_photos());
    let chooser = chooser.map(|_| chooser::window(photos::CHOOSER, title, photos::WINDOW));
    photos.into_iter().chain(chooser).collect()
}
