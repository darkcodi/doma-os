//! Lists, icon views and trees, driven through real clicks and keys.

#[path = "gallery/shelf.rs"]
mod shelf;

use doma_toolkit::*;
use shelf::{APP, Shelf};

fn shelf() -> Harness<Shelf> {
    Harness::new(APP, Shelf::new)
}

fn selected(app: &Harness<Shelf>, list: &str) -> Vec<String> {
    fn walk(node: &doma_screens::protocol::Node, all: &mut Vec<String>) {
        if node.selected && !node.id.is_empty() {
            all.push(node.name.clone());
        }
        for child in &node.children {
            walk(child, all);
        }
    }
    let mut all = Vec::new();
    walk(&app.node(list), &mut all);
    all
}

/// Whatever was done, only what changed was drawn, and nothing was forgotten.
fn painted(app: &mut Harness<Shelf>) {
    let (pixels, most) = app.repaint("shelf");
    assert!(most <= 2, "{pixels} pixels are up to {most} off");
}

#[test]
fn what_is_placed_freely_stays_in_its_list() {
    let app = shelf();
    let list = app.node("shelf.list").bounds;
    let row = app.node("shelf.item.Desktop").bounds;
    // Without the border and the scroll bar.
    assert_eq!((row.x, row.width), (list.x + 2.0, list.width - 20.0));
}

#[test]
fn a_click_on_a_column_sorts_and_another_one_turns_it_round() {
    let mut app = shelf();
    assert_eq!(
        app.node("shelf.list.column.name").value.as_deref(),
        Some("ascending")
    );
    app.click("shelf.list.column.size");
    assert_eq!(
        app.node("shelf.list.column.size").value.as_deref(),
        Some("ascending")
    );
    let top = |app: &Harness<Shelf>, name: &str| app.node(&format!("shelf.item.{name}")).bounds.y;
    assert!(top(&app, "studio-notes.txt") < top(&app, "Desktop"));
    app.click("shelf.list.column.size");
    assert_eq!(
        app.node("shelf.list.column.size").value.as_deref(),
        Some("descending")
    );
    assert!(top(&app, "Pictures") < top(&app, "Desktop"));
    // What is kept stays above what isn't.
    assert!(top(&app, "studio-notes.txt") < top(&app, "Renders"));
    painted(&mut app);
}

#[test]
fn the_line_between_columns_is_pulled_and_the_width_comes_back_after_a_restart() {
    let mut app = shelf();
    let before = app.node("shelf.list.column.size").bounds;
    app.move_to(before.x - 1.0, before.y + 8.0);
    assert_eq!(app.cursor(), Cursor::ResizeColumn);
    app.press_button(MouseButton::Left);
    app.move_to(before.x - 21.0, before.y + 8.0);
    app.release_button(MouseButton::Left);
    let after = app.node("shelf.list.column.size").bounds;
    assert_eq!(
        (after.x, after.width),
        (before.x - 20.0, before.width + 20.0)
    );
    // The one on the other side gave it.
    assert_eq!(app.node("shelf.list.column.kept").bounds.width, 98.0);
    assert_eq!(
        app.node("shelf.list.column.name").value.as_deref(),
        Some("ascending")
    );
    painted(&mut app);
    app.restart();
    assert_eq!(app.node("shelf.list.column.size").bounds, after);
}

#[test]
fn columns_work_with_the_keyboard() {
    let mut app = shelf();
    app.click("shelf.item.Music");
    app.press("Tab");
    assert!(app.node("shelf.list.columns").focused);
    app.press("Right");
    app.press("Return");
    // This one doesn't sort.
    assert_eq!(
        app.node("shelf.list.column.name").value.as_deref(),
        Some("ascending")
    );
    app.press("Right");
    app.press("Space");
    assert_eq!(
        app.node("shelf.list.column.size").value.as_deref(),
        Some("ascending")
    );
    app.press("Left");
    let before = app.node("shelf.list.column.size").bounds.width;
    app.press("Alt+Right");
    assert_eq!(
        app.node("shelf.list.column.size").bounds.width,
        before - 8.0
    );
    painted(&mut app);
}

