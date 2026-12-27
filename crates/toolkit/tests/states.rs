//! The controls in all their states, compared pixel by pixel with those of the design in `design/states.png`.
//!
//! What differs is written into the folder `states` in the temporary folder of Cargo: what the toolkit draws, and the
//! differences in red.

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "states",
    name: "States",
};
const SIZE: (f32, f32) = (720.0, 760.0);

struct States;

/// A control at the place where the design's page has it.
fn at(x: f32, y: f32, width: f32, height: f32, view: View) -> View {
    // The box is as large as in the page, and what is in it as large as it wants to be.
    column([view])
        .align(Align::Start)
        .size(width, height)
        .at(x, y)
}

fn tools() -> View {
    tool_bar([
        tool("tool.back", "back").words("Back").with_drop(),
        tool("tool.forward", "forward")
            .tip("Forward")
            .disabled(true),
        tool("tool.up", "up").tip("Up"),
        tool_line(),
        tool("tool.search", "search").words("Search"),
        tool("tool.folders", "folders").words("Folders").on(true),
        tool_line(),
        tool("tool.copy", "copy").tip("Copy"),
        tool("tool.again", "back").words("Back").with_drop(),
        tool("tool.undo", "undo").words("Undo").disabled(true),
        tool_line(),
        tool("tool.views", "views").tip("Views").only_drop(),
        tool("tool.none", "views").tip("Views").disabled(true),
    ])
    .width(SIZE.0)
}

fn menus(id: &str) -> [Menu; 5] {
    let file = [
        MenuItem::new("file.open", "Open").bold(),
        MenuItem::new("file.window", "Open in new window"),
        MenuItem::line(),
        MenuItem::new("file.keep", "Keep after restart").checked(true),
        MenuItem::new("file.include", "Include in repository").checked(false),
        MenuItem::new("file.encrypted", "Encrypted")
            .checked(true)
            .disabled(true),
        MenuItem::line(),
        MenuItem::submenu(
            "file.sort",
            "Sort by",
            [
                MenuItem::new("file.sort.name", "Name").chosen(true),
                MenuItem::new("file.sort.size", "Size").chosen(false),
            ],
        ),
        MenuItem::submenu(
            "file.send",
            "Send to",
            [MenuItem::new("file.send.home", "Home")],
        )
        .disabled(true),
        MenuItem::new("file.rename", "Rename").keys("F2"),
        MenuItem::new("file.cut", "Cut")
            .keys("Alt+X")
            .disabled(true),
        MenuItem::new("file.close", "Close").keys("Alt+F4"),
    ];
    let mut file = Some(file);
    ["File", "Edit", "View", "Tools", "Help"].map(|name| {
        let items = file.take().map_or_else(
            || vec![MenuItem::new(format!("{id}.{name}.x"), "x")],
            Vec::from,
        );
        Menu::new(
            format!("{id}.{name}"),
            name,
            if id == "bar" { items } else { Vec::new() },
        )
    })
}

