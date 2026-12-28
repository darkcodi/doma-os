//! What a window shows: the box with the tools, the paper, the colors and what is known about them.

use doma_look::Pattern;
use doma_toolkit::*;
use kurbo::{BezPath, Circle, Shape};
use serde_json::json;

use crate::{
    app::Paint as App,
    canvas::{Paper, around, paper_grips, selection_grips},
    image::Pixel,
    shapes::Filling,
    sheet::Sheet,
    stroke::{Tip, outline},
    tools::{BRUSHES, ERASERS, LETTERS, LINES, SPRAYS, TIPS, Tool, Tools, ZOOMS},
};

pub const CANVAS: &str = "paint.canvas";
pub const VIEW: &str = "paint.view";
pub const STATUS: &str = "paint.status";

pub fn main_view(app: &App, sheet: &Sheet, cx: &ViewCx) -> View {
    let tools = &app.tools;
    column([
        menus(app, sheet),
        row([tool_box(tools, sheet, cx), paper(sheet, tools, cx)])
            .align(Align::Stretch)
            .grow(),
        color_bar(tools, cx),
        status(sheet, tools),
    ])
}

fn menus(app: &App, sheet: &Sheet) -> View {
    let tools = &app.tools;
    let selection = sheet.doc.selection().is_some();
    let writes = sheet.writing().is_some();
    let ready = sheet.busy.is_none();
    let item = |id: &str, text: &str| MenuItem::new(id, text).enabled(ready);
    let zoom = sheet.zoom_now.get();
    let zooms = ZOOMS
        .iter()
        .filter(|zoom| zoom.log2().fract() == 0.0)
        .map(|step| {
            let item = item(
                &format!("paint.zoom.{}", percent(*step)),
                &format!("{}%", percent(*step)),
            );
            let item = item.chosen(sheet.zoom == Some(*step));
            if *step == 1.0 {
                item.keys("Ctrl+1")
            } else {
                item
            }
        });
    menu_bar([
        Menu::new(
            "paint.menu.file",
            "File",
            [
                item("paint.new", "New").keys("Ctrl+N"),
                item("paint.open", "Open…").keys("Ctrl+O"),
                item("paint.save", "Save").keys("Ctrl+S"),
                item("paint.save-as", "Save as…").keys("Ctrl+Shift+S"),
                MenuItem::line(),
                item("paint.print", "Print…").keys("Ctrl+P").enabled(ready),
                MenuItem::line(),
                MenuItem::new("paint.close", "Close").does(WindowAction::Close),
            ],
        ),
        Menu::new(
            "paint.menu.edit",
            "Edit",
            [
                item("paint.undo", "Undo")
                    .keys("Ctrl+Z")
                    .enabled(ready && (sheet.doc.can_undo() || sheet.is_changed())),
                item("paint.redo", "Redo")
                    .keys("Ctrl+Y")
                    .enabled(ready && sheet.doc.can_redo()),
                MenuItem::line(),
                item("paint.cut", "Cut")
                    .keys("Ctrl+X")
                    .enabled(ready && (selection || writes)),
                item("paint.copy", "Copy").keys("Ctrl+C"),
                item("paint.paste", "Paste")
                    .keys("Ctrl+V")
                    .enabled(ready && (app.can_paste || writes)),
                item("paint.clear-selection", "Clear selection")
                    .keys("Delete")
                    .enabled(ready && selection),
                item("paint.select-all", "Select all").keys("Ctrl+A"),
                MenuItem::line(),
                item("paint.crop", "Crop")
                    .keys("Ctrl+Shift+X")
                    .enabled(ready && selection),
            ],
        ),
        Menu::new(
            "paint.menu.view",
            "View",
            [
                item("paint.fit", "Fit to window")
                    .keys("Ctrl+0")
                    .chosen(sheet.zoom.is_none()),
                MenuItem::submenu("paint.zoom", "Zoom", zooms),
                item("paint.zoom-in", "Zoom in").keys("Ctrl+Plus"),
                item("paint.zoom-out", "Zoom out").keys("Ctrl+-"),
                MenuItem::line(),
                item("paint.grid", "Show grid")
                    .keys("Ctrl+G")
                    .checked(tools.grid)
                    .enabled(ready && zoom >= GRID_FROM),
            ],
        ),
        Menu::new(
            "paint.menu.image",
            "Image",
            [
                MenuItem::submenu(
                    "paint.turn",
                    "Flip and rotate",
                    [
                        item("paint.turn.across", "Flip left and right"),
                        item("paint.turn.down", "Flip top and bottom"),
                        MenuItem::line(),
                        item("paint.turn.right", "Rotate to the right").keys("Ctrl+R"),
                        item("paint.turn.left", "Rotate to the left").keys("Ctrl+Shift+R"),
                        item("paint.turn.half", "Turn upside down"),
                    ],
                ),
                item("paint.stretch", "Stretch…").keys("Ctrl+W"),
                item("paint.invert", "Invert colors").keys("Ctrl+I"),
                item("paint.attributes", "Attributes…").keys("Ctrl+E"),
                item("paint.clear", "Clear image").keys("Ctrl+Shift+N"),
                MenuItem::line(),
                item("paint.covers", "Draw opaque").checked(tools.covers),
            ],
        ),
        Menu::new(
            "paint.menu.colors",
            "Colors",
            [
                item("paint.edit-color", "Edit color…"),
                item("paint.swap", "Swap the two colors").keys("Ctrl+Shift+C"),
                item("paint.first-colors", "Bring back all colors")
                    .enabled(ready && tools.palette != crate::tools::first_palette()),
            ],
        ),
        Menu::help("paint"),
    ])
}