#[test]
fn sorting_with_the_pointer_leaves_the_keyboard_in_the_list() {
    let mut app = shelf();
    app.click("shelf.list.column.size");
    assert!(app.node("shelf.list").focused);
}

#[test]
fn columns_leave_a_narrow_window_from_the_right() {
    let mut app = shelf();
    app.resize("shelf", 300.0, 700.0);
    assert!(app.has("shelf.list.column.kept"));
    assert!(!app.has("shelf.list.column.size"));
    app.resize("shelf", 640.0, 700.0);
    assert!(app.has("shelf.list.column.size"));
}

#[test]
fn groups_show_what_stays_and_what_goes() {
    let mut app = shelf();
    let (kept, temporary) = (
        app.node("shelf.list.group.0"),
        app.node("shelf.list.group.1"),
    );
    assert_eq!(
        (kept.name.as_str(), kept.value.as_deref()),
        ("Kept", Some("persistent"))
    );
    assert_eq!(temporary.name, "Temporary");
    assert_eq!(temporary.value.as_deref(), Some("temporary"));
    let names = |group: &doma_screens::protocol::Node| group.children.len();
    assert_eq!(
        kept.children
            .iter()
            .filter(|node| node.role == "folder")
            .count(),
        6
    );
    assert!(names(&temporary) >= 4);
    // The last ground reaches the bottom of the list.
    let list = app.node("shelf.list").bounds;
    assert_eq!(
        temporary.bounds.y + temporary.bounds.height,
        list.y + list.height - 2.0
    );
    painted(&mut app);
}

#[test]
fn arrows_go_from_group_to_group() {
    let mut app = shelf();
    app.click("shelf.item.studio-notes.txt");
    app.press("Down");
    assert_eq!(selected(&app, "shelf.list"), ["Builds"]);
    app.press("Up");
    app.press("Shift+Up");
    assert_eq!(
        selected(&app, "shelf.list"),
        ["Projects", "studio-notes.txt"]
    );
    app.press("Home");
    assert_eq!(selected(&app, "shelf.list"), ["Desktop"]);
    app.press("End");
    assert_eq!(selected(&app, "shelf.list"), ["shopping.txt"]);
    app.press("Ctrl+A");
    assert_eq!(selected(&app, "shelf.list").len(), 11);
}

#[test]
fn typing_leads_to_a_name() {
    let mut app = shelf();
    app.click("shelf.item.Desktop");
    app.type_text("p");
    assert_eq!(selected(&app, "shelf.list"), ["Pictures"]);
    app.type_text("r");
    assert_eq!(selected(&app, "shelf.list"), ["Projects"]);
    app.pass(std::time::Duration::from_secs(1));
    app.type_text("s");
    assert_eq!(selected(&app, "shelf.list"), ["studio-notes.txt"]);
    app.type_text("h");
    assert_eq!(selected(&app, "shelf.list"), ["shopping.txt"]);
    // Nothing begins like this, so nothing changes.
    app.type_text("x");
    assert_eq!(selected(&app, "shelf.list"), ["shopping.txt"]);
}

#[test]
fn a_typed_word_ends_with_return_and_with_a_click() {
    for between in ["Return", "click"] {
        let mut app = shelf();
        app.click("shelf.item.Desktop");
        app.type_text("mu");
        assert_eq!(selected(&app, "shelf.list"), ["Music"]);
        match between {
            "Return" => app.press("Return"),
            _ => app.click("shelf.item.Music"),
        }
        app.type_text("bu");
        assert_eq!(selected(&app, "shelf.list"), ["Builds"], "after {between}");
    }
}

#[test]
fn icons_go_in_four_directions() {
    let mut app = shelf();
    app.click("shelf.icon.Desktop");
    app.press("Right");
    assert_eq!(selected(&app, "shelf.icons"), ["Documents"]);
    let at = |app: &Harness<Shelf>, name: &str| app.node(&format!("shelf.icon.{name}")).bounds;
    app.press("Down");
    let name = selected(&app, "shelf.icons").remove(0);
    let (above, below) = (at(&app, "Documents"), at(&app, &name));
    assert_eq!(above.x, below.x);
    assert!(below.y > above.y);
    app.press("Up");
    app.press("Left");
    assert_eq!(selected(&app, "shelf.icons"), ["Desktop"]);
    painted(&mut app);
}

