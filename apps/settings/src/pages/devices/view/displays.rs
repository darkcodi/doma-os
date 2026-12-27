//! The page Displays as it looks, and the window that asks whether a new layout stays.

use doma_toolkit::{
    Align, Countdown, Event, Justify, Key, Kit, MenuItem, Part, Phase, Type, Value, View, ViewCx,
    What, WindowSpec, button, column, countdown, drop_down, form, group, line, paragraph, radio,
    radios_across, row, stack, text,
};

use super::instead;
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::devices::arrange::Towards;
use crate::pages::devices::displays::{self, Choice, Details, Displays, Night, Picture};
use crate::pages::devices::displays_page::{DisplaysPage, Msg};
use crate::view::parts::{self, warning};

/// The key of the window **New display layout**.
pub const LAYOUT: &str = "displays.layout";

/// What the settings below the picture of the desk take, with the distances between them and the strip at the bottom.
const BELOW: f32 = 234.0;
/// What the choice between all computers and this one takes, if there are several.
const SCOPE: f32 = 28.0;
/// How wide the menus are: the first in a line, the second, and the one with the hours.
const FIRST: f32 = 130.0;
const SECOND: f32 = 84.0;
const HOURS: f32 = 168.0;
/// The picture is never smaller than this.
const LEAST_PLANE: f32 = 120.0;

pub(crate) fn view(page: &DisplaysPage, desk: &Desk, cx: &ViewCx) -> View {
    let model = &page.model;
    let scope = parts::scope("night-light", &page.scope, desk);
    let plane = plane(cx, if scope.is_some() { SCOPE } else { 0.0 });
    // Without the edge, which has two lines on each side.
    model.set_plane(f64::from(plane.0) - 4.0, f64::from(plane.1) - 4.0);
    let screens = match model.words() {
        Some((text, again)) => {
            let again = again.then_some(displays::AGAIN);
            instead("settings.displays.state", text, again, cx)
        }
        None => {
            let pictures = model.pictures();
            let selected = pictures.iter().filter(|picture| picture.selected);
            let others = pictures.iter().filter(|picture| !picture.selected);
            // The selected one is on top, also while it is dragged over another.
            stack(others.chain(selected).map(screen))
                .id(displays::PLANE)
                .role(Kit::Group)
                .name("Your screens")
                .surface(Part::DeskPlan)
                .clip()
        }
    };
    let trouble = model.trouble().map(|trouble| {
        let mut line = vec![warning(displays::TROUBLE, &trouble.text).grow()];
        if trouble.save {
            line.push(button(displays::SAVE, "Save it"));
        }
        row(line).gap(8.0)
    });
    let content = [
        Some(screens.height(plane.1).rigid()),
        trouble,
        model.details().map(box_of),
        Some(night(model, scope)),
        Some(column([
            paragraph("Drag a screen to where it stands on your desk."),
            paragraph("Displays are only set for this computer."),
        ])),
    ];
    column(content.into_iter().flatten())
}

/// How large the picture of the desk is. It fills the page, and gives way where the rest needs the room.
fn plane(cx: &ViewCx, scope: f32) -> (f32, f32) {
    let sizes = &cx.look().size.settings;
    let window = cx.window_size();
    let beside = sizes.pages + sizes.pages_gap + 2.0 * sizes.padding[1];
    (
        (window.0 - beside).max(LEAST_PLANE),
        (window.1 - BELOW - scope).clamp(LEAST_PLANE, sizes.desk_plan),
    )
}

fn screen(screen: &Picture) -> View {
    let number = text(screen.number.to_string()).text(Type::ScreenNumber);
    let title = text(screen.title.as_str()).text(Type::ScreenName);
    let off = (!screen.on).then(|| text("Off").text(Type::ScreenName).text_center());
    let words = column(
        [number.text_center(), title.text_center()]
            .into_iter()
            .chain(off),
    )
    .justify(Justify::Center);
    column([words.grow()])
        .paddings(0.0, 0.0, 4.0, 0.0)
        .surface(Part::Screen)
        .selected(screen.selected)
        .size(screen.width as f32, screen.height as f32)
        .at(screen.left as f32, screen.top as f32)
        .id(screen.id.as_str())
        .role(Kit::Button)
        .name(format!("{}: {}", screen.number, screen.title))
        .value(if screen.on { "on" } else { "off" })
        .clickable()
        .draggable()
        .with_menu()
}

fn box_of(details: Details) -> View {
    let id = "settings.displays.selected";
    if !details.on {
        let off = row([
            text("This screen is off.").grow(),
            button(displays::TURN_ON, "Turn on"),
        ]);
        return group(id, details.title, [off]);
    }
    let resolution = row([
        menu(details.resolution, FIRST),
        text("at").width(11.0),
        menu(details.rate, SECOND),
    ]);
    // It stands below the refresh rate.
    let rotation = menu(details.rotation, SECOND + 8.0).margins(0.0, 0.0, 0.0, 19.0);
    let scale = row([menu(details.scale, FIRST), rotation]);
    let lines = form([
        line("Resolution", resolution.gap(8.0)),
        line("Scale", scale.gap(8.0)),
    ]);
    group(id, details.title, [lines])
}

fn menu(choice: Choice, width: f32) -> View {
    drop_down(choice.id, Some(choice.at), choice.options)
        .name(choice.name)
        .width(width)
}