/// Lines between the pixels only help if those are large.
pub const GRID_FROM: f64 = 4.0;

pub fn percent(zoom: f64) -> String {
    let percent = zoom * 100.0;
    match percent.fract() == 0.0 {
        true => format!("{percent}"),
        false if percent >= 10.0 => format!("{percent:.0}"),
        false => format!("{percent:.1}"),
    }
}

pub fn selection_menu(sheet: &Sheet) -> Vec<MenuItem> {
    let ready = sheet.busy.is_none();
    [
        ("paint.cut", "Cut"),
        ("paint.copy", "Copy"),
        ("paint.crop", "Crop"),
        ("paint.clear-selection", "Clear selection"),
    ]
    .map(|(id, text)| MenuItem::new(id, text).enabled(ready))
    .into()
}

// --- The paper

fn paper(sheet: &Sheet, tools: &Tools, cx: &ViewCx) -> View {
    let image = sheet.shown(tools);
    if let Some((at, port)) = cx.scroll_place(VIEW)
        && !cx.is_trial()
    {
        sheet.scrolled.set(at);
        sheet.port.set(port);
    }
    let zoom = sheet.zoom.unwrap_or_else(|| {
        let room = cx.room(VIEW);
        let margin = f64::from(around(cx));
        let part = |room: i32, all: i32| (f64::from(room) - margin) / f64::from(all);
        let own = sheet.doc.image();
        part(room.width, own.width())
            .min(part(room.height, own.height()))
            .clamp(0.02, 1.0)
    });
    if !cx.is_trial() {
        sheet.zoom_now.set(zoom);
    }
    let frame = sheet.frame(tools);
    let marks = sheet.marks_in_text(tools);
    let (caret, marked) = marks.map_or((None, Vec::new()), |(caret, marked)| (Some(caret), marked));
    let writes = sheet.writing().is_some();
    let grips = match (sheet.busy.is_some() || writes, sheet.has_grips(), frame) {
        (true, ..) => Vec::new(),
        (_, true, Some(frame)) => selection_grips(frame, zoom, cx),
        _ => paper_grips(sheet.doc.image(), zoom, cx),
    };
    let paper = Paper {
        zoom,
        grid: tools.grid && zoom >= GRID_FROM,
        part: (cx.visible_across(VIEW), cx.visible(VIEW)),
        pulled: sheet.paper_pulled(),
        frame,
        caret,
        marked,
        tip: tools.tip().filter(|(tip, _)| *tip != Tip::Pencil),
        cursor: match tools.tool {
            _ if sheet.busy.is_some() => Cursor::Wait,
            Tool::Text if writes => Cursor::Text,
            _ => Cursor::Cross,
        },
        writes,
        trial: cx.is_trial(),
        above: sheet.above(tools),
        image,
    };
    scroll_both(VIEW, paper.view(cx, grips))
        .bar_when_needed()
        .surface(Part::Ground)
        .ink(Paint::Ink)
}