#[test]
fn a_frame_selects_what_it_touches_and_escape_puts_it_back() {
    let mut app = shelf();
    app.click("shelf.icon.Music");
    let first = app.node("shelf.icon.Desktop").bounds;
    let second = app.node("shelf.icon.Documents").bounds;
    // From the gap at the upper left into the second icon.
    app.move_to(first.x - 1.0, first.y - 3.0);
    app.press_button(MouseButton::Left);
    assert!(selected(&app, "shelf.icons").is_empty());
    app.move_to(first.x + 3.0, first.y + 1.0);
    app.move_to(second.x + 10.0, second.y + 10.0);
    assert_eq!(selected(&app, "shelf.icons"), ["Desktop", "Documents"]);
    painted(&mut app);
    app.move_to(first.x + 10.0, second.y + 10.0);
    assert_eq!(selected(&app, "shelf.icons"), ["Desktop"]);
    app.press("Esc");
    assert!(selected(&app, "shelf.icons").is_empty());
    app.release_button(MouseButton::Left);
    painted(&mut app);
}

#[test]
fn a_frame_pulled_below_the_edge_goes_on_by_itself() {
    let mut app = Harness::new(APP, |_, _| Shelf::huge(200));
    let list = app.node("shelf.icons").bounds;
    let first = app.node("shelf.icon.Item 000000").bounds;
    app.move_to(first.x - 1.0, first.y - 3.0);
    app.press_button(MouseButton::Left);
    app.move_to(first.x + 40.0, list.y + list.height + 60.0);
    let few = selected(&app, "shelf.icons").len();
    app.pass(std::time::Duration::from_secs(1));
    app.release_button(MouseButton::Left);
    app.invoke(
        "shelf",
        "shelf.icons",
        "scroll-into-view",
        Some("Item 000000"),
    )
    .unwrap();
    assert!(selected(&app, "shelf.icons").contains(&"Item 000000".to_string()));
    assert!(few > 0);
    assert!(!app.has("shelf.icon.Item 000199"));
}

#[test]
fn a_tree_opens_with_the_triangle_and_with_arrows() {
    let mut app = shelf();
    assert_eq!(app.node("shelf.tree").role, "tree");
    let apps = app.node("shelf.node.apps");
    assert_eq!(
        (apps.role.as_str(), apps.expanded),
        ("tree-item", Some(true))
    );
    assert!(app.has("shelf.node.apps/files"));
    app.click("shelf.node.apps.open");
    assert!(!app.has("shelf.node.apps/files"));
    app.click("shelf.node.apps");
    app.press("Right");
    assert_eq!(app.node("shelf.node.apps").expanded, Some(true));
    app.press("Right");
    app.press("Down");
    assert_eq!(selected(&app, "shelf.tree"), ["settings"]);
    app.press("Right");
    app.press("Right");
    assert_eq!(selected(&app, "shelf.tree"), ["page.rs"]);
    app.press("Left");
    app.press("Left");
    assert!(!app.has("shelf.node.apps/settings/page.rs"));
    app.press("Left");
    assert_eq!(selected(&app, "shelf.tree"), ["apps"]);
    app.invoke("shelf", "shelf.node.crates.open", "expand", None)
        .unwrap();
    assert!(app.has("shelf.node.crates/look"));
    painted(&mut app);
}

#[test]
fn rows_that_are_scrolled_away_cover_nothing() {
    let mut app = Harness::new(APP, |_, _| Shelf::huge(200));
    app.invoke(
        "shelf",
        "shelf.list",
        "scroll-into-view",
        Some("Item 000060"),
    )
    .unwrap();
    let list = app.node("shelf.list");
    let head = app.node("shelf.list.column.name").bounds;
    let (from, to) = (head.y + head.height, list.bounds.y + list.bounds.height);
    fn rows(node: &doma_screens::protocol::Node, all: &mut Vec<(f64, f64)>) {
        if node.id.starts_with("shelf.item.") {
            all.push((node.bounds.y, node.bounds.height));
        }
        node.children.iter().for_each(|child| rows(child, all));
    }
    let mut all = Vec::new();
    rows(&list, &mut all);
    let (away, shown): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, height)| *height == 0.0);
    // There are some on both sides, so that scrolling has them ready.
    assert!(!away.is_empty() && !shown.is_empty());
    for (y, height) in shown {
        assert!(y >= from && y + height <= to, "{y} and {height}");
    }
}

