//! What the window shows.

use std::path::Path;

use doma_pictures::{can_save_turn, is_picture};
use doma_toolkit::*;

use crate::{
    app::{Mode, Viewer},
    canvas::Canvas,
};

/// The window with the facts about a picture.
pub const PROPERTIES: &str = "viewer.properties";
/// The window that says what didn't work.
pub const NOTICE: &str = "viewer.notice";
pub const ROOM: &str = "viewer.room";
pub const PICTURE: &str = "viewer.picture";

/// A command: its ID, what it is called, its icon if it has one, and its keys.
type Command = (&'static str, &'static str, &'static str, &'static str);

const PREVIOUS: Command = (
    "viewer.previous",
    "Previous picture",
    "picture-previous",
    "Left",
);
const NEXT: Command = ("viewer.next", "Next picture", "picture-next", "Right");
const FIT: Command = ("viewer.best-fit", "Best fit", "best-fit", "0");
const REAL: Command = ("viewer.actual-size", "Actual size", "actual-size", "1");
const SLIDES: Command = ("viewer.slide-show", "Slide show", "slide-show", "F5");
const LARGER: Command = ("viewer.zoom-in", "Zoom in", "zoom-in", "Plus");
const SMALLER: Command = ("viewer.zoom-out", "Zoom out", "zoom-out", "-");
const LEFT: Command = ("viewer.turn-left", "Turn left", "turn-left", "Ctrl+L");
const RIGHT: Command = ("viewer.turn-right", "Turn right", "turn-right", "Ctrl+R");
const DELETE: Command = ("viewer.delete", "Move to Trash", "delete", "Delete");
const PRINT: Command = ("viewer.print", "Print…", "print", "Ctrl+P");
const COPY: Command = ("viewer.copy", "Copy", "copy", "Ctrl+C");
const FULL: Command = ("viewer.full-screen", "Full screen", "full-screen", "F11");
const SAVE_TURN: Command = ("viewer.save-turn", "Save turned", "save", "Ctrl+S");
const WALLPAPER: Command = ("viewer.set-as-wallpaper", "Set as wallpaper", "", "");
const FOLDER: Command = ("viewer.open-folder", "Open its folder", "folder-open", "");
const ABOUT: Command = ("viewer.properties", "Properties", "", "Alt+Return");

fn item((id, name, icon, keys): Command) -> MenuItem {
    let mut item = MenuItem::new(id, name);
    if !icon.is_empty() {
        item = item.icon(icon);
    }
    if !keys.is_empty() {
        item = item.keys(keys);
    }
    item
}

fn button((id, name, icon, keys): Command) -> View {
    // As in every tip that names keys.
    tool(id, icon)
        .name(name)
        .tooltip(format!("{name} ({keys})"))
}

/// The menu of the picture.
pub fn menu(app: &Viewer) -> Vec<MenuItem> {
    let is_there = app.shown().is_some();
    let file = app.row.now().unwrap_or(Path::new(""));
    let turned = app.turns(file) != 0;
    let full = match app.mode {
        Mode::Window => item(FULL),
        _ => item((FULL.0, "Leave full screen", FULL.2, FULL.3)),
    };
    let mut open_with = MenuItem::new("viewer.open-with", "Open with");
    let others = app.others.iter();
    open_with.children = others
        .map(|other| MenuItem::new(format!("viewer.open-with.app.{}", other.id), &other.name))
        .collect();
    let open_with = open_with.enabled(!app.others.is_empty());
    vec![
        item(NEXT).bold().enabled(app.row.len() > 1),
        item(PREVIOUS).enabled(app.row.len() > 1),
        MenuItem::line(),
        item(SLIDES).enabled(app.row.len() > 1),
        full,
        MenuItem::line(),
        item(LEFT).enabled(is_there),
        item(RIGHT).enabled(is_there),
        item(SAVE_TURN).enabled(is_there && turned && can_save_turn(file)),
        MenuItem::line(),
        open_with,
        item(WALLPAPER).enabled(is_there),
        item(FOLDER).enabled(!app.row.is_empty()),
        MenuItem::line(),
        item(PRINT).enabled(is_there && !app.is_printing),
        item(COPY).enabled(!app.row.is_empty()),
        item(DELETE).enabled(!app.row.is_empty()),
        MenuItem::line(),
        item(ABOUT).enabled(is_there),
    ]
}

