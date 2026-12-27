//! Lists, trees and icon views beside the design, pixel by pixel.
//!
//! The pictures in `design/` beside this file show what is in the window of Explorer, without its bars and its side pane. They
//! come from the design that the owner approved.

use std::{path::Path, time::Duration};

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "lists",
    name: "Lists",
};

struct File {
    name: &'static str,
    icon: &'static str,
    size: &'static str,
    kind: &'static str,
    changed: &'static str,
    kept: bool,
    repository: &'static str,
}

const fn file(
    name: &'static str,
    icon: &'static str,
    size: &'static str,
    kind: &'static str,
    changed: &'static str,
    kept: bool,
    repository: &'static str,
) -> File {
    File {
        name,
        icon,
        size,
        kind,
        changed,
        kept,
        repository,
    }
}

const FILES: [File; 13] = [
    file("Builds", "folder", "", "Folder", "Today 10:15", false, ""),
    file("Desktop", "desktop", "", "Folder", "Today 13:20", true, ""),
    file(
        "Documents",
        "documents",
        "",
        "Folder",
        "Yesterday",
        true,
        "",
    ),
    file(
        "Downloads",
        "downloads",
        "",
        "Folder",
        "Today 09:41",
        true,
        "",
    ),
    file("Music", "music", "", "Folder", "2 December", true, ""),
    file("Pictures", "pictures", "", "Folder", "Yesterday", true, ""),
    file(
        "Projects",
        "projects",
        "",
        "Folder",
        "Today 13:52",
        true,
        "Included",
    ),
    file("Renders", "folder", "", "Folder", "Today 12:30", false, ""),
    file("Scratch", "folder", "", "Folder", "Today 13:58", false, ""),
    file("Videos", "videos", "", "Folder", "9 December", true, ""),
    file(
        "recovery-codes.txt",
        "key-file",
        "1 KB",
        "Key",
        "4 November",
        true,
        "Encrypted",
    ),
    file(
        "shopping.txt",
        "text",
        "1 KB",
        "Text",
        "Yesterday",
        false,
        "",
    ),
    file(
        "studio-notes.txt",
        "text",
        "3 KB",
        "Text",
        "Today 08:55",
        true,
        "Included",
    ),
];

/// Where each file is when the largest one comes first.
const BY_SIZE: [usize; 13] = [12, 10, 11, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9];

/// The windows: name, width, height.
const WINDOWS: &[(&str, f32, f32)] = &[
    ("details", 620.0, 337.0),
    ("idle", 620.0, 337.0),
    ("scrolled", 614.0, 177.0),
    ("naming", 614.0, 295.0),
    ("tree", 176.0, 318.0),
    ("icons", 554.0, 295.0),
    ("icons-idle", 554.0, 295.0),
    ("icon-naming", 554.0, 295.0),
    ("small", 554.0, 295.0),
    ("list", 554.0, 137.0),
];

struct Lists {
    selection: Vec<(&'static str, Selection)>,
    columns: Columns,
}

impl Lists {
    fn new() -> Lists {
        let named = |name: &str| FILES.iter().position(|file| file.name == name);
        let chosen = [
            ("details", "Projects"),
            ("idle", "Scratch"),
            ("scrolled", "shopping.txt"),
            ("naming", "Scratch"),
            ("icons", "Scratch"),
            ("icons-idle", "Scratch"),
            ("icon-naming", "Scratch"),
            ("small", "recovery-codes.txt"),
            ("list", "Music"),
        ];
        let columns = Columns::new([
            Column::new("name", "Name", 176.0),
            Column::new("size", "Size", 64.0).right(),
            Column::new("type", "Type", 66.0),
            Column::new("changed", "Changed", 100.0),
            Column::new("after", "After restart", 88.0),
            Column::new("repository", "Repository", 80.0),
        ]);
        Lists {
            columns,
            selection: chosen
                .map(|(window, name)| {
                    let at = named(name).expect("a file");
                    let at = match window {
                        "idle" => BY_SIZE.iter().position(|file| *file == at).unwrap(),
                        _ => at,
                    };
                    (window, Selection::one(at))
                })
                .into(),
        }
    }

    fn selection(&self, window: &str) -> &Selection {
        let own = self.selection.iter().find(|(name, _)| *name == window);
        &own.expect("a window with files").1
    }