#[test]
fn a_frame_around_rows_begins_beside_them() {
    let mut app = shelf();
    let last = app.node("shelf.item.shopping.txt").bounds;
    app.move_to(last.x + 60.0, last.y + last.height + 8.0);
    app.press_button(MouseButton::Left);
    app.move_to(last.x + 70.0, last.y - 10.0);
    app.release_button(MouseButton::Left);
    assert_eq!(selected(&app, "shelf.list"), ["Scratch", "shopping.txt"]);
}

#[test]
fn a_name_is_changed_where_it_stands() {
    let mut app = shelf();
    app.click("shelf.item.studio-notes.txt");
    app.press("F2");
    let field = app.node("shelf.rename");
    assert!(field.focused);
    assert!(field.bounds.height <= app.node("shelf.item.studio-notes.txt").bounds.height);
    painted(&mut app);
    if let Ok(folder) = std::env::var("PICTURES") {
        app.save_picture(format!("{folder}/rename.png")).unwrap();
    }
    // The ending stays, and arrows don't lead out of the row.
    app.type_text("plans");
    app.press("Down");
    app.press("Return");
    assert!(app.has("shelf.item.plans.txt"));
    assert!(app.node("shelf.list").focused);
    app.press("F2");
    app.type_text("nothing");
    app.press("Esc");
    assert!(app.has("shelf.item.plans.txt"));
    painted(&mut app);
}

#[test]
fn a_click_beside_a_name_ends_changing_it() {
    let mut app = shelf();
    app.click("shelf.item.Builds");
    app.press("F2");
    app.type_text("Results");
    app.click("shelf.item.Music");
    assert!(!app.has("shelf.rename"));
    assert!(app.has("shelf.item.Results"));
    assert_eq!(selected(&app, "shelf.list"), ["Music"]);
}

fn landed(app: &Harness<Shelf>) -> String {
    app.node("shelf.landing").children[0].name.clone()
}

#[test]
fn something_temporary_is_dragged_to_what_stays() {
    let mut app = shelf();
    app.take_hold("shelf.item.Renders");
    app.hover("shelf.item.studio-notes.txt");
    painted(&mut app);
    if let Ok(folder) = std::env::var("PICTURES") {
        app.save_picture(format!("{folder}/drop.png")).unwrap();
    }
    app.release_button(MouseButton::Left);
    assert_eq!(
        app.node("shelf.item.Renders").value.as_deref(),
        Some("persistent")
    );
    painted(&mut app);
}

#[test]
fn an_icon_and_a_name_hang_on_the_pointer() {
    let mut app = shelf();
    assert!(app.carried().is_none());
    app.take_hold("shelf.item.Renders");
    let carried = app.carried().unwrap();
    assert_eq!(
        (carried.icon.as_str(), carried.words.as_str()),
        ("folder", "Renders")
    );
    let picture = app.carried_picture().unwrap();
    assert_eq!(picture.height, 16);
    assert!((60..110).contains(&picture.width), "{}", picture.width);
    // Nothing behind it, and what is there shows a little through.
    assert_eq!(picture.pixels[0], [0; 4]);
    let most = picture.pixels.iter().map(|pixel| pixel[3]).max();
    assert_eq!(most, Some(217));
    if let Ok(folder) = std::env::var("PICTURES") {
        write_png(&picture, format!("{folder}/carried.png")).unwrap();
    }
    app.release_button(MouseButton::Left);
    assert!(app.carried().is_none());
}