impl App for States {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("states", "States", SIZE.0, SIZE.1).min_size(SIZE.0, SIZE.1)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        let button = |id: &str, words: &str| button(id, words);
        let tabs =
            |id: &str, chosen: usize, page: View| sheetless(id, chosen, page).size(320.0, 100.0);
        stack([
            at(10.0, 10.0, 75.0, 23.0, button("button.plain", "Change…")),
            at(
                95.0,
                10.0,
                75.0,
                23.0,
                button("button.off", "Apply").disabled(true),
            ),
            at(
                180.0,
                10.0,
                75.0,
                23.0,
                button("button.default", "OK").on_return(),
            ),
            at(265.0, 10.0, 75.0, 23.0, button("button.focus", "Cancel")),
            at(
                350.0,
                10.0,
                75.0,
                23.0,
                button("button.default-focus", "OK").on_return(),
            ),
            at(435.0, 10.0, 75.0, 23.0, button("button.pressed", "Browse…")),
            at(
                520.0,
                10.0,
                75.0,
                23.0,
                button("button.default-pressed", "OK").on_return(),
            ),
            at(
                605.0,
                10.0,
                110.0,
                23.0,
                // As narrow as in the design.
                button("button.wide", "Go to this version").on_purpose(Flaw::Outside),
            ),
            at(
                10.0,
                45.0,
                118.0,
                17.0,
                check_box("check.empty", "Keep after restart", false),
            ),
            at(
                130.0,
                45.0,
                118.0,
                17.0,
                check_box("check.on", "Keep after restart", true),
            ),
            at(
                250.0,
                45.0,
                118.0,
                17.0,
                check_box("check.off", "Encrypt contents", false).disabled(true),
            ),
            at(
                370.0,
                45.0,
                118.0,
                17.0,
                check_box("check.on-off", "Encrypt contents", true).disabled(true),
            ),
            at(490.0, 45.0, 80.0, 17.0, radio("radio.empty", "Warm", false)),
            at(580.0, 45.0, 80.0, 17.0, radio("radio.on", "Warmer", true)),
            at(
                10.0,
                75.0,
                180.0,
                21.0,
                text_field("field.plain", "Scratch")
                    .name("Name")
                    .width(180.0),
            ),
            at(
                200.0,
                75.0,
                180.0,
                21.0,
                field_box(
                    Some("home".into()),
                    text_field("field.icon", "/home/ana").name("Address").grow(),
                    Some("field.drop"),
                )
                .width(180.0),
            ),
            at(
                390.0,
                75.0,
                150.0,
                21.0,
                text_field("field.off", "Nobody")
                    .name("Owner")
                    .disabled(true)
                    .width(150.0),
            ),
            at(
                550.0,
                75.0,
                130.0,
                21.0,
                drop_down("drop", Some(0), ["2560 × 1440"])
                    .name("Resolution")
                    .width(130.0),
            ),
            at(
                10.0,
                110.0,
                320.0,
                100.0,
                tabs("tabs.first", 0, column([separator()])),
            ),
            at(
                345.0,
                110.0,
                320.0,
                100.0,
                tabs(
                    "tabs.second",
                    1,
                    column([column([]).surface(Part::SeparatorDown).size(2.0, 40.0)])
                        .align(Align::Start),
                ),
            ),
            at(0.0, 220.0, SIZE.0, 26.0, tools()),
            at(
                0.0,
                250.0,
                SIZE.0,
                27.0,
                address_bar("address", "home", "/home/ana").width(SIZE.0),
            ),
            at(
                0.0,
                280.0,
                SIZE.0,
                20.0,
                status_bar([
                    label("status.items", "13 items (4 temporary)"),
                    label("status.free", "1.2 TB free"),
                    row([icon("computer", 16.0), text("This computer")]).gap(4.0),
                ])
                .width(SIZE.0),
            ),
            at(0.0, 310.0, 340.0, 20.0, menu_bar(menus("bar"))),
            at(
                350.0,
                310.0,
                370.0,
                20.0,
                menu_bar_with_logo(menus("logo")).width(370.0),
            ),
            at(
                350.0,
                338.0,
                22.0,
                22.0,
                tool("main", "views").tip("Menu").only_drop(),
            ),
            at(
                10.0,
                565.0,
                330.0,
                64.0,
                balloon(
                    "balloon",
                    "info",
                    "2 changes are not committed",
                    "Click here to look at them, then commit and push.",
                )
                .tail_at(116.0),
            ),
            at(
                350.0,
                580.0,
                340.0,
                125.0,
                alert(
                    "message",
                    "warning",
                    "The new kernel starts after a restart.",
                    "Until then, the one before goes on running.",
                    [
                        button("message.now", "Restart now"),
                        button("message.later", "Later").on_return(),
                    ],
                )
                .width(340.0),
            ),
            at(
                10.0,
                633.0,
                320.0,
                52.0,
                group("group", "Night light", [radio("group.off", "Off", true)]).width(320.0),
            ),
            at(
                10.0,
                710.0,
                320.0,
                34.0,
                facts([("Type:", "Folder"), ("Location:", "/home/ana")]).width(320.0),
            ),
        ])
        .size(SIZE.0, SIZE.1)
    }

    fn event(&mut self, _: Event, _: &mut Cx<()>) {}

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        let big = |id: &str, name: &str| MenuItem::new(format!("main.{id}"), name).icon(id).big();
        let apps = [("browser", "Firefox"), ("editor", "Text Editor")]
            .map(|(icon, name)| MenuItem::new(format!("main.{icon}"), name).icon(icon));
        vec![
            MenuItem::stripe("Doma", "1.0"),
            MenuItem::submenu("main.apps", "Apps", apps)
                .icon("apps")
                .big(),
            MenuItem::line(),
            big("explorer", "Explorer"),
            big("settings", "Control Panel"),
            MenuItem::line(),
            big("lock", "Lock"),
        ]
    }
}

fn sheetless(id: &str, chosen: usize, page: View) -> View {
    tabs(id, chosen, ["General", "Earlier versions", "More"], page)
}

