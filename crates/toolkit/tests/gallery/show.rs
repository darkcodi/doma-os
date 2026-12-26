//! The windows of the gallery, shared by the example and the tests.

#[path = "forms.rs"]
mod forms;
#[path = "shelf.rs"]
mod shelf;
#[path = "writing.rs"]
mod writing;

use doma_toolkit::*;
use forms::Forms;
pub use forms::Msg;
use shelf::Shelf;
use writing::Writing;

pub const APP: AppInfo = AppInfo {
    id: "gallery",
    name: "Gallery",
};

pub struct Gallery {
    pub clicks: u32,
    pub selection: Selection,
    pub wrap: bool,
    pub place: (f32, f32),
    pub pulled: (f32, f32),
    pub version: usize,
    pub last: String,
    forms: Forms,
    writing: Writing,
    shelf: Shelf,
}

impl Gallery {
    pub fn new(_: Start, _: &mut Cx<Msg>) -> Gallery {
        Gallery {
            clicks: 0,
            selection: Selection::one(1),
            wrap: true,
            place: (16.0, 14.0),
            pulled: (0.0, 0.0),
            version: 1,
            last: String::new(),
            forms: Forms::in_window("forms"),
            writing: Writing::default(),
            shelf: Shelf::with(&serde_json::Value::Null),
        }
    }

    fn menus(&self) -> View {
        menu_bar([
            Menu::new(
                "gallery.menu.file",
                "File",
                [
                    MenuItem::new("gallery.new", "New").keys("Alt+N"),
                    MenuItem::new("gallery.open", "Open…").keys("Alt+O"),
                    MenuItem::submenu(
                        "gallery.recent",
                        "Open again",
                        [
                            MenuItem::new("gallery.recent.1", "script.txt"),
                            MenuItem::new("gallery.recent.2", "studio-notes.txt"),
                        ],
                    ),
                    MenuItem::line(),
                    MenuItem::new("gallery.close", "Close").keys("Alt+W"),
                ],
            ),
            Menu::new(
                "gallery.menu.edit",
                "Edit",
                [
                    MenuItem::new("gallery.cut", "Cut")
                        .keys("Alt+X")
                        .disabled(true),
                    MenuItem::new("gallery.copy", "Copy").keys("Alt+C"),
                    MenuItem::line(),
                    MenuItem::new("gallery.wrap", "Wrap lines").checked(self.wrap),
                ],
            ),
            Menu::new(
                "gallery.menu.apps",
                "Apps",
                [
                    MenuItem::new("gallery.explorer", "Explorer").icon("explorer"),
                    MenuItem::new("gallery.settings", "Settings").icon("settings"),
                    MenuItem::new("gallery.software", "Software").icon("software"),
                ],
            ),
        ])
    }