#[test]
fn several_things_are_dropped_into_a_folder_but_not_into_themselves() {
    let mut app = shelf();
    app.click("shelf.item.Desktop");
    app.click_with("shelf.item.Music", MouseButton::Left, Mods::SHIFT);
    app.take_hold("shelf.item.Documents");
    app.hover("shelf.item.Projects");
    app.release_button(MouseButton::Left);
    assert_eq!(
        landed(&app),
        "Desktop, Documents, Downloads, Music to Projects"
    );
    assert_eq!(selected(&app, "shelf.list").len(), 4);
    // Over one of them, it is only about the ground.
    app.take_hold("shelf.item.Documents");
    app.hover("shelf.item.Music");
    app.release_button(MouseButton::Left);
    assert_eq!(landed(&app), "Desktop, Documents, Downloads, Music to kept");
}

#[test]
fn escape_and_places_that_take_nothing_change_nothing() {
    let mut app = shelf();
    app.take_hold("shelf.item.Renders");
    app.hover("shelf.item.Music");
    app.press("Esc");
    painted(&mut app);
    app.release_button(MouseButton::Left);
    app.take_hold("shelf.item.Renders");
    app.hover("shelf.icon.Music");
    app.release_button(MouseButton::Left);
    assert_eq!(
        app.node("shelf.item.Renders").value.as_deref(),
        Some("temporary")
    );
    assert_eq!(landed(&app), "Drop something here");
    painted(&mut app);
}

#[test]
fn any_box_can_take_what_is_dropped() {
    let mut app = shelf();
    app.take_hold("shelf.item.Renders");
    app.hover("shelf.landing");
    painted(&mut app);
    app.release_button(MouseButton::Left);
    assert_eq!(landed(&app), "1 landed");
    painted(&mut app);
}

#[test]
fn ten_thousand_rows_cost_no_more_than_fifty() {
    let made = |count: usize| {
        let mut app = Harness::new(APP, move |_, _| Shelf::huge(count));
        app.click("shelf.item.Item 000003");
        app.press("Down");
        let before = app.counts();
        app.press("Down");
        app.press("End");
        let after = app.counts();
        assert_eq!(
            selected(&app, "shelf.list"),
            [format!("Item {:06}", count - 1)]
        );
        fn count_nodes(node: &doma_screens::protocol::Node) -> usize {
            1 + node.children.iter().map(count_nodes).sum::<usize>()
        }
        (count_nodes(&app.tree()), after.texts - before.texts)
    };
    let (few, many) = (made(100), made(10_000));
    assert!(many.0 <= few.0 + 4, "{few:?} controls became {many:?}");
    assert!(many.1 <= few.1 + 8, "{few:?} texts became {many:?}");
}

#[test]
fn places_stay_right_at_every_scale() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let mut app = Harness::with(APP, scale, serde_json::Value::Null, Vec::new(), Shelf::new);
        for name in ["Desktop", "studio-notes.txt", "Builds", "shopping.txt"] {
            app.click(&format!("shelf.item.{name}"));
            assert_eq!(selected(&app, "shelf.list"), [name], "at {scale}");
            // The last row of icons is below the edge.
            app.invoke("shelf", "shelf.icons", "scroll-into-view", Some(name))
                .unwrap();
            app.click(&format!("shelf.icon.{name}"));
            assert_eq!(selected(&app, "shelf.icons"), [name], "at {scale}");
        }
        painted(&mut app);
        if let Ok(folder) = std::env::var("PICTURES") {
            app.save_picture(format!("{folder}/shelf-{scale}.png"))
                .unwrap();
        }
    }
}

#[test]
fn a_column_gives_before_the_list_scrolls_to_the_right() {
    let columns = Columns::new([
        Column::new("change", "Change", 222.0).gives(130.0),
        Column::new("where", "Where", 104.0),
        Column::new("when", "When", 86.0),
    ]);
    let widths = |room: f32| {
        let fitting = columns.fitting(room);
        let shown = fitting.shown().map(|column| column.width);
        shown.collect::<Vec<f32>>()
    };
    assert_eq!(widths(420.0), [222.0, 104.0, 86.0]);
    assert_eq!(widths(400.0), [210.0, 104.0, 86.0]);
    assert_eq!(widths(300.0), [130.0, 104.0, 86.0]);
}
