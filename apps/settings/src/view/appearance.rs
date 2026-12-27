use super::{chooser, parts};
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::appearance::{Appearance, LIST, Msg, Thumbnail};
use doma_toolkit::{
    Align, Choice, Control, DrawCx, Event, Fit, Flaw, Kit, Len, List, Paint, Part, Rect, Selection,
    State, Value, View, ViewCx, What, WindowSpec, button, column, drop_down, heading, image, named,
    row, stack, text,
};

const CHOOSER: &str = "appearance.chooser";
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
    let [width, height] = cx.look().size.settings.preview;
    let whole = |picture: &Thumbnail| image(picture.clone(), Fit::Fill).pinned(0.0, 0.0, 0.0, 0.0);
    let pictures: Vec<View> = match (shown, fit) {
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
        (Some(picture), _) => vec![whole(picture)],
    };
    let bar = View {
        control: Some(std::rc::Rc::new(SmallTaskbar)),
        ..View::new()
    }
    .height(6.0);
    let glass = stack(
        pictures
            .into_iter()
            .chain([bar.pinned(0.0, Len::Auto, 0.0, 0.0)]),
    )
    .surface(Part::Preview)
    .clip()
    .size(width, height);
    let screen = View {
        control: Some(std::rc::Rc::new(SmallScreen)),
        ..View::new()
    }
    .child(glass.margins(CASE, CASE, 0.0, CASE).rigid())
    .size(width + 2.0 * CASE, height + CASE + CHIN + FOOT)
    .align_self(Align::Center)
    .rigid();
    screen
        .id("settings.wallpaper.preview")
        .role(Kit::Image)
        .name("How the desktop looks")
}

/// The case around the small screen, the part below the glass, and what it stands on.
const CASE: f32 = 10.0;
const CHIN: f32 = 18.0;
const FOOT: f32 = 13.0;

/// The case and the foot of the screen in [`preview`].
#[derive(Debug, PartialEq)]
struct SmallScreen;

impl Control for SmallScreen {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, line) = (cx.rect(), cx.px(1.0));
        let (foot, case) = (cx.px(FOOT), cx.px(CASE));
        let body = Rect::new(rect.x, rect.y, rect.width, rect.height - foot);
        let middle = rect.x + rect.width / 2;
        // From the back to the front: the plate, the neck, the case, and the edge of the glass.
        let (wide, high) = (cx.px(84.0), cx.px(7.0));
        let plate = Rect::new(middle - wide / 2, rect.bottom() - high, wide, high);
        cx.surface_as(Part::Button, State::Rest, plate);
        let neck = Rect::new(
            middle - cx.px(18.0),
            body.bottom() - line,
            cx.px(36.0),
            foot - high + 2 * line,
        );
        let (face, shadow) = (cx.color(Paint::Face), cx.color(Paint::Shadow));
        cx.fill(neck, shadow);
        cx.fill(neck.inset_by(line, 0, 3 * line, 0), face);
        cx.surface_as(Part::Button, State::Rest, body);
        let glass = Rect::from_edges(
            body.x + case - 2 * line,
            body.y + case - 2 * line,
            body.right() - case + 2 * line,
            body.bottom() - cx.px(CHIN) + 2 * line,
        );
        cx.surface_as(Part::Sunk, State::Rest, glass);
        // The button that switches it on, and its light.
        let button = Rect::new(
            body.right() - case - cx.px(8.0),
            body.bottom() - cx.px(11.0),
            cx.px(8.0),
            cx.px(5.0),
        );
        cx.surface_as(Part::Button, State::Rest, button);
        let light = Rect::new(button.x - cx.px(7.0), button.y + line, 3 * line, 2 * line);
        let yes = cx.color(Paint::Yes);
        cx.fill(light, yes);
    }
}

/// The bar at the bottom of the small screen, too small for more than its button and its signs.
#[derive(Debug, PartialEq)]
struct SmallTaskbar;

impl Control for SmallTaskbar {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, line) = (cx.rect(), cx.px(1.0));
        let (face, light, shadow) = (
            cx.color(Paint::Face),
            cx.color(Paint::Light),
            cx.color(Paint::Shadow),
        );
        cx.fill(rect, face);
        cx.fill(Rect::new(rect.x, rect.y, rect.width, line), light);
        let button = Rect::new(rect.x + line, rect.y + 2 * line, 11 * line, 3 * line);
        cx.fill(button, shadow);
        cx.fill(Rect::new(button.x, button.y, 10 * line, 2 * line), light);
        cx.fill(
            Rect::new(button.x + line, button.y + line, 9 * line, line),
            face,
        );
        let signs = Rect::new(
            rect.right() - 16 * line,
            rect.y + 2 * line,
            15 * line,
            3 * line,
        );
        cx.fill(signs, shadow);
        cx.fill(signs.inset_by(line, line, 0, 0), light);
        cx.fill(signs.inset_by(line, line, line, line), face);
    }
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