// --- The tools

fn tool_box(tools: &Tools, sheet: &Sheet, cx: &ViewCx) -> View {
    let size = &cx.look().size.paint;
    let ready = sheet.busy.is_none();
    let button = |own: &Tool| {
        tool(format!("paint.tool.{}", own.key()), own.icon())
            .tip(own.name())
            .on(*own == tools.tool)
            .enabled(ready)
            .size(size.tool, size.tool)
            .rigid()
    };
    let rows = Tool::ALL.chunks(2).map(|two| row(two.iter().map(button)));
    column([
        column(rows)
            .role(Kit::Toolbar)
            .name("Tools")
            .id("paint.tools"),
        options(tools, sheet, cx),
    ])
    .gap(4.0)
    .paddings(4.0, 4.0, 0.0, 4.0)
    .rigid()
}

/// The sizes and the other things that can be set for a tool.
fn options(tools: &Tools, sheet: &Sheet, cx: &ViewCx) -> View {
    let size = &cx.look().size.paint;
    let [wide, high] = size.options;
    let line = size.line;
    let sample = |id: String, name: String, shows: Shows, on: bool| {
        View::of(id, Kit::RadioButton, Sample { shows })
            .name(name.as_str())
            .tooltip(name)
            .selected(on)
            .checked(on)
            .height(line)
    };
    let lines = || {
        let one = |width: &u8| {
            let name = match width {
                1 => "1 pixel wide".to_string(),
                width => format!("{width} pixels wide"),
            };
            sample(
                format!("paint.line.{width}"),
                name,
                Shows::Line(*width),
                tools.line == *width,
            )
        };
        LINES.iter().map(one).collect::<Vec<_>>()
    };
    let covers = |covers: bool| {
        [
            (true, "Opaque background"),
            (false, "Transparent background"),
        ]
        .map(|(on, name)| {
            let id = if on {
                "paint.opaque"
            } else {
                "paint.transparent"
            };
            sample(id.into(), name.into(), Shows::Covers(on), covers == on).height(line * 2.0)
        })
        .to_vec()
    };
    let inside: Vec<View> = match tools.tool {
        Tool::Select | Tool::FreeSelect => covers(tools.covers),
        Tool::Eraser => {
            let one = |size: &u8| {
                let name = format!("{size} pixels wide");
                sample(
                    format!("paint.eraser.{size}"),
                    name,
                    Shows::Square(*size),
                    tools.eraser == *size,
                )
                .height(line * 1.5)
            };
            ERASERS.iter().map(one).collect()
        }
        Tool::Spray => {
            let one = |size: &u8| {
                let name = format!("{size} pixels wide");
                sample(
                    format!("paint.spray.{size}"),
                    name,
                    Shows::Spray(*size),
                    tools.spray == *size,
                )
                .height(line * 2.0)
            };
            SPRAYS.iter().map(one).collect()
        }
        Tool::Brush => {
            let names = ["Round", "Square", "Slanted like /", "Slanted like \\"];
            let row_of = |(tip, name): (usize, &str)| {
                row(BRUSHES.iter().enumerate().map(|(at, size)| {
                    let id = format!("paint.brush.{tip}.{at}");
                    let name = format!("{name}, {size} pixels");
                    sample(
                        id,
                        name,
                        Shows::Tip(TIPS[tip], *size),
                        tools.brush == (tip, at),
                    )
                    .share(1.0)
                }))
            };
            let rows = names.into_iter().enumerate().map(row_of);
            rows.map(|row| row.height(line * 1.5)).collect()
        }
        Tool::Zoom => {
            let one = |zoom: Option<f64>| {
                let (id, name) = match zoom {
                    None => ("paint.fit".to_string(), "Fit".to_string()),
                    Some(zoom) => {
                        let percent = percent(zoom);
                        (format!("paint.zoom.{percent}"), format!("{percent}%"))
                    }
                };
                let shows = Shows::Words(name.clone());
                sample(id, name, shows, sheet.zoom == zoom)
            };
            let all = [None, Some(0.5), Some(1.0), Some(2.0), Some(4.0), Some(8.0)];
            all.into_iter().map(one).collect()
        }
        Tool::Text => {
            let at = LETTERS.iter().position(|size| *size == tools.letters);
            let sizes = LETTERS.iter().map(|size| size.to_string());
            let mut all = vec![
                drop_down("paint.letters", at, sizes)
                    .unchosen(tools.letters.to_string())
                    .name("Size of the letters")
                    .tooltip("Size of the letters, in pixels"),
                check_box("paint.bold", "Bold", tools.bold).margins(3.0, 0.0, 3.0, 2.0),
            ];
            all.extend(
                covers(tools.text_covers)
                    .into_iter()
                    .map(|view| view.height(line * 1.6)),
            );
            all
        }
        own if own.has_filling() => {
            let fillings = [
                (Filling::Outline, "outline", "Only a line"),
                (Filling::Both, "both", "A line around the background color"),
                (Filling::Solid, "solid", "Filled, without a line"),
            ];
            let one = |(filling, id, name): (Filling, &str, &str)| {
                let id = format!("paint.filling.{id}");
                sample(
                    id,
                    name.into(),
                    Shows::Filling(filling),
                    tools.filling == filling,
                )
                .share(1.0)
            };
            let mut all = vec![row(fillings.map(one))];
            all.extend(lines().into_iter().map(|view| view.height(line - 2.0)));
            all
        }
        own if own.has_line() => lines(),
        _ => Vec::new(),
    };
    column(inside)
        .id("paint.options")
        .role(Kit::RadioGroup)
        .name("Options of the tool")
        .surface(Part::Panel)
        .padding(2.0)
        .size(wide, high)
        .rigid()
}

