//! A small complete app: a folder like the one in the approved design.
//!
//! `cargo run -p doma-toolkit --example folder` opens it, and `--example folder -- picture.png` draws it into a file
//! without a compositor.

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "folder",
    name: "Folder",
};

/// Everything the window shows comes from here.
struct Folder {
    items: Vec<Item>,
    selection: Selection,
}

struct Item {
    name: &'static str,
    icon: &'static str,
    kept: bool,
    repository: &'static str,
    size: &'static str,
    changed: &'static str,
}

/// What slow work sends back.
enum Msg {
    Kept(usize),
}

impl Folder {
    fn new(_: Start, _: &mut Cx<Msg>) -> Folder {
        let item = |name, icon, kept, repository, size, changed| Item {
            name,
            icon,
            kept,
            repository,
            size,
            changed,
        };
        Folder {
            items: vec![
                item("Desktop", "folder", true, "", "4 items", "Today 13:20"),
                item("Documents", "folder", true, "", "31 items", "Yesterday"),
                item("Downloads", "folder", true, "", "12 items", "Today 09:41"),
                item("Music", "folder", true, "", "208 items", "2 December"),
                item("Pictures", "folder", true, "", "640 items", "Yesterday"),
                item(
                    "Projects",
                    "folder",
                    true,
                    "In repo",
                    "9 items",
                    "Today 13:52",
                ),
                item("Videos", "folder", true, "", "17 items", "9 December"),
                item(
                    "studio-notes.txt",
                    "text",
                    true,
                    "In repo",
                    "3 KB",
                    "Today 11:06",
                ),
                item(
                    "recovery-codes.txt",
                    "key",
                    true,
                    "Encrypted",
                    "1 KB",
                    "4 November",
                ),
                item("Builds", "folder", false, "", "5 items", "Today 10:15"),
                item("Renders", "folder", false, "", "88 items", "Today 12:30"),
                item("Scratch", "folder", false, "", "7 items", "Today 13:58"),
                item("shopping.txt", "text", false, "", "1 KB", "Yesterday"),
            ],
            selection: Selection::one(11),
        }
    }

    fn selected(&self) -> Option<&Item> {
        self.items.get(self.selection.single()?)
    }

    fn row(&self, item: &Item, sizes: &Columns) -> View {
        let words = if item.kept { "Kept" } else { "Temporary" };
        let peg = if item.kept {
            Part::PegKept
        } else {
            Part::PegTemporary
        };
        row([
            row([
                icon_as(Icon {
                    name: item.icon.into(),
                    size: 16.0,
                    temporary: !item.kept,
                    dims: false,
                }),
                text(item.name).cut_middle().grow(),
            ])
            .gap(6.0)
            .paddings(0.0, 8.0, 0.0, 7.0)
            .grow(),
            row([View::new().surface(peg).size(9.0, 9.0).rigid(), text(words)])
                .gap(6.0)
                .paddings(0.0, 8.0, 0.0, 8.0)
                .width(sizes.kept),
            text(item.repository)
                .paddings(0.0, 8.0, 0.0, 8.0)
                .width(sizes.repository),
            text(item.size)
                .soft()
                .text_right()
                .paddings(0.0, 8.0, 0.0, 8.0)
                .width(sizes.size),
            text(item.changed)
                .soft()
                .paddings(0.0, 8.0, 0.0, 8.0)
                .width(sizes.changed),
        ])
        .id(format!("folder.item.{}", item.name))
        .role(if item.icon == "folder" {
            Role::Folder
        } else {
            Role::File
        })
        .name(item.name)
        .value(if item.kept { "persistent" } else { "temporary" })
        .with_menu()
    }
}

struct Columns {
    kept: f32,
    repository: f32,
    size: f32,
    changed: f32,
}