fn night(model: &Displays, scope: Option<View>) -> View {
    let night = model.night();
    let choices = Night::ALL.map(|choice| {
        radio(choice.id(), choice.text(), night == Some(choice))
            .enabled(night.is_some())
            .profile_key("night-light")
    });
    let choices = radios_across(displays::NIGHT_LIGHT, "Night light", choices);
    let hours = model.night_hours().map(|hours| {
        let menu = menu(hours, HOURS)
            .enabled(night.is_some_and(|night| night != Night::Off))
            .profile_key("night-light");
        // In a narrow window, the menu gives way to the words.
        row([text("When").rigid(), menu]).gap(8.0).min_width(0.0)
    });
    // The words of a round choice stand lower than its middle, on one line with those beside it.
    let first = row([choices.rigid()].into_iter().chain(hours))
        .align(Align::Start)
        .justify(Justify::Between)
        .gap(12.0)
        .height(21.0);
    group(
        "settings.night-light.box",
        "Night light",
        [first].into_iter().chain(scope),
    )
    .gap(7.0)
    .paddings(14.0, 12.0, 10.0, 12.0)
}

/// The window that asks whether the layout stays, while one is on trial.
pub(crate) fn windows(page: &DisplaysPage) -> Vec<WindowSpec> {
    let question = page
        .model
        .countdown()
        .map(|_| WindowSpec::alert(LAYOUT, "New display layout", WINDOW));
    question.into_iter().collect()
}

pub(crate) fn window_view(page: &DisplaysPage) -> View {
    let Some(trial) = page.model.countdown() else {
        return View::new();
    };
    let mut left = Countdown::new(trial.of);
    left.set_left(trial.left);
    countdown(
        displays::TRIAL,
        "display",
        "Keep this layout?",
        trial.text,
        left,
        [
            button(displays::CONFIRM, "Keep this layout")
                .on_return()
                .disabled(trial.busy),
            button(displays::REVERT, "Go back")
                .on_escape()
                .disabled(trial.busy),
        ],
    )
}

/// Does what a click, a key or the pointer asks for.
pub(crate) fn event(page: &mut DisplaysPage, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    if event.window == LAYOUT {
        match (event.id.as_str(), &event.what) {
            (displays::CONFIRM, What::Activate) => page.act(desk, cx, Displays::keep),
            (displays::REVERT, What::Activate) | (_, What::Close) => {
                page.act(desk, cx, Displays::go_back);
            }
            _ => {}
        }
        return;
    }
    if let Some(screen) = number(&event.id) {
        return on_screen(page, screen, &event.what, desk, cx);
    }
    if let Some(reach) = parts::scope_choice(&event.id, &event.what) {
        return page.choose_reach(reach, desk, cx);
    }
    if let Some(night) = Night::ALL.iter().find(|night| night.id() == event.id) {
        if matches!(event.what, What::Change(_)) {
            page.act(desk, cx, |displays| displays.set_night(*night));
        }
        return;
    }
    match (event.id.as_str(), &event.what) {
        (id, What::Change(Value::Choice(at))) => {
            page.act(desk, cx, |displays| displays.choose(id, *at));
        }
        (displays::TURN_ON, What::Activate) => page.act(desk, cx, |page| page.turn(true)),
        (displays::TURN_OFF, What::Activate) => page.act(desk, cx, |page| page.turn(false)),
        (displays::SAVE, What::Activate) => page.act(desk, cx, Displays::save_again),
        (displays::AGAIN, What::Activate) => page.again(cx),
        ("settings.same-as-others", What::Activate) => page.same_as_others(desk, cx),
        _ => {}
    }
}

fn on_screen(page: &mut DisplaysPage, screen: usize, what: &What, desk: &Desk, cx: &mut Cx<Msg>) {
    match what {
        What::Activate => page.model.select(screen),
        What::Drag { phase, dx, dy } => {
            let (dx, dy) = (f64::from(*dx), f64::from(*dy));
            match phase {
                Phase::Start => page.model.grab(screen),
                Phase::Move => page.model.drag_to(dx, dy),
                Phase::End => {
                    page.model.drag_to(dx, dy);
                    page.act(desk, cx, Displays::drop_here);
                }
                Phase::Cancel => page.model.let_go(),
            }
        }
        What::Key(press) => {
            let towards = match press.key {
                Key::Left => Towards::Left,
                Key::Right => Towards::Right,
                Key::Up => Towards::Up,
                Key::Down => Towards::Down,
                _ => return,
            };
            page.model.select(screen);
            page.act(desk, cx, |displays| displays.nudge(towards));
        }
        _ => {}
    }
}

/// The menu of a screen.
pub(crate) fn menu_of(page: &DisplaysPage, id: &str) -> Vec<MenuItem> {
    let pictures = page.model.pictures();
    let Some(screen) = number(id).and_then(|at| pictures.get(at)) else {
        return Vec::new();
    };
    let others = pictures.iter().filter(|other| other.on).count() > 1;
    vec![match screen.on {
        true => MenuItem::new(displays::TURN_OFF, "Turn off").enabled(others),
        false => MenuItem::new(displays::TURN_ON, "Turn on"),
    }]
}

/// `settings.displays.screen.2` is the second one.
fn number(id: &str) -> Option<usize> {
    let number: usize = id.strip_prefix("settings.displays.screen.")?.parse().ok()?;
    number.checked_sub(1)
}