/// What a sample looks like.
#[derive(Debug, Clone, PartialEq)]
enum Shows {
    Line(u8),
    Square(u8),
    Spray(u8),
    Tip(Tip, u8),
    Filling(Filling),
    Covers(bool),
    Words(String),
}

/// One of the things that can be set for a tool, shown as what it does.
#[derive(Debug, Clone, PartialEq)]
struct Sample {
    shows: Shows,
}

impl Control for Sample {
    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let on = cx.mood().selected;
        let look = cx.look;
        let (ink, ground) = match on {
            true => (
                look.color(Paint::SelectInk),
                Some(look.color(Paint::Select)),
            ),
            false => (look.color(Paint::Ink), None),
        };
        if let Some(ground) = ground {
            cx.fill(rect, ground);
        }
        let middle = |size: Size| rect.centered(size);
        match &self.shows {
            Shows::Line(width) => {
                // Wide ones are cut down to what a row has room for, but stay in order.
                let high = match width {
                    0..=3 => cx.px(f32::from(*width)),
                    width => cx.px(3.0 + f32::from(*width - 3) * 0.55),
                };
                let high = high.min(rect.height - cx.px(2.0));
                cx.fill(middle(Size::new(rect.width - cx.px(8.0), high)), ink);
            }
            Shows::Square(size) => {
                let side = cx.px(2.0 + f32::from(*size).sqrt() * 1.6);
                cx.fill(middle(Size::new(side, side)), ink);
            }
            Shows::Spray(size) => {
                let (reach, dot) = (
                    f64::from(cx.px(2.0 + f32::from(*size).sqrt() * 1.35)),
                    cx.px(1.0),
                );
                let (x, y) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
                // Evenly over a circle, each dot a little further than the last one.
                let count = 10 + i32::from(*size) / 2;
                for at in 0..count {
                    let far = (f64::from(at) / f64::from(count)).sqrt() * reach;
                    let way = kurbo::Vec2::from_angle(f64::from(at) * 2.4) * far;
                    cx.fill(Rect::new(x + way.x as i32, y + way.y as i32, dot, dot), ink);
                }
            }
            Shows::Tip(tip, size) => {
                let size = f64::from(cx.px(1.5 + f32::from(*size).sqrt() * 2.0));
                let at = kurbo::Point::new(
                    f64::from(rect.x) + f64::from(rect.width) / 2.0,
                    f64::from(rect.y) + f64::from(rect.height) / 2.0,
                );
                let mut path = BezPath::new();
                match tip {
                    Tip::Round => path = Circle::new(at, size / 2.0).to_path(0.05),
                    _ => {
                        for (corner, place) in outline(*tip, size, at).into_iter().enumerate() {
                            match corner {
                                0 => path.move_to(place),
                                _ => path.line_to(place),
                            }
                        }
                        path.close_path();
                    }
                }
                cx.shape(path, ink);
            }
            Shows::Filling(filling) => {
                let one = cx.px(1.0);
                let place = middle(Size::new(cx.px(9.0), cx.px(7.0)));
                let inside = match (filling, on) {
                    (Filling::Outline, _) => ground.unwrap_or(look.color(Paint::Face)),
                    (Filling::Both, true) => look.color(Paint::Shadow),
                    (Filling::Both, false) => look.color(Paint::Doc),
                    (Filling::Solid, _) => ink,
                };
                cx.fill(place, ink);
                cx.fill(place.inset(one), inside);
            }
            Shows::Covers(covers) => {
                // A red dot on white, over a blue one: the white covers it, or it doesn't.
                let one = |logical: f32| f64::from(cx.px(logical));
                let place = middle(Size::new(cx.px(26.0), cx.px(18.0)));
                let (x, y) = (f64::from(place.x), f64::from(place.y));
                let dot = |x: f64, y: f64, size: f64| Circle::new((x, y), size).to_path(0.05);
                let below = dot(x + one(9.0), y + one(8.0), one(7.0));
                let above = dot(x + one(18.0), y + one(11.0), one(4.5));
                cx.shape(below, look.color(Paint::StorageApps));
                if *covers {
                    let paper = Rect::new(
                        place.x + cx.px(11.0),
                        place.y + cx.px(4.0),
                        cx.px(14.0),
                        cx.px(14.0),
                    );
                    cx.fill(paper, look.color(Paint::Doc));
                }
                cx.shape(above, look.color(Paint::StorageTemporary));
            }
            Shows::Words(words) => {
                let text = cx.lay_out(words);
                let at = middle(text.size());
                let y = cx.middle(rect, &text);
                cx.push(Op::Text {
                    text,
                    at: Point::new(at.x, y),
                    ink,
                    tones: Vec::new(),
                });
            }
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn focus_by_click(&self) -> bool {
        false
    }
}

// --- The colors

fn color_bar(tools: &Tools, cx: &ViewCx) -> View {
    let size = &cx.look().size.paint;
    let swatch = |(at, color): (usize, &Pixel)| {
        View::of(format!("paint.color.{at}"), Kit::ColorWell, Swatch { color: *color })
            .name(format!("Color {}", at + 1))
            .value(crate::dialogs::code(*color))
            .tooltip("Click to draw with it, and with the right button for the background. A double-click changes it.")
            .surface(Part::Sunk)
            .size(size.color, size.color)
            .rigid()
    };
    let all: Vec<View> = tools.palette.iter().enumerate().map(swatch).collect();
    let half = all.len().div_ceil(2);
    let mut all = all.into_iter();
    let rows = [(); 2].map(|()| row(all.by_ref().take(half).collect::<Vec<_>>()));
    let [wide, high] = size.chosen;
    let chosen = View::of(
        "paint.colors",
        Kit::ColorWell,
        Chosen {
            colors: tools.colors,
        },
    )
    .name("The color to draw with, and the background")
    .value(tools.colors.map(crate::dialogs::code).join(" "))
    .tooltip("The color to draw with, and the background. A click swaps them.")
    .surface(Part::Sunk)
    .size(wide, high)
    .rigid();
    row([
        chosen,
        column(rows)
            .id("paint.palette")
            .role(Kit::Group)
            .name("Colors"),
    ])
    .gap(2.0)
    .align(Align::Center)
    .paddings(0.0, 4.0, 0.0, 10.0)
    .height(size.bar)
    .rigid()
}

fn color([r, g, b, a]: Pixel) -> Color {
    Color::new(r, g, b, a)
}

#[derive(Debug, Clone, PartialEq)]
struct Swatch {
    color: Pixel,
}

impl Control for Swatch {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect().inset(cx.px(2.0));
        cx.fill(place, color(self.color));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let right = |button: &MouseButton| *button == MouseButton::Right;
        match input {
            Input::Press {
                button, count: 2, ..
            } => {
                cx.tell(What::Custom(
                    json!({ "edit": true, "right": right(button) }),
                ));
                true
            }
            Input::Press { button, .. } => {
                cx.tell(What::Custom(json!({ "right": right(button) })));
                true
            }
            Input::Release { .. } => true,
            _ => false,
        }
    }