    fn controls(&self, cx: &ViewCx) -> View {
        let words = |name: &str| text(name).soft().text_right();
        let buttons = row([
            button("gallery.plain", "Try"),
            button("gallery.default", "Install").on_return(),
            button("gallery.disabled", "Push").disabled(true),
            button("gallery.pressed", "Pressed").selected(true),
            button("gallery.compact", "Compact").compact(),
            icon_button("gallery.icon", "folder", "Open"),
        ])
        .gap(9.0);
        let labels = column([
            label("gallery.words", "Kept with Projects"),
            rich(
                "gallery.rich",
                RichText::new()
                    .strong("Bl")
                    .plain("ender ")
                    .soft("3D modelling, ")
                    .link("blender.org"),
            ),
            label(
                "gallery.long",
                "A long name that doesn't fit ends with an ellipsis, however long it is, and that is that.",
            ),
            label(
                "gallery.file",
                "a-very-long-file-name-with-the-important-part-last-2026-12-24.blend",
            )
            .cut_middle(),
            label("gallery.off", "Turned off").disabled(true),
        ]);
        let icons = row([
            "folder", "explorer", "settings", "software", "history", "trash",
        ]
        .map(|name| icon(name, 32.0)))
        .gap(8.0)
        .child(icon_as(Icon {
            name: "folder".into(),
            size: 32.0,
            temporary: true,
            dims: false,
        }))
        .children(["wifi", "bluetooth", "volume", "moon"].map(glyph));
        let keys = row([
            key_caps("Super+B", "+"),
            key_caps("Alt+O", ""),
            key_caps("Return", ""),
        ])
        .gap(14.0);
        let pull = stack([
            View::new().surface(Part::DeskPlan),
            row([text("Pull me")])
                .id("gallery.pull")
                .role(Kit::Group)
                .name("Pull me")
                .draggable()
                .surface(Part::Badge)
                .padding(4.0)
                .at(self.place.0 + self.pulled.0, self.place.1 + self.pulled.1),
        ])
        .height(60.0);
        let area = row([
            icon("viewer", 16.0),
            text("Clickable"),
            spacer(),
            text(self.last.as_str()).soft(),
        ])
        .gap(6.0)
        .padding(3.0)
        .id("gallery.area")
        .role(Kit::Button)
        .name("Clickable")
        .clickable()
        .with_scroll()
        .surface(Part::DeskbarApp);
        let forms = grid(
            [
                Track::Is(Len::Px(cx.look().size.settings.label)),
                Track::Share(1.0, Len::Px(0.0)),
            ],
            [
                words("Buttons"),
                buttons,
                words("Words").align_self(Align::Start),
                labels,
                words("Icons"),
                icons,
                words("Keys"),
                keys,
                words("Any box"),
                area,
                words("Free places"),
                pull,
            ],
        )
        .gap(10.0)
        .line_gap(10.0);
        let list = List::new("gallery.list", 200)
            .name("Rows")
            .selection(&self.selection)
            .many()
            .header(header([
                text("Name").paddings(0.0, 8.0, 0.0, 8.0).grow(),
                text("Size")
                    .text_right()
                    .paddings(0.0, 8.0, 0.0, 8.0)
                    .width(90.0),
            ]))
            .show(cx, |at| {
                row([
                    row([
                        icon(if at % 3 == 0 { "folder" } else { "text" }, 16.0),
                        text(format!("Item {at}")).grow(),
                    ])
                    .gap(6.0)
                    .paddings(0.0, 8.0, 0.0, 7.0)
                    .grow(),
                    text(format!("{} KB", at * 7 % 100))
                        .soft()
                        .text(Type::Number)
                        .text_right()
                        .paddings(0.0, 8.0, 0.0, 8.0)
                        .width(90.0),
                ])
                .id(format!("gallery.item.{at}"))
                .role(if at % 3 == 0 {
                    Role::Folder
                } else {
                    Role::File
                })
                .name(format!("Item {at}"))
                .with_menu()
            })
            .surface(Part::Sunk);
        let prose = scroll(
            "gallery.prose",
            paragraph(
                "A robot no taller than a teapot stands under the desk lamp. It lifts one foot, thinks, and puts it \
                 down again.\n\nThe lamp leans closer.\n\nIt tries once more. One step. Two. On the third it reaches \
                 the edge of the paper and looks over. Below is the harbor, very far away, and all its lights are on.",
            )
            .padding(8.0),
        )
        .surface(Part::Sunk);
        column([
            self.menus(),
            column([
                forms,
                separator(),
                row([list, prose])
                    .gap(12.0)
                    .align(Align::Stretch)
                    .min_height(0.0)
                    .grow(),
            ])
            .gap(12.0)
            .padding(12.0)
            .grow(),
            status_bar([
                label("gallery.clicks", format!("{} clicks", self.clicks)),
                spacer(),
                text("Every control there is"),
            ]),
        ])
    }

