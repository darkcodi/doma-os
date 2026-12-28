//! The classic two toolbars. Controls for taking the next picture stay beside the last one.
use super::*;
use canvas::Board;

pub const TOOLS: [(Tool, &str, &str, &str); 5] = [
    (Tool::Arrow, "arrow", "Arrow", "arrow-up"),
    (Tool::Text, "text", "Text", "paint-text"),
    (Tool::Pen, "pen", "Pen", "paint-pencil"),
    (Tool::Box, "box", "Box", "paint-box"),
    (Tool::Erase, "erase", "Erase", "paint-eraser"),
];

#[derive(Debug, PartialEq)]
struct Swatch(Color, bool);
impl Control for Swatch {
    fn draw(&self, c: &mut DrawCx) {
        c.fill(c.rect().inset(c.px(2.)), self.0);
        if self.1 {
            c.dotted(c.rect().inset(c.px(1.)), c.color(Paint::Ink));
        }
    }
    fn input(&self, i: &Input, c: &mut InputCx) -> bool {
        click(i, c, |c| c.tell(What::Activate))
    }
    fn interactive(&self) -> bool {
        true
    }
    fn focusable(&self) -> bool {
        true
    }
}

impl Snips {
    pub fn specs(&self) -> Vec<WindowSpec> {
        if self.waiting || self.closed {
            return vec![];
        }
        if let Some(f) = &self.frozen {
            return f
                .monitors
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let name = format!("snipping.area.{i}");
                    let bar = Bar {
                        name: name.clone(),
                        display: Some(m.name.clone()),
                        sides: [true; 4],
                        keeps_free: -1.,
                        // Any display can disappear mid-drag. Esc and Enter must still reach a surviving overlay.
                        keyboard: BarKeyboard::Exclusive,
                        layer: Layer::Overlay,
                        ..Bar::default()
                    };
                    WindowSpec::bar(name, bar, Extent::Fixed(0., 0.))
                })
                .collect();
        }
        let mut windows = vec![
            WindowSpec::new(MAIN, APP.name, 694., 385.)
                .icon("cut")
                .min_size(570., 206.),
        ];
        if let Some(ask) = &self.ask {
            windows.push(match ask {
                Ask::Windows(..) => WindowSpec::dialog(DIALOG, "Capture a window", MAIN, 380.),
                Ask::Color(d) => d.window(DIALOG.into(), MAIN),
                Ask::Text(..) => WindowSpec::dialog(DIALOG, "Text", MAIN, 364.),
                _ => WindowSpec::alert(DIALOG, APP.name, MAIN),
            });
        }
        windows
    }
    fn dialog(&self, ask: &Ask, c: &ViewCx) -> View {
        let cancel = || button("cancel", "Cancel").on_escape();
        let ok = || button("ok", "OK").on_return();
        match ask {
            Ask::Color(Dialog::Color { mixed, code, .. }) => {
                doma_paint::dialogs::color_picker(mixed, code, self.color.to_array(), c)
            }
            Ask::Windows(windows, i) => {
                let names = windows
                    .iter()
                    .map(|s| format!("{}  ({})", s.name, s.detail));
                column([
                    text("Window"),
                    drop_down("which", Some(*i), names)
                        .name("Window")
                        .first_focus(),
                    buttons([button("ok", "Capture").on_return(), cancel()]),
                ])
                .gap(8.)
                .padding(12.)
            }
            Ask::Text(_, _, words) => {
                let fits = words.chars().count() <= 120;
                column([
                    text("Text"),
                    text_field("words", words.as_str())
                        .name("Text")
                        .first_focus()
                        .invalid(!fits),
                    buttons([ok().enabled(fits && !words.trim().is_empty()), cancel()]),
                ])
                .gap(8.)
                .padding(12.)
            }
            Ask::Problem(why) => alert("problem", "warning", why.as_str(), "", [ok().on_escape()]),
            _ => alert(
                "help",
                "cut",
                "Choose Area, Window or Full screen, then click New.",
                "Drag to select an area. Adjust the edges, then press Enter. Esc cancels. Click a label with Text to edit it. Erase removes a whole mark.",
                [ok().on_escape()],
            ),
        }
    }
    pub fn show(&self, window: &str, c: &ViewCx) -> View {
        if let Some(f) = &self.frozen {
            let i = window
                .rsplit('.')
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or_default();
            let Some(m) = f.monitors.get(i) else {
                return View::new();
            };
            let board = Board {
                picture: f.parts[i].clone(),
                marks: vec![],
                selection: Some((m.part, f.area)),
                actual: false,
            };
            return View::of("area", Kit::Image, board)
                .name("Select an area")
                .grow();
        }
        if window == DIALOG
            && let Some(ask) = &self.ask
        {
            return self.dialog(ask, c);
        }
        let have = self.doc.is_some();
        let undo = self.doc.as_ref().is_some_and(Document::can_undo);
        let menus = menu_bar_with_logo([
            Menu::new(
                "menu.file",
                "File",
                [
                    MenuItem::new("file.new", "New").keys("Ctrl+N"),
                    MenuItem::new("file.again", "Same area").enabled(self.last.is_some()),
                    MenuItem::new("file.save", "Save…")
                        .keys("Ctrl+S")
                        .enabled(have),
                    MenuItem::line(),
                    MenuItem::new("close", "Close").keys("Alt+W"),
                ],
            ),
            Menu::new(
                "menu.edit",
                "Edit",
                [
                    MenuItem::new("edit.undo", "Undo")
                        .keys("Ctrl+Z")
                        .enabled(undo),
                    MenuItem::new("edit.copy", "Copy")
                        .keys("Ctrl+C")
                        .enabled(have),
                ],
            ),
            Menu::new(
                "menu.view",
                "View",
                [
                    MenuItem::new("fit", "Fit to window").chosen(!self.actual),
                    MenuItem::new("actual", "Actual size").chosen(self.actual),
                ],
            ),
            Menu::new(
                "menu.tools",
                "Tools",
                TOOLS.map(|(t, id, name, _)| {
                    MenuItem::new(format!("tools.{id}"), name).chosen(t == self.tool)
                }),
            ),
            Menu::new(
                "menu.help",
                "Help",
                [MenuItem::new("help", "Using Snipping Tool").keys("F1")],
            ),
        ]);
        let capture = tool_bar([
            tool("new", "cut").words("New").with_drop(),
            gap(6.),
            drop_down("mode", Some(self.mode), ["Area", "Window", "Full screen"])
                .name("Capture")
                .width(96.),
            tool_line(),
            row([
                text("Delay"),
                drop_down(
                    "delay",
                    Some(self.delay),
                    ["No delay", "3 seconds", "5 seconds", "10 seconds"],
                )
                .name("Delay")
                .width(94.),
            ])
            .gap(6.),
            tool_line(),
            tool("save", "save").words("Save").enabled(have),
            tool("copy", "copy").words("Copy").enabled(have),
            tool_line(),
            tool("undo", "undo").words("Undo").enabled(undo),
        ]);
        let palette = row([16, 27, 17, 4, 10, 20, 7, 0, 14].map(|i| {
            let color = c.look().palette[i];
            let code = doma_paint::dialogs::code(color.to_array());
            View::of(
                format!("color.{i}"),
                Kit::ColorWell,
                Swatch(color, self.color == color),
            )
            .name(code.clone())
            .tooltip(code)
            .surface(Part::Sunk)
            .size(18., 18.)
            .rigid()
        }))
        .gap(1.);
        let tools = tool_bar(
            TOOLS
                .into_iter()
                .map(|(t, id, name, icon)| tool(id, icon).words(name).on(t == self.tool))
                .chain([
                    tool_line(),
                    row([text("Color"), palette])
                        .gap(6.)
                        .height(c.look().size.tool.height),
                    tool("more", "paint").words("More…"),
                ]),
        );
        let (canvas, size, zoom) = if let Some(doc) = &self.doc {
            let mut marks = doc.marks.clone();
            if let Some(mark) = &self.drawing {
                marks.push(Arc::new(mark.clone()));
            }
            let board = Board {
                picture: doc.picture.clone(),
                marks,
                selection: None,
                actual: self.actual,
            };
            let picture = View::of("picture", Kit::Image, board).name("Screenshot");
            let (w, h) = (doc.picture.width, doc.picture.height);
            let content = if self.actual {
                scroll_both(
                    "scroll",
                    picture
                        .size(w as f32 / c.scale(), h as f32 / c.scale())
                        .rigid(),
                )
                .bar_when_needed()
            } else {
                picture.grow()
            };
            let zoom = if self.actual { "100%" } else { "Fit" };
            (content, format!("{w} × {h} pixels"), zoom)
        } else {
            (
                row([text("Click New to take a picture.")])
                    .justify(Justify::Center)
                    .grow(),
                String::new(),
                "",
            )
        };
        let hint = if self.busy {
            "Please wait…"
        } else if !self.note.is_empty() {
            &self.note
        } else if !have {
            "Ready"
        } else {
            match self.tool {
                Tool::Arrow => "Drag to draw an arrow.",
                Tool::Text => "Click to add or edit text.",
                Tool::Pen => "Drag to draw.",
                Tool::Box => "Drag to draw a box.",
                Tool::Erase => "Click a mark to erase it.",
            }
        };
        let status = status_bar([
            label("status", hint),
            label("size", size).width(142.),
            text(zoom).width(66.),
        ]);
        column([
            menus,
            capture,
            tools,
            column([canvas]).padding(2.).surface(Part::Sunk).grow(),
            status,
        ])
        .disabled(self.busy)
    }
}
