//! The windows of the design made with the toolkit, to compare them with the pictures in `design/`.
//!
//! ```sh
//! cargo run -p doma-toolkit --example office -- pictures 1.0     # as PNG files in a folder
//! ```

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "office",
    name: "Office",
};

const NAMES: &[(&str, &str, bool)] = &[
    ("Builds", "folder", true),
    ("Desktop", "desktop", false),
    ("Documents", "documents", false),
    ("Downloads", "downloads", false),
    ("Music", "music", false),
    ("Pictures", "pictures", false),
    ("Projects", "projects", false),
    ("Renders", "folder", true),
    ("Scratch", "folder", true),
    ("Videos", "videos", false),
    ("recovery-codes.txt", "key-file", false),
    ("shopping.txt", "text", true),
    ("studio-notes.txt", "text", false),
];

struct Office;

const WINDOWS: &[(&str, f32, f32)] = &[
    ("icons", 744.0, 391.0),
    ("details", 804.0, 433.0),
    ("properties", 404.0, 417.0),
    ("message", 402.0, 125.0),
    ("wizard", 495.0, 333.0),
    ("signin", 396.0, 252.0),
    ("balloon", 322.0, 64.0),
    ("controls", 460.0, 330.0),
];

fn menus() -> [Menu; 5] {
    let menu = |id: &str, name: &str| Menu::new(format!("office.menu.{id}"), name, []);
    [
        Menu::new(
            "office.menu.file",
            "File",
            [
                MenuItem::new("office.open", "Open").bold(),
                MenuItem::new("office.window", "Open in new window"),
                MenuItem::line(),
                MenuItem::new("office.keep", "Keep after restart").checked(true),
                MenuItem::new("office.include", "Include in repository").checked(false),
                MenuItem::new("office.encrypted", "Encrypted")
                    .checked(false)
                    .disabled(true),
                MenuItem::line(),
                MenuItem::submenu(
                    "office.sort",
                    "Sort by",
                    [
                        MenuItem::new("office.sort.name", "Name").chosen(true),
                        MenuItem::new("office.sort.size", "Size").chosen(false),
                    ],
                ),
                MenuItem::new("office.rename", "Rename").keys("F2"),
                MenuItem::new("office.close", "Close").keys("Alt+W"),
            ],
        ),
        menu("edit", "Edit"),
        menu("view", "View"),
        menu("tools", "Tools"),
        Menu::help("office"),
    ]
}

impl Office {
    fn bars(&self, tree: bool) -> [View; 3] {
        [
            menu_bar_with_logo(menus()),
            tool_bar([
                tool("office.back", "back").words("Back").with_drop(),
                tool("office.forward", "forward")
                    .tip("Forward")
                    .disabled(true),
                tool("office.up", "up").tip("Up"),
                tool_line(),
                tool("office.search", "search").words("Search"),
                tool("office.folders", "folders").words("Folders").on(tree),
                tool_line(),
                tool("office.copy-to", "copy").tip("Copy to"),
                tool("office.move-to", "move").tip("Move to"),
                tool("office.delete", "delete").tip("Move to Trash"),
                tool("office.undo", "undo").tip("Undo").disabled(true),
                tool_line(),
                tool("office.views", "views").tip("Views").only_drop(),
            ]),
            address_bar("office.address", "home", "/home/ana"),
        ]
    }

    fn status(&self) -> View {
        status_bar([
            label("office.status", "13 items (4 temporary)"),
            label("office.free", "1.2 TB free").width(104.0),
            row([icon("computer", 16.0), text("This computer")])
                .gap(4.0)
                .width(136.0),
        ])
    }

    fn icons(&self, cx: &ViewCx) -> View {
        let pane = side_pane(
            "office.pane",
            "home",
            "Home",
            [
                text("Scratch").strong(),
                text("Folder, 7 items"),
                text("Changed today 13:58"),
                gap(16.0),
                row([
                    icon("badge-clock", 16.0),
                    paragraph("Temporary. It will be erased at the next restart.").grow(),
                ])
                .align(Align::Start),
                link("office.pane.keep", "Keep after restart").margins(7.0, 0.0, 0.0, 0.0),
            ],
            [
                link("office.also.downloads", "Downloads"),
                link("office.also.projects", "Projects"),
                link("office.also.trash", "Trash"),
            ],
        );
        let items = Icons::new("office.items", NAMES.len())
            .selection(&Selection::one(8))
            .show(cx, |at| {
                let (name, icon, temporary) = NAMES[at];
                icon_cell(icon, name, temporary, cx).id(format!("office.item.{name}"))
            })
            .bar_when_needed();
        let inside = row([pane, items.grow()])
            .align(Align::Stretch)
            .surface(Part::Sunk)
            .grow();
        let [menus, tools, address] = self.bars(false);
        column([menus, tools, address, inside, self.status()])
    }