    /// The same window as in `design/`, to be laid beside it.
    fn history(&self, cx: &ViewCx) -> View {
        const VERSIONS: [(&str, &str, &str, &str); 6] = [
            ("Today", "Warmer evenings", "desktop", "current"),
            ("Monday", "Firefox and printing", "desktop", "right away"),
            ("Monday", "System update", "thinkpad", "restart"),
            ("12 Dec", "Plain blue wallpaper", "desktop", "restart"),
            ("30 Nov", "Terminal shortcut", "desktop", "restart"),
            ("30 Nov", "Start fresh", "desktop", "restart"),
        ];
        let sizes = &cx.look().size.history;
        let cell = |view: View| view.paddings(0.0, 8.0, 0.0, 8.0);
        let list = List::new("history.versions", VERSIONS.len())
            .name("Versions")
            .selection(&Selection::one(self.version))
            .row_height(sizes.row)
            .show(cx, |at| {
                let (day, message, computer, effect) = VERSIONS[at];
                let last = VERSIONS.len() - 1;
                let line = |top: f32, height: f32| {
                    View::new()
                        .surface(Part::VersionLine)
                        .size(1.0, height)
                        .at(sizes.line_left, top)
                };
                let middle = (sizes.row / 2.0).floor();
                let (part, size) = if at == 0 {
                    (Part::VersionHere, sizes.version_here)
                } else {
                    (Part::VersionPushed, sizes.version)
                };
                let corner = ((sizes.row - size) / 2.0).floor();
                let rail = View::new()
                    .size(sizes.line_width, sizes.row)
                    .child(match at {
                        0 => line(middle, sizes.row - middle),
                        _ if at == last => line(0.0, middle + 1.0),
                        _ => line(0.0, sizes.row),
                    })
                    .child(
                        View::new()
                            .surface(part)
                            .size(size, size)
                            .at(sizes.line_left + 0.0 - (size / 2.0).floor(), corner),
                    );
                let effect = cell(text(effect).text_right()).width(sizes.effect);
                row([
                    rail,
                    cell(text(day).soft()).width(sizes.day),
                    cell(text(message)).grow(),
                    cell(text(computer).soft()).width(sizes.computer),
                    if at == 0 { effect } else { effect.soft() },
                ])
                .id(format!("history.version.{at}"))
                .name(message)
            })
            .surface(Part::Sunk)
            .margins(0.0, 11.0, 0.0, 11.0)
            .height(sizes.row * VERSIONS.len() as f32 + 2.0)
            .rigid()
            .share(0.0);
        column([
            row([
                button("history.back", "Back"),
                button("history.forward", "Forward").disabled(true),
                spacer(),
                text("Earlier versions stay on the disk for 7 days").soft(),
            ])
            .gap(8.0)
            .paddings(9.0, 10.0, 9.0, 10.0),
            list,
            column([
                row([
                    text("Firefox and printing").text(Type::Lead),
                    text("Monday 18:40, from desktop").soft(),
                ])
                .gap(8.0)
                .align(Align::Baseline),
                text("Printing turned on"),
                text("Firefox installed on desktop and thinkpad").margins(-3.0, 0.0, 0.0, 0.0),
                paragraph(
                    "Going there changes the wallpaper to default.jpg, turns night light off and removes Blender and \
                     its shortcut.",
                )
                .margins(6.0, 0.0, 0.0, 0.0),
                spacer(),
                row([
                    button("history.show-diff", "Show diff"),
                    button("history.go", "Go to this version").on_return(),
                ])
                .gap(9.0)
                .justify(Justify::End),
            ])
            .gap(3.0)
            .paddings(12.0, 12.0, 11.0, 12.0)
            .grow(),
        ])
    }
}

impl App for Gallery {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let size = Look::built_in().size.open.history;
        let mut windows = self.writing.windows();
        windows.extend(self.forms.windows());
        windows.extend([
            WindowSpec::new("shelf", "Lists, icons and a tree", 640.0, 700.0),
            WindowSpec::framed("history", "History", size),
            WindowSpec::new("controls", "Gallery", 660.0, 560.0),
        ]);
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            "history" => self.history(cx),
            "controls" => self.controls(cx),
            "fields" | "diff" | "log" => self.writing.view(window, cx),
            "shelf" => self.shelf.show(cx),
            _ => self.forms.view(window, cx),
        }
    }

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        vec![
            MenuItem::heading("An item"),
            MenuItem::new("gallery.open", "Open").keys("Alt+O"),
            MenuItem::new("gallery.copy", "Copy").keys("Alt+C"),
        ]
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if ["fields", "diff", "log"].contains(&event.window.as_str()) {
            self.writing.hear(event);
            return;
        }
        if event.window == "shelf" && self.shelf.told(&event, cx) {
            return;
        }
        if !["history", "controls"].contains(&event.window.as_str()) {
            Forms::event(&mut self.forms, &event, cx);
            // Only the tests of the forms read this.
            self.forms.heard.clear();
            return;
        }
        self.last = format!("{:?}", event.what).chars().take(24).collect();
        match (event.id.as_str(), event.what) {
            ("gallery.list", What::Select(selection)) => self.selection = selection,
            ("gallery.wrap", What::Activate) => self.wrap = !self.wrap,
            ("gallery.pull", What::Drag { phase, dx, dy }) => match phase {
                Phase::Start => {}
                Phase::Move => self.pulled = (dx, dy),
                Phase::End => {
                    self.place = (self.place.0 + dx, self.place.1 + dy);
                    self.pulled = (0.0, 0.0);
                }
                Phase::Cancel => self.pulled = (0.0, 0.0),
            },
            ("history.versions", What::Select(selection)) => {
                self.version = selection.single().unwrap_or(self.version);
            }
            ("", What::Close) => cx.quit(),
            (id, What::Activate) if !id.is_empty() => self.clicks += 1,
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        self.forms.message(message, cx);
    }
}