    fn interactive(&self) -> bool {
        true
    }

    fn actions(&self) -> &'static [&'static str] {
        &["click"]
    }

    fn act(&self, action: &str, _: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "click" {
            return Err(Refusal::unsupported(action));
        }
        cx.tell(What::Custom(json!({ "right": false })));
        Ok(())
    }
}

/// The two colors that are drawn with: the one of the left button in front.
#[derive(Debug, Clone, PartialEq)]
struct Chosen {
    colors: [Pixel; 2],
}

impl Control for Chosen {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect().inset(cx.px(2.0));
        let checks = Pattern::Checks {
            size: 1.0,
            color: cx.color(Paint::Light),
        };
        let scale = cx.scale();
        cx.push(Op::Fill {
            rect: place,
            color: cx.look.color(Paint::Face),
        });
        cx.push(Op::Tile {
            rect: place,
            origin: place.origin(),
            pattern: checks,
            scale,
        });
        let side = cx.px(15.0);
        let (near, far) = (cx.px(4.0), cx.px(11.0));
        let across = (place.width - side - (far - near)) / 2;
        let down = (place.height - side - (far - near)) / 2;
        for (off, own) in [(far - near, self.colors[1]), (0, self.colors[0])] {
            let box_ = Rect::new(place.x + across + off, place.y + down + off, side, side);
            cx.surface_as(Part::Flat, State::Rest, box_);
            cx.fill(box_.inset(cx.px(1.0)), cx.look.color(Paint::Face));
            cx.fill(box_.inset(cx.px(2.0)), color(own));
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn interactive(&self) -> bool {
        true
    }
}

// --- What is known

fn status(sheet: &Sheet, tools: &Tools) -> View {
    let words = sheet.busy.unwrap_or(tools.tool.hint());
    let place = sheet
        .over
        .map_or(String::new(), |(x, y)| format!("{x}, {y}"));
    let image = sheet.doc.image();
    let pulled = sheet.pulled_size();
    let size = |(width, height): (i32, i32)| format!("{width} × {height}");
    let (small, size) = match pulled {
        Some(own) => ("selection", size(own)),
        None => ("picture", size((image.width(), image.height()))),
    };
    status_bar([
        label(STATUS, words),
        label("paint.place", place).width(84.0),
        label("paint.dimensions", size).value(small).width(96.0),
        label(
            "paint.scale",
            format!(
                "{}%",
                percent((sheet.zoom_now.get() * 100.0).round() / 100.0)
            ),
        )
        .width(52.0),
    ])
}

/// How large a window opens: wide enough for a picture of a display with 16 to 9, and with nothing left over below it.
pub fn window_size() -> (f32, f32) {
    (960.0, 596.0)
}