/// The picture, or what is in its place.
fn picture(app: &Viewer, ground: Paint, cx: &ViewCx) -> View {
    let room = cx.room(ROOM);
    if !cx.is_trial() {
        app.room.set(room);
    }
    let logical = |px: i32| px as f32 / cx.scale();
    let (width, height) = (logical(room.width), logical(room.height));
    let shown = app.shown();
    let words = match (&app.problem, &shown) {
        (Some(problem), _) => Some(problem.as_str()),
        (None, None) if app.row.is_empty() && !app.is_listing => {
            Some("There is no picture here. Open one in Explorer.")
        }
        _ => None,
    };
    let content = match words {
        Some(words) => row([paragraph(words)
            .id("viewer.problem")
            .text_center()
            .max_width(320.0)])
        .align(Align::Center)
        .justify(Justify::Center)
        .when(app.mode != Mode::Window, |words| words.ink(Paint::Light)),
        None => {
            let sight = app.sight;
            let canvas = Canvas {
                can_move: shown
                    .as_ref()
                    .is_some_and(|shown| sight.can_move(shown.own, room)),
                shown,
                sight,
                ground,
                squares: app.mode == Mode::Window,
                seen: app.seen(),
            };
            View::of(PICTURE, Kit::Image, canvas)
                .name(app.name())
                .value(app.about())
        }
    };
    let content = content.size(width, height).with_menu();
    // It never scrolls. But whatever scrolls knows how much room it has.
    scroll(ROOM, content).bar_when_needed()
}

pub fn main(app: &Viewer, cx: &ViewCx) -> View {
    if app.mode != Mode::Window {
        return column([picture(app, Paint::Ink, cx)]);
    }
    let several = app.row.len() > 1;
    let is_there = app.shown().is_some();
    let by = app.percent();
    let tools = [
        button(PREVIOUS).enabled(several),
        button(NEXT).enabled(several),
        tool_line(),
        button(FIT)
            .on(is_there && app.sight.zoom.is_none())
            .enabled(is_there),
        button(REAL).on(by == Some(100)).enabled(is_there),
        button(SLIDES).enabled(several),
        tool_line(),
        button(LARGER).enabled(is_there),
        button(SMALLER).enabled(is_there && app.sight.zoom.is_some()),
        tool_line(),
        button(LEFT).enabled(is_there),
        button(RIGHT).enabled(is_there),
        tool_line(),
        button(DELETE).enabled(!app.row.is_empty()),
        button(PRINT).enabled(is_there && !app.is_printing),
        button(COPY).enabled(!app.row.is_empty()),
    ];
    let sizes = &cx.look().size.viewer;
    column([
        row([picture(app, Paint::Doc, cx)])
            .align(Align::Stretch)
            .surface(Part::Sunk)
            .grow(),
        row(tools)
            .role(Kit::Toolbar)
            .name("Picture")
            .gap(sizes.gap)
            .align(Align::Center)
            .justify(Justify::Center)
            .height(sizes.row)
            .rigid(),
    ])
}

/// What Search finds in this window besides its buttons.
pub fn commands(app: &Viewer) -> Vec<Menu> {
    vec![Menu::new("viewer.menu", "Picture", menu(app))]
}

fn kind(name: &Path) -> &'static str {
    let ending = name.extension().unwrap_or_default().to_ascii_lowercase();
    match ending.to_str().unwrap_or_default() {
        "jpg" | "jpeg" | "jpe" | "jfif" => "JPEG photo",
        "png" | "apng" => "PNG picture",
        "gif" => "GIF picture",
        "webp" => "WebP picture",
        "bmp" | "dib" => "Bitmap",
        "tif" | "tiff" => "TIFF picture",
        "ico" => "Icon",
        "svg" | "svgz" => "SVG drawing",
        "avif" => "AVIF picture",
        "heic" | "heif" | "hif" => "HEIC photo",
        "jxl" => "JPEG XL picture",
        _ if is_picture(name) => "Picture of a camera or program",
        _ => "Picture",
    }
}

/// The window with the facts.
pub fn properties(app: &Viewer) -> View {
    let Some(file) = app.row.now() else {
        return View::new();
    };
    let folder = file
        .parent()
        .unwrap_or(Path::new("/"))
        .display()
        .to_string();
    let about = std::fs::metadata(file).ok();
    let bytes = about.as_ref().map_or(0, |about| about.len());
    let size = format!(
        "{} ({} bytes)",
        doma_explorer::words::size(bytes),
        doma_explorer::words::number(bytes)
    );
    let own = app
        .shown()
        .map(|shown| format!("{} x {} pixels", shown.own.0, shown.own.1));
    let (name, own) = (app.name(), own.unwrap_or_default());
    let place = format!("{} of {}", app.row.place(), app.row.len());
    let lines = [
        ("Name:", name.as_str()),
        ("Type:", kind(file)),
        ("Location:", folder.as_str()),
        ("Dimensions:", own.as_str()),
        ("Size:", size.as_str()),
        ("Picture:", place.as_str()),
    ];
    let close = doma_toolkit::button("viewer.properties.close", "Close");
    dialog(
        "image",
        [facts(lines).label_width(Track::Is(80.0.into()))],
        [close.on_return().on_escape()],
    )
}

pub fn notice(words: &str) -> View {
    let close = doma_toolkit::button("viewer.notice.close", "OK");
    in_the_middle(dialog(
        "warning",
        [paragraph(words)],
        [close.on_return().on_escape()],
    ))
}