/// The picture of all controls, each in the state that the design's page shows it in.
fn states(app: &mut Harness<States>) -> Picture {
    let mut whole = app.picture();
    // One after the other, because there is only one pointer and one keyboard.
    let mut take = |app: &mut Harness<States>, place: (i32, i32, i32, i32)| {
        let picture = app.picture();
        let (left, top, width, height) = place;
        for y in top..(top + height)
            .min(picture.height as i32)
            .min(whole.height as i32)
        {
            for x in left..(left + width)
                .min(picture.width as i32)
                .min(whole.width as i32)
            {
                let from = picture.pixels[(y * picture.width as i32 + x) as usize];
                let to = (y * whole.width as i32 + x) as usize;
                whole.pixels[to] = from;
            }
        }
    };
    let of = |app: &Harness<States>, id: &str| {
        let place = app.node(id).bounds;
        let [x, y, width, height] =
            [place.x, place.y, place.width, place.height].map(|side| side.round() as i32);
        (x, y, width, height)
    };
    for id in ["tool.up", "tool.again", "bar.Edit"] {
        app.hover(id);
        let place = of(app, id);
        take(app, place);
    }
    for id in ["button.pressed", "button.default-pressed", "tool.search"] {
        app.hover(id);
        app.press_button(MouseButton::Left);
        let place = of(app, id);
        take(app, place);
        app.move_to(700.0, 730.0);
        app.release_button(MouseButton::Left);
    }
    for id in ["button.focus", "button.default-focus"] {
        while !app.node(id).focused {
            app.press("Tab");
        }
        let place = of(app, id);
        take(app, place);
    }
    app.click("bar.File");
    app.hover("file.sort");
    take(app, (0, 310, 29, 20));
    take(app, (0, 329, 345, 230));
    app.press("Esc");
    app.press("Esc");
    app.click("main");
    app.hover("main.apps");
    app.hover("main.editor");
    take(app, (350, 360, 370, 200));
    whole
}

/// Where each group of controls is, for what a failure says.
const PLACES: &[(&str, i32, i32, i32, i32)] = &[
    ("buttons", 0, 0, 720, 40),
    ("check boxes", 0, 40, 720, 30),
    ("fields", 0, 70, 720, 35),
    ("tabs", 0, 105, 720, 110),
    ("tools", 0, 215, 720, 32),
    ("address", 0, 247, 720, 32),
    ("status", 0, 279, 720, 22),
    ("menu bars", 0, 301, 720, 29),
    ("menu", 0, 330, 345, 230),
    // The large icons and the name on the stripe are smooth. How smooth is up to who draws them.
    ("edge of the main menu", 345, 360, 8, 200),
    ("main menu", 413, 360, 307, 200),
    ("balloon", 0, 560, 345, 72),
    ("message", 395, 560, 325, 150),
    ("group and facts", 0, 632, 345, 128),
];

#[test]
fn all_controls_look_as_in_the_design() {
    let start = serde_json::Value::Null;
    let mut app = Harness::with(APP, 1.0, start, Vec::new(), |_, _| States);
    let drawn = states(&mut app);
    if let Ok(folder) = std::env::var("DOMA_PICTURES") {
        write_png(&drawn, std::path::Path::new(&folder).join("states.png")).unwrap();
    }
    let design = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/design/states.png");
    let design = image::open(design).unwrap().into_rgb8();
    let mut differences = image::RgbImage::new(design.width(), design.height());
    let mut report = Vec::new();
    for &(name, left, top, width, height) in PLACES {
        let mut count = 0;
        let mut first = None;
        for y in top as u32..(top + height) as u32 {
            for x in left as u32..(left + width) as u32 {
                let is = drawn.pixels[(y * drawn.width + x) as usize];
                let wanted = design.get_pixel(x, y).0;
                let same = (0..3).all(|part| is[part].abs_diff(wanted[part]) <= 2);
                if !same {
                    count += 1;
                    first.get_or_insert((x, y));
                    differences.put_pixel(x, y, image::Rgb([255, 0, 0]));
                }
            }
        }
        if let Some(first) = first {
            report.push(format!("{name}: {count} pixels, the first at {first:?}"));
        }
    }
    if !report.is_empty() {
        let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("states");
        std::fs::create_dir_all(&folder).unwrap();
        write_png(&drawn, folder.join("drawn.png")).unwrap();
        differences.save(folder.join("differences.png")).unwrap();
        panic!(
            "not as in the design, see {}:\n{}",
            folder.display(),
            report.join("\n")
        );
    }
}
