use super::{chooser, parts};
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::appearance::{Appearance, Msg, Picture};
use doma_toolkit::{
    Align, Choice, Event, Fit, Kit, Part, Value, View, ViewCx, What, WindowSpec, button, column,
    drop_down, heading, image, row, scroll, spacer, text,
};

const CHOOSER: &str = "appearance.chooser";
const FIT: &str = "settings.wallpaper.fit";
/// More pictures than this need a scroll bar in a window of the usual size.
const ROOM_FOR: usize = 4;

pub fn view(page: &Appearance, desk: &Desk, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.settings;
    let pictures = page.pictures().unwrap_or_default();
    let ring = sizes.wallpaper_ring;
    let all = row(pictures.iter().map(|p| picture(page, p, desk, cx)))
        .wrap()
        .align(Align::Start)
        .gap(sizes.wallpaper_gap[0])
        .line_gap(sizes.wallpaper_gap[1])
        .paddings(1.0, ring, 1.0, ring);
    // In a window of the usual size or a larger one, four pictures always fit.
    let (width, height) = cx.window_size();
    let usual = &cx.look().size.open.settings;
    let window = &cx.look().size.window;
    let frame = 2.0 * (window.border + window.frame + window.well);
    let fits = width + frame >= usual[0] && height + frame >= usual[1];
    let problem = page.problem(desk);
    // What went wrong needs a line, too.
    let scrolls = pictures.len() > ROOM_FOR || !fits || problem.is_some();
    let all = if scrolls {
        // The scroll bar takes some of the room for two pictures beside each other.
        let closer = sizes.wallpaper_gap[0] - 2.0 * ring;
        scroll("settings.wallpapers", all.gap(closer).padding(ring)).grow()
    } else {
        all.rigid()
    };
    let fits = page.fits(desk);
    let fit = fits.iter().position(|(fit, _)| *fit == page.fit(desk));
    let fits = fits
        .iter()
        .map(|(fit, words)| Choice::new(*words).id(format!("{FIT}.{}", name_of(*fit))));
    let ready = desk.setup().is_some();
    let choices = row([
        button("settings.wallpaper.choose", "Choose a picture…").enabled(ready),
        text("Fit").margins(0.0, 0.0, 0.0, 10.0),
        drop_down(FIT, fit, fits)
            .name("Fit")
            .profile_key("appearance.wallpaper")
            .enabled(ready),
    ])
    .gap(8.0)
    .margins(4.0, 0.0, 0.0, 0.0)
    .rigid();
    let problem = problem.map(|words| parts::warning("settings.wallpaper.problem", &words));
    column(
        [heading("Wallpaper"), all, choices]
            .into_iter()
            .chain(problem)
            .chain((!scrolls).then(spacer))
            .chain(parts::scope("wall", &page.scope, desk)),
    )
}

fn picture(page: &Appearance, picture: &Picture, desk: &Desk, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.settings;
    let chosen = page.is_chosen(picture, desk);
    let small = page.thumbnail(picture);
    let shown = small.map(|small| image(small.clone(), Fit::Fill).grow());
    let frame = row(shown)
        .align(Align::Stretch)
        .surface(Part::Wallpaper)
        .selected(chosen)
        .size(sizes.wallpaper[0], sizes.wallpaper[1])
        .rigid();
    let name = text(picture.name.as_str())
        .cut_middle()
        .text_center()
        .when(chosen, View::strong);
    column([frame, name.margins(sizes.wallpaper_name, 0.0, 0.0, 0.0)])
        .width(sizes.wallpaper[0])
        .rigid()
        .id(format!("settings.wallpaper.{}", picture.id))
        .role(Kit::RadioButton)
        .name(picture.name.as_str())
        .checked(chosen)
        .profile_key("appearance.wallpaper")
        .enabled(desk.setup().is_some())
        .clickable()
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
        (_, What::Activate) => {
            if let Some(picture) = id.strip_prefix("settings.wallpaper.") {
                page.choose(picture, desk, cx);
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