    fn details(&self, cx: &ViewCx) -> View {
        let (rows, branches) = tree_rows(
            ["Doma"],
            |node| match *node {
                "Doma" => Some(vec!["Home", "Trash"]),
                "Home" => Some(vec!["Builds", "Desktop", "Projects", "Scratch"]),
                "Projects" => Some(vec!["film", "site"]),
                "Scratch" | "film" => Some(vec!["old"]),
                _ => None,
            },
            |node| matches!(*node, "Doma" | "Home" | "Projects"),
        );
        let tree = List::new("office.tree", rows.len())
            .selection(&Selection::one(4))
            .tree(&branches)
            .show(cx, |at| {
                let icon = match rows[at] {
                    "Doma" => "computer",
                    "Home" => "home",
                    "Trash" => "trash",
                    _ => "folder",
                };
                named(icon, rows[at], rows[at] == "Scratch").id(format!("office.tree.{}", rows[at]))
            })
            .bar_when_needed();
        let columns = Columns::new([
            Column::new("name", "Name", 176.0),
            Column::new("size", "Size", 64.0).right(),
            Column::new("type", "Type", 66.0),
            Column::new("changed", "Changed", 100.0),
            Column::new("after", "After restart", 88.0),
            Column::new("repository", "Repository", 80.0),
        ])
        .sorted_by("name");
        let list = List::new("office.list", NAMES.len())
            .columns(&columns)
            .selection(&Selection::one(6))
            .show(cx, |at| {
                let (name, icon, temporary) = NAMES[at];
                let after = if temporary {
                    text("Erased")
                } else {
                    text("Kept").ink(Paint::InkOff)
                };
                columns
                    .row(
                        cx,
                        [
                            named(icon, name, temporary).encrypted(icon == "key-file"),
                            text(if at < 10 { "" } else { "1 KB" }),
                            text(if at < 10 { "Folder" } else { "Text" }),
                            text("Today 13:58"),
                            after,
                            text(""),
                        ],
                    )
                    .id(format!("office.item.{name}"))
            })
            .bar_when_needed();
        let inside = row([
            folder_pane("office.folders", "Folders", tree),
            splitter("office.split", 176.0, 100.0..=400.0),
            list.grow(),
        ])
        .align(Align::Stretch)
        .surface(Part::Sunk)
        .grow();
        let [menus, tools, address] = self.bars(true);
        column([menus, tools, address, inside, self.status()])
    }

    fn properties(&self) -> View {
        let ask = |id: &str, words: &str, more: &str| {
            column([
                check_box(format!("office.{id}"), words, false),
                note(more).margins(0.0, 0.0, 0.0, 19.0),
            ])
        };
        let page = column([
            row([
                icon_as(Icon {
                    name: "folder".into(),
                    size: 32.0,
                    temporary: true,
                    dims: false,
                }),
                text_field("office.name", "Scratch").name("Name").grow(),
            ])
            .gap(14.0)
            .margins(0.0, 0.0, 11.0, 0.0),
            separator(),
            facts([
                ("Type:", "Folder"),
                ("Location:", "/home/ana"),
                ("Size:", "401 MB (420,478,976 bytes)"),
                ("Contains:", "126 files, 1 folder"),
            ])
            .margins(9.0, 0.0, 8.0, 0.0),
            separator(),
            facts([("Changed:", "Today 13:58")]).margins(9.0, 0.0, 8.0, 0.0),
            separator(),
            row([
                text("Attributes:").width(76.0).rigid(),
                column([
                    ask(
                        "keep",
                        "Keep after restart",
                        "Without this, it is erased when the computer restarts.",
                    ),
                    ask(
                        "include",
                        "Include in repository",
                        "Your commits have it, your other computers get it, and it is always kept.",
                    ),
                    ask(
                        "encrypt",
                        "Encrypt contents",
                        "Only your own computers can read it.",
                    ),
                ])
                .gap(8.0)
                .grow(),
            ])
            .align(Align::Start)
            .margins(9.0, 0.0, 0.0, 0.0),
        ]);
        sheet(
            "office.sheet",
            0,
            ["General", "Earlier versions"],
            page,
            sheet_buttons("office.sheet", false),
        )
    }