    fn details(&self, window: &str, cx: &ViewCx) -> View {
        let columns = self.columns.clone();
        let columns = match window {
            "idle" => columns.sorted_backwards_by("size"),
            _ => columns.sorted_by("name"),
        };
        List::new("lists.items", FILES.len())
            .columns(&columns)
            .selection(self.selection(window))
            .many()
            .show(cx, |at| {
                let file = match window {
                    "idle" => &FILES[BY_SIZE[at]],
                    _ => &FILES[at],
                };
                let name = if window == "naming" && file.name == "Scratch" {
                    naming(file, cx)
                } else {
                    named(file.icon, file.name, !file.kept)
                        .encrypted(file.repository == "Encrypted")
                };
                let after = if file.kept {
                    text("Kept").ink(Paint::InkOff)
                } else {
                    text("Erased")
                };
                columns
                    .row(
                        cx,
                        [
                            name,
                            text(file.size),
                            text(file.kind),
                            text(file.changed),
                            after,
                            text(file.repository),
                        ],
                    )
                    .id(format!("lists.item.{}", file.name))
                    .name(file.name)
            })
            .surface(Part::Item)
            .bar_when_needed()
    }

    fn icons(&self, window: &str, cx: &ViewCx) -> View {
        let view = match window {
            "small" => IconView::Small,
            "list" => IconView::List,
            _ => IconView::Large,
        };
        Icons::new("lists.items", FILES.len())
            .view(view)
            .selection(self.selection(window))
            .many()
            .show(cx, |at| {
                let file = &FILES[at];
                let item = if view != IconView::Large {
                    named(file.icon, file.name, !file.kept)
                        .encrypted(file.repository == "Encrypted")
                } else if window == "icon-naming" && file.name == "Scratch" {
                    icon_cell_naming(file, cx)
                } else {
                    icon_cell(file.icon, file.name, !file.kept, cx)
                };
                item.id(format!("lists.item.{}", file.name)).name(file.name)
            })
            .bar_when_needed()
    }

    fn tree(&self, cx: &ViewCx) -> View {
        let (rows, branches) = tree_rows(
            ["Doma"],
            |node| match *node {
                "Doma" => Some(vec!["Home", "Trash"]),
                "Home" => {
                    let folders = FILES.iter().filter(|file| file.kind == "Folder");
                    Some(folders.map(|file| file.name).collect())
                }
                "Documents" | "Pictures" | "Projects" | "Scratch" => Some(vec!["more"]),
                _ => None,
            },
            |node| matches!(*node, "Doma" | "Home"),
        );
        List::new("lists.tree", rows.len())
            .tree(&branches)
            .selection(&Selection::one(1))
            .show(cx, |at| {
                let file = FILES.iter().find(|file| file.name == rows[at]);
                let icon = match rows[at] {
                    "Doma" => "computer",
                    "Home" => "home",
                    "Trash" => "trash",
                    _ => file.map_or("folder", |file| file.icon),
                };
                named(icon, rows[at], file.is_some_and(|file| !file.kept))
                    .id(format!("lists.tree.{}", rows[at]))
            })
            .bar_when_needed()
    }
}

fn naming(file: &File, cx: &ViewCx) -> View {
    let icon = icon_as(Icon {
        name: file.icon.into(),
        size: 16.0,
        temporary: !file.kept,
        dims: true,
    });
    renamed(icon, rename_field("lists.naming", file.name, cx))
}

fn icon_cell_naming(file: &File, cx: &ViewCx) -> View {
    let icon = icon_as(Icon {
        name: file.icon.into(),
        size: 32.0,
        temporary: !file.kept,
        dims: true,
    });
    renamed_cell(icon, rename_field("lists.naming", file.name, cx), cx)
}

impl App for Lists {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        let window = |(key, width, height): &(&str, f32, f32)| {
            WindowSpec::new(*key, "Lists", *width, *height + 23.0)
        };
        WINDOWS.iter().map(window).collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let view = match window {
            "tree" => self.tree(cx),
            "details" | "idle" | "scrolled" | "naming" => self.details(window, cx),
            _ => self.icons(window, cx),
        };
        // Below the picture there is something else that can have the keyboard.
        let button = button("lists.other", "Other").rigid();
        column([view, button]).surface(Part::Pane)
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        match event.what {
            What::Select(next) => {
                for (window, selection) in &mut self.selection {
                    if *window == event.window {
                        *selection = next.clone();
                    }
                }
            }
            What::Columns(columns) => self.columns = columns,
            _ => {}
        }
    }
}