impl App for Folder {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("~", "Home", 630.0, 386.0)]
    }

    fn view(&self, _window: &str, cx: &ViewCx) -> View {
        let files = &cx.look().size.files;
        let sizes = Columns {
            kept: files.kept,
            repository: files.repository,
            size: files.size,
            changed: files.changed,
        };
        let none = self.selected().is_none();
        let menus = menu_bar([
            Menu::new(
                "folder.menu.file",
                "File",
                [
                    MenuItem::new("folder.new", "New folder").keys("Alt+N"),
                    MenuItem::new("folder.open", "Open")
                        .keys("Alt+O")
                        .disabled(none),
                    MenuItem::line(),
                    MenuItem::new("folder.close", "Close").keys("Alt+W"),
                ],
            ),
            Menu::new(
                "folder.menu.edit",
                "Edit",
                [MenuItem::new("folder.copy", "Copy")
                    .keys("Alt+C")
                    .disabled(none)],
            ),
            Menu::new(
                "folder.menu.view",
                "View",
                [
                    MenuItem::new("folder.view.list", "List").checked(true),
                    MenuItem::new("folder.view.icons", "Icons").checked(false),
                ],
            ),
            Menu::new(
                "folder.menu.window",
                "Window",
                [MenuItem::new("folder.zoom", "Zoom")],
            ),
        ]);
        let cell = |name: &str| text(name).paddings(0.0, 8.0, 0.0, 8.0);
        let list = List::new("folder.list", self.items.len())
            .name("Home")
            .selection(&self.selection)
            .many()
            .grip()
            .header(header([
                cell("Name").grow(),
                cell("After reboot").width(sizes.kept),
                cell("Repository").width(sizes.repository),
                cell("Size").text_right().width(sizes.size),
                cell("Changed").width(sizes.changed),
            ]))
            .show(cx, |at| self.row(&self.items[at], &sizes))
            .surface(Part::Kept);
        let status = match self.selected() {
            Some(item) if item.kept => format!("{}: Kept", item.name),
            Some(item) => format!("{}: Temporary, gone after the next reboot", item.name),
            None => String::new(),
        };
        let value = match self.selected() {
            Some(item) if item.kept => "persistent",
            Some(_) => "temporary",
            None => "",
        };
        column([
            menus,
            list,
            status_bar([
                label("folder.persistence", status).value(value),
                spacer(),
                text(format!("{} items", self.items.len())),
            ]),
        ])
    }

    fn menu(&self, _window: &str, id: &str) -> Vec<MenuItem> {
        let Some(item) = id
            .strip_prefix("folder.item.")
            .and_then(|name| self.items.iter().find(|item| item.name == name))
        else {
            return Vec::new();
        };
        vec![
            MenuItem::new("folder.open", "Open").keys("Alt+O"),
            MenuItem::new("folder.terminal", "Open in Terminal"),
            MenuItem::line(),
            if item.kept {
                MenuItem::new("folder.stop-keeping", "Stop keeping")
            } else {
                MenuItem::new("folder.keep", "Keep after reboot")
            },
            MenuItem::new("folder.include", "Include in repo"),
            MenuItem::new("folder.encrypted", "Encrypted"),
            MenuItem::new("folder.earlier", "Earlier versions…").disabled(true),
            MenuItem::line(),
            MenuItem::new("folder.rename", "Rename…").keys("Alt+R"),
            MenuItem::new("folder.duplicate", "Duplicate").keys("Alt+D"),
            MenuItem::new("folder.trash", "Move to Trash").keys("Alt+T"),
        ]
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            ("folder.list", What::Select(selection)) => self.selection = selection,
            ("folder.keep", What::Activate) => {
                if let Some(at) = self.selection.single() {
                    // Copying takes a while, so it runs beside the interface.
                    cx.work(move || Msg::Kept(at));
                }
            }
            ("folder.stop-keeping", What::Activate) => {
                if let Some(at) = self.selection.single() {
                    self.items[at].kept = false;
                }
            }
            ("folder.close", What::Activate) | ("", What::Close) => cx.quit(),
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) {
        match message {
            Msg::Kept(at) => self.items[at].kept = true,
        }
    }

    fn row_of(&self, _window: &str, _list: &str, name: &str) -> Option<usize> {
        self.items.iter().position(|item| item.name == name)
    }
}

fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    if let Some(path) = args.next().filter(|path| path.ends_with(".png")) {
        let mut app = Harness::new(APP, Folder::new);
        if args.next().is_some() {
            app.right_click("folder.item.Scratch");
            app.hover("folder.keep");
        }
        return match app.save_picture(path) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(problem) => {
                eprintln!("{problem}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    std::process::ExitCode::SUCCESS
}