    fn controls(&self) -> View {
        column([
            group(
                "office.screen",
                "1: Studio 27",
                [form([
                    line(
                        "Resolution",
                        row([
                            drop_down("office.resolution", Some(0), ["2560 × 1440"]).width(130.0),
                            text("at"),
                            drop_down("office.rate", Some(0), ["144 Hz"]).width(84.0),
                        ])
                        .gap(8.0),
                    ),
                    line(
                        "Scale",
                        drop_down("office.scale", Some(0), ["100%"]).width(130.0),
                    ),
                ])],
            ),
            group(
                "office.light",
                "Night light",
                [radios_across(
                    "office.night",
                    "Night light",
                    ["Off", "Warm", "Warmer"]
                        .map(|name| radio(format!("office.night.{name}"), name, name == "Warm")),
                )],
            ),
            slider("office.volume", "Volume", 40.0, 0.0..=100.0),
            progress("office.progress", "Copying", 0.6),
            row([
                button("office.change", "Change…"),
                button("office.off", "Apply").disabled(true),
                button("office.go", "Go to this version").on_return(),
                icon_button("office.with", "folder", "Browse"),
            ])
            .gap(6.0),
            check_box("office.check", "Something that can't be changed", true).disabled(true),
        ])
        .gap(12.0)
        .padding(12.0)
    }
}

impl App for Office {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        let window = |(key, width, height): &(&str, f32, f32)| {
            WindowSpec::new(*key, "Office", *width, *height)
        };
        WINDOWS.iter().map(window).collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            "icons" => self.icons(cx),
            "details" => self.details(cx),
            "properties" => self.properties(),
            "message" => alert(
                "office.restart",
                "warning",
                "The new kernel starts after a restart.",
                "Builds, Renders, Scratch and shopping.txt are temporary and will be erased.",
                [
                    button("office.restart.now", "Restart now"),
                    button("office.restart.show", "Show in Explorer"),
                    button("office.restart.later", "Later")
                        .on_return()
                        .on_escape()
                        .first_focus(),
                ],
            ),
            "wizard" => wizard(
                banner(
                    "disk",
                    "Where Doma goes",
                    "Everything on this disk is erased.",
                ),
                column([
                    text("Disk:"),
                    drop_down("office.disk", Some(0), ["Samsung 990 PRO, 2 TB"]),
                ])
                .gap(4.0),
                wizard_buttons("office.wizard", false, "Next >", true),
            ),
            "signin" => column([
                tall_banner("Doma", "Version 1.0"),
                form([
                    line("Name", text_field("office.user", "Ana").grow()),
                    line(
                        "Password",
                        password_field("office.password", "workshop").grow(),
                    ),
                    line("Computer", text("desktop")),
                ])
                .gap(0.0)
                .line_gap(8.0)
                .margins(16.0, 16.0, 0.0, 16.0),
            ]),
            "balloon" => balloon(
                "office.balloon",
                "info",
                "2 changes are not committed",
                "Click here to look at them, then commit and push.",
            )
            .tail_at(116.0),
            _ => self.controls(),
        }
    }

    fn event(&mut self, _: Event, _: &mut Cx<()>) {}

    /// The main menu, for the arrow beside "Back".
    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        let big = |id: &str, name: &str, icon: &str| {
            MenuItem::new(format!("office.menu.{id}"), name)
                .icon(icon)
                .big()
        };
        let apps = [
            ("Firefox", "browser"),
            ("Terminal", "terminal"),
            ("Text Editor", "editor"),
        ]
        .map(|(name, icon)| MenuItem::new(format!("office.app.{icon}"), name).icon(icon));
        vec![
            MenuItem::stripe("Doma", "1.0"),
            MenuItem::submenu("office.apps", "Apps", apps)
                .icon("apps")
                .big(),
            MenuItem::line(),
            big("explorer", "Explorer", "explorer"),
            big("software", "Software", "software"),
            big("settings", "Settings", "settings"),
            MenuItem::line(),
            big("lock", "Lock", "lock"),
            big("shutdown", "Shut down…", "shutdown"),
        ]
    }
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().unwrap_or_else(|| "pictures".into()));
    let scale = args.next().and_then(|scale| scale.parse().ok());
    std::fs::create_dir_all(&folder)?;
    let start = serde_json::Value::Null;
    let mut app = Harness::with(APP, scale.unwrap_or(1.0), start, Vec::new(), |_, _| Office);
    for (window, _, _) in WINDOWS {
        app.activate_window(window);
        write_png(
            &app.picture_of(window),
            folder.join(format!("{window}.png")),
        )?;
    }
    app.activate_window("icons");
    app.click("office.menu.file");
    app.hover("office.sort");
    app.save_picture(folder.join("menu.png"))?;
    app.press("Esc");
    app.press("Esc");
    app.click("office.views");
    app.hover("office.apps");
    app.save_picture(folder.join("main-menu.png"))
}