/// How many pixels of a window differ from the design by more than a little.
fn compare(app: &mut Harness<Lists>, window: &str) -> usize {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/design/{window}.png"));
    let design = image::open(&path)
        .expect("the picture of the design")
        .into_rgba8();
    let ours = app.picture_of(window);
    let (width, height) = design.dimensions();
    assert_eq!((ours.width, ours.height), (width, height + 23), "{window}");
    let mut shown = image::RgbaImage::new(width, height * 3);
    let mut wrong = 0;
    for (at, wanted) in design.pixels().enumerate() {
        let (x, y) = (at as u32 % width, at as u32 / width);
        let own = ours.pixels[at];
        let far = (0..3).map(|part| own[part].abs_diff(wanted[part])).max();
        let mark = far.unwrap_or(0).saturating_mul(8);
        shown.put_pixel(x, y, image::Rgba(own));
        shown.put_pixel(x, y + height, *wanted);
        shown.put_pixel(x, y + 2 * height, image::Rgba([mark, mark, mark, 255]));
        wrong += usize::from(mark > 16);
    }
    // For somebody who wants to see it: ours, the design, and the difference below each other.
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let file = Path::new(&folder).join(format!("{window}.png"));
        shown.save(file).expect("a folder for the pictures");
    }
    wrong
}

#[test]
fn lists_look_like_the_design() {
    let mut app = shown();
    let mut wrong = Vec::new();
    for (window, _, _) in WINDOWS {
        app.activate_window(window);
        if *window == "tree" {
            app.click("lists.other");
        }
        if *window == "scrolled" {
            app.scroll("lists.items", 72.0);
        }
        if window.contains("idle") {
            app.activate_window("tree");
        }
        wrong.push((*window, compare(&mut app, window)));
    }
    // The edges of large icons are smooth, and a browser does that a little differently.
    wrong.retain(|(window, pixels)| *pixels > if window.contains("icon") { 150 } else { 0 });
    assert_eq!(wrong, [], "pixels differ from the design");
}

fn shown() -> Harness<Lists> {
    Harness::new(APP, |_, _| Lists::new())
}

fn chosen(app: &Harness<Lists>) -> Vec<&'static str> {
    let is_selected = |file: &&File| {
        let id = format!("lists.item.{}", file.name);
        app.has(&id) && app.node(&id).selected
    };
    let chosen = FILES.iter().filter(is_selected);
    chosen.map(|file| file.name).collect()
}

/// For somebody who wants to see it.
fn keep(app: &mut Harness<Lists>, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let file = Path::new(&folder).join(format!("{name}.png"));
        app.save_picture(file).unwrap();
    }
}

#[test]
fn only_the_icon_and_the_name_can_be_clicked() {
    let mut app = shown();
    app.activate_window("details");
    app.click("lists.item.Music");
    assert_eq!(chosen(&app), ["Music"]);
    let name = app.node("lists.item.Music").bounds;
    assert!(name.width < 60.0, "{name:?}");
    // Beside it is the ground of the list, and a frame can begin there.
    let y = name.y + 9.0;
    app.move_to(500.0, y);
    app.press_button(MouseButton::Left);
    assert!(chosen(&app).is_empty());
    app.move_to(200.0, y + 40.0);
    assert!(
        chosen(&app).is_empty(),
        "the frame doesn't touch the names yet"
    );
    app.move_to(30.0, y + 40.0);
    assert_eq!(chosen(&app), ["Music", "Pictures", "Projects"]);
    keep(&mut app, "frame");
    app.release_button(MouseButton::Left);
}

#[test]
fn ctrl_and_an_arrow_move_only_the_dotted_line() {
    let mut app = shown();
    app.activate_window("details");
    app.click("lists.item.Music");
    app.press("Ctrl+Down");
    app.press("Ctrl+Down");
    assert_eq!(chosen(&app), ["Music"]);
    keep(&mut app, "lead");
    app.press("Ctrl+Space");
    assert_eq!(chosen(&app), ["Music", "Projects"]);
}

#[test]
fn a_column_is_pulled_wider_and_the_list_scrolls_to_the_right() {
    let mut app = shown();
    app.activate_window("details");
    let size = app.node("lists.items.column.size").bounds;
    app.move_to(size.x - 1.0, 9.0);
    app.press_button(MouseButton::Left);
    app.move_to(size.x + 119.0, 9.0);
    app.release_button(MouseButton::Left);
    let after = app.node("lists.items.column.size").bounds;
    assert_eq!((after.x, after.width), (size.x + 120.0, size.width));
    // The arrow at the right end of the bar below, held until everything has gone by.
    let list = app.node("lists.items").bounds;
    app.move_to(list.width - 8.0, list.height - 8.0);
    app.press_button(MouseButton::Left);
    keep(&mut app, "across");
    app.pass(Duration::from_secs(2));
    app.release_button(MouseButton::Left);
    let last = app.node("lists.items.column.repository").bounds;
    assert_eq!(last.x + last.width, list.width);
    app.click("lists.item.Videos");
    assert!(app.node("lists.items.column.size").bounds.x < size.x + 120.0);
}

