//! Every control says what it is, and every picture is right.

#[path = "gallery/show.rs"]
mod show;

use std::collections::HashSet;

use doma_screens::protocol::Node;
use doma_toolkit::*;
use show::{APP, Gallery};

fn gallery(scale: f32) -> Harness<Gallery> {
    let mut app = Harness::with(
        APP,
        scale,
        serde_json::Value::Null,
        Vec::new(),
        Gallery::new,
    );
    app.activate_window("controls");
    app
}

fn walk<'a>(node: &'a Node, all: &mut Vec<&'a Node>) {
    all.push(node);
    node.children.iter().for_each(|child| walk(child, all));
}

#[test]
fn every_usable_control_has_an_id_a_role_and_a_name() {
    let mut app = gallery(1.0);
    app.click("gallery.menu.file");
    for tree in [app.tree_of("controls"), app.tree_of("history")] {
        let mut nodes = Vec::new();
        walk(&tree, &mut nodes);
        let mut ids = HashSet::new();
        for node in nodes {
            assert!(!node.role.is_empty(), "{} has no role", node.id);
            if !node.id.is_empty() {
                assert!(ids.insert(node.id.clone()), "{} is there twice", node.id);
            }
            if node.actions.iter().any(|action| action == "click") {
                assert!(
                    !node.id.is_empty() && !node.name.is_empty(),
                    "{} {:?} has no name",
                    node.role,
                    node.id
                );
                let place = node.source.as_deref().unwrap_or_default();
                assert!(
                    place.contains("show.rs") || node.role.starts_with("menu"),
                    "{} is said to be made at {place:?}",
                    node.id
                );
            }
        }
        assert!(ids.len() > 8);
    }
}

#[test]
fn the_design_clock_starts_at_the_same_time_everywhere() {
    Harness::new(APP, |start, cx| {
        assert_eq!(cx.now().to_string(), "2026-12-24T14:05:00+00:00[UTC]");
        Gallery::new(start, cx)
    });
}

#[test]
fn a_picture_is_the_same_every_time() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for window in ["controls", "history"] {
            assert_eq!(
                gallery(scale).picture_of(window),
                gallery(scale).picture_of(window)
            );
        }
    }
}

/// Whatever somebody does, the picture that was changed bit by bit is the one that is drawn at once.
#[test]
fn nothing_that_changed_is_left_undrawn() {
    let mut random = 7u32;
    let mut next = |below: u32| {
        random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (random >> 16) % below
    };
    for scale in [1.0, 1.5] {
        let mut app = gallery(scale);
        for step in 0..150 {
            let did = match next(12) {
                0 => {
                    app.move_to(f64::from(next(640)), f64::from(next(560)));
                    "moved the pointer"
                }
                1 => {
                    app.scroll("gallery.list", f64::from(next(400)) - 200.0);
                    "scrolled the list"
                }
                2 => {
                    app.scroll("gallery.prose", f64::from(next(100)) - 50.0);
                    "scrolled the text"
                }
                3 => {
                    app.press(["Down", "Up", "End", "Home", "Page Down"][next(5) as usize]);
                    "pressed a key in the list"
                }
                4 => {
                    app.press("Tab");
                    "went to the next control"
                }
                5 => {
                    app.click(["gallery.plain", "gallery.icon", "gallery.area"][next(3) as usize]);
                    "clicked"
                }
                6 => {
                    app.hover("gallery.compact");
                    app.press_button(MouseButton::Left);
                    "held a button"
                }
                7 => {
                    app.release_button(MouseButton::Left);
                    "let go"
                }
                8 => {
                    app.resize(
                        "controls",
                        560.0 + next(200) as f32,
                        520.0 + next(100) as f32,
                    );
                    "resized"
                }
                9 => {
                    app.click("gallery.menu.edit");
                    app.press("Esc");
                    "opened a menu and closed it"
                }
                10 => {
                    app.hover("gallery.pull");
                    app.press_button(MouseButton::Left);
                    app.move_to(f64::from(200 + next(200)), f64::from(270 + next(40)));
                    app.release_button(MouseButton::Left);
                    "pulled something"
                }
                _ => {
                    app.activate_window(["history", "controls"][next(2) as usize]);
                    app.activate_window("controls");
                    "changed windows"
                }
            };
            for window in ["controls", "history"] {
                let (pixels, most) = app.repaint(window);
                assert!(
                    most <= 2,
                    "step {step} at {scale}: {did}, and {pixels} pixels of {window} were left, by {most}"
                );
            }
        }
    }
}

#[test]
fn a_screen_reader_can_read_it() {
    let app = gallery(1.0);
    for window in ["controls", "history"] {
        let update = app.accesskit(window);
        let tree = accesskit_consumer::Tree::new(update, true);
        let state = tree.state();
        let mut buttons = 0;
        let mut waiting = vec![state.root()];
        while let Some(node) = waiting.pop() {
            if node.role() == accesskit::Role::Button {
                assert!(node.label().is_some_and(|name| !name.is_empty()));
                buttons += 1;
            }
            waiting.extend(node.children());
        }
        assert!(buttons >= 4, "{buttons}");
    }
}
