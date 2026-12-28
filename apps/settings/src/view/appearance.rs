use super::monitor::{monitor, taskbar};
use super::{chooser, parts};
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::appearance::{Appearance, LIST, Msg, Thumbnail};
use doma_toolkit::{
    Align, Choice, Event, Fit, Flaw, List, Part, Selection, Value, View, ViewCx, What, WindowSpec,
    button, column, drop_down, heading, image, named, row, text,
};

pub const CHOOSER: &str = "display.chooser";
const FIT: &str = "settings.wallpaper.fit";
/// How wide the button and the menu beside the list are.
const BESIDE: f32 = 128.0;

pub fn view(page: &Appearance, desk: &Desk, cx: &ViewCx) -> View {
    let pictures = page.pictures().unwrap_or_default();
    let ready = desk.setup().is_some();
    let chosen = pictures.iter().position(|p| page.is_chosen(p, desk));
    let shown = chosen.and_then(|at| page.thumbnail(&pictures[at]));
    let names = List::new(LIST, pictures.len())
        .name("Wallpaper")
        .selection(&Selection::maybe(chosen))
        .show(cx, |at| {
            let picture = &pictures[at];
            named("image", picture.name.as_str(), false)
                .id(format!("settings.wallpaper.{}", picture.id))
                .name(picture.name.as_str())
                .checked(chosen == Some(at))
                .profile_key("appearance.wallpaper")
        })
        .surface(Part::Sunk)
        .enabled(ready)
        .bar_when_needed();
    let fits = page.fits(desk);
    let fit = fits.iter().position(|(fit, _)| *fit == page.fit(desk));
    let fits = fits
        .iter()
        .map(|(fit, words)| Choice::new(*words).id(format!("{FIT}.{}", name_of(*fit))));
    let beside = column([
        button("settings.wallpaper.choose", "Choose a picture…").enabled(ready),
        text("Fit").margins(12.0, 0.0, 3.0, 0.0),
        drop_down(FIT, fit, fits)
            .name("Fit")
            .profile_key("appearance.wallpaper")
            .enabled(ready && page.can_fit(desk)),
    ])
    .width(BESIDE)
    .rigid();
    let problem = page.problem(desk);
    let problem = problem.map(|words| parts::warning("settings.wallpaper.problem", &words));
    let below = column([
        heading("Wallpaper").margins(0.0, 0.0, 4.0, 0.0).rigid(),
        row([names, beside])
            .align(Align::Stretch)
            .gap(10.0)
            .min_height(0.0)
            .grow(),
    ])
    .min_height(0.0)
    .grow();
    column(
        [preview(shown, page.fit(desk), cx), below]
            .into_iter()
            .chain(problem)
            .chain(parts::scope("wall", &page.scope, desk)),
    )
}

/// A small screen that shows the wallpaper as the desktop does.
fn preview(shown: Option<&Thumbnail>, fit: doma_profile::Fit, cx: &ViewCx) -> View {
    let size = cx.look().size.settings.preview;
    let name = "How the desktop looks";
    monitor(
        "settings.wallpaper.preview",
        name,
        desktop(shown, fit, size),
        size,
    )
}

/// The desktop as it is now, for a glass of this size.
pub fn desktop_now(page: &Appearance, desk: &Desk, size: [f32; 2]) -> Vec<View> {
    let mut pictures = page.pictures().unwrap_or_default().iter();
    let chosen = pictures.find(|picture| page.is_chosen(picture, desk));
    let shown = chosen.and_then(|picture| page.thumbnail(picture));
    desktop(shown, page.fit(desk), size)
}

fn desktop(
    shown: Option<&Thumbnail>,
    fit: doma_profile::Fit,
    [width, height]: [f32; 2],
) -> Vec<View> {
    let mut pictures: Vec<View> = match (shown, fit) {
        (None, _) => Vec::new(),
        (Some(picture), doma_profile::Fit::Tile) => (0..9)
            .map(|at| {
                let (across, down) = ((at % 3) as f32, (at / 3) as f32);
                let (wide, high) = ((width / 3.0).ceil(), (height / 3.0).ceil());
                // The glass cuts off the last ones, as a real screen does.
                image(picture.clone(), Fit::Stretch)
                    .size(wide, high)
                    .at(across * wide, down * high)
                    .on_purpose(Flaw::Outside)
            })
            .collect(),
        (Some(picture), doma_profile::Fit::Center) => vec![
            image(picture.clone(), Fit::Stretch)
                .size((width * 0.6).round(), (height * 0.6).round())
                .at((width * 0.2).round(), (height * 0.2).round()),
        ],
        (Some(picture), _) => {
            vec![image(picture.clone(), Fit::Fill).pinned(0.0, 0.0, 0.0, 0.0)]
        }
    };
    pictures.push(taskbar());
    pictures
}

/// As the profile writes it: `fill`.
fn name_of(fit: doma_profile::Fit) -> &'static str {
    match fit {
        doma_profile::Fit::Fill => "fill",
        doma_profile::Fit::Fit => "fit",
        doma_profile::Fit::Stretch => "stretch",
        doma_profile::Fit::Center => "center",
        doma_profile::Fit::Tile => "tile",
    }
}

pub fn event(page: &mut Appearance, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    if event.window == CHOOSER {
        match chooser::event(page.chooser_mut(), event) {
            Some(chooser::Done::Close) => page.close_chooser(),
            Some(chooser::Done::Up) => page.up(cx),
            Some(chooser::Done::Choose(path)) => page.pick(&path, desk, cx),
            None => {}
        }
        return;
    }
    let id = event.id.as_str();
    if let Some(reach) = parts::scope_choice(id, &event.what) {
        return page.count(reach, desk, cx);
    }
    match (id, &event.what) {
        (FIT, What::Change(Value::Choice(at))) => {
            if let Some((fit, _)) = page.fits(desk).get(*at) {
                page.set_fit(*fit, desk, cx);
            }
        }
        ("settings.wallpaper.choose", What::Activate) => page.open_chooser(cx),
        ("settings.same-as-others", What::Activate) => page.scope.same_as_others(desk, cx),
        (LIST, What::Select(selection)) => {
            let picture = |at: usize| Some(page.pictures()?.get(at)?.id.clone());
            if let Some(picture) = selection.single().and_then(picture) {
                page.choose(&picture, desk, cx);
            }
        }
        _ => {}
    }
}

pub fn windows(page: &Appearance) -> Vec<WindowSpec> {
    let open = page.chooser().is_some();
    let window = open.then(|| chooser::window(CHOOSER, "Choose a picture", WINDOW));
    window.into_iter().collect()
}

pub fn window_view(page: &Appearance, cx: &ViewCx) -> View {
    let shown = |chooser| chooser::view(chooser, page.folders(), Vec::new(), cx);
    page.chooser().map_or_else(View::new, shown)
}