#[test]
fn a_list_in_columns_goes_to_the_right() {
    let mut app = shown();
    app.activate_window("list");
    app.click("lists.item.Builds");
    app.press("Down");
    assert_eq!(chosen(&app), ["Desktop"]);
    app.press("Right");
    assert_eq!(chosen(&app), ["Scratch"]);
    app.resize("list", 200.0, 100.0);
    let x = |app: &Harness<Lists>| app.node("lists.item.Builds").bounds.x;
    app.press("Home");
    assert_eq!(x(&app), 3.0);
    keep(&mut app, "columns");
    // The wheel turns it to the side, because there is no other way to go.
    app.scroll("lists.items", 100.0);
    assert_eq!(app.node("lists.item.Music").bounds.x, 171.0 - 100.0);
    app.press("End");
    assert_eq!(chosen(&app), ["studio-notes.txt"]);
    app.press("Page Up");
    app.press("Page Up");
    app.press("Page Up");
    app.press("Page Up");
    assert_eq!(chosen(&app), ["Builds"]);
    assert_eq!(x(&app), 3.0);
}

/// Fingers rarely move exactly straight.
#[test]
fn a_slanting_push_goes_on_the_way_that_the_list_went() {
    let far = |window: &'static str, size: (f32, f32), id: &'static str, way: (f64, f64)| {
        let mut app = shown();
        app.activate_window(window);
        app.resize(window, size.0, size.1);
        let place = |app: &Harness<Lists>| {
            let bounds = app.node(id).bounds;
            (bounds.x, bounds.y)
        };
        let before = place(&app);
        app.flick("lists.items", way, Duration::ZERO);
        let pushed = place(&app);
        app.pass(Duration::from_secs(2));
        let after = place(&app);
        (
            (before.0 - pushed.0, before.1 - pushed.1),
            (pushed.0 - after.0, pushed.1 - after.1),
        )
    };
    // All columns fit, so it only goes down, and as far as after a straight push.
    let down = |way| far("details", (900.0, 160.0), "lists.item.Pictures", way);
    let straight = down((0.0, 8.0));
    assert_eq!(straight.0, (0.0, 8.0));
    assert!((30.0..=40.0).contains(&straight.1.1), "{straight:?}");
    assert_eq!(down((6.0, 8.0)), straight);
    // This one only goes to the right.
    let right = |way| far("list", (200.0, 100.0), "lists.item.Music", way);
    let (pushed, glided) = right((10.0, 40.0));
    assert_eq!(pushed, (10.0, 0.0));
    assert!((40.0..=50.0).contains(&glided.0), "{glided:?}");
    assert_eq!(right((-10.0, 40.0)), ((0.0, 0.0), (0.0, 0.0)));
}

#[test]
fn a_glide_ends_when_the_window_gets_another_scale() {
    let mut app = shown();
    app.activate_window("details");
    app.resize("details", 900.0, 160.0);
    app.flick("lists.items", (0.0, 8.0), Duration::ZERO);
    app.pass(Duration::from_millis(50));
    let before = app.node("lists.item.Pictures").bounds.y;
    app.set_scale(2.0);
    app.pass(Duration::from_secs(1));
    let after = app.node("lists.item.Pictures").bounds.y;
    assert!((before - after).abs() <= 1.0, "{before} became {after}");
}

#[test]
fn a_list_says_when_somebody_may_be_about_to_use_it() {
    struct Watched(Vec<String>);
    impl App for Watched {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Watched", 300.0, 200.0).min_size(300.0, 200.0)]
        }
        fn view(&self, _: &str, cx: &ViewCx) -> View {
            column([
                List::new("watched.list", 3)
                    .tells_use()
                    .show(cx, |at| text(at.to_string()).id(format!("watched.{at}"))),
                button("watched.done", "Done"),
                label("watched.heard", self.0.join(", ")),
            ])
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            match event.what {
                What::Hover(over) => self.0.push(format!("pointer {over}")),
                What::Leave => self.0.push("keyboard false".into()),
                _ => {}
            }
        }
    }
    let info = AppInfo {
        id: "watched",
        name: "Watched",
    };
    let mut app = Harness::new(info, |_, _| Watched(Vec::new()));
    let heard = |app: &Harness<Watched>| app.node("watched.heard").name;
    app.hover("watched.0");
    app.hover("watched.2");
    assert_eq!(heard(&app), "pointer true");
    app.click("watched.2");
    app.hover("watched.done");
    assert_eq!(heard(&app), "pointer true, pointer false");
    app.press("Tab");
    assert_eq!(heard(&app), "pointer true, pointer false, keyboard false");
}
