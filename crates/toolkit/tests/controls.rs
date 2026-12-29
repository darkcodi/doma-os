//! What each control does with the pointer, with keys and by name.

#[path = "gallery/show.rs"]
mod show;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use doma_toolkit::*;
use show::{APP, Gallery};

fn gallery() -> Harness<Gallery> {
    let mut app = Harness::new(APP, Gallery::new);
    app.activate_window("controls");
    app
}

fn clicks(app: &Harness<Gallery>) -> String {
    app.node("gallery.clicks").name
}

fn selected(app: &Harness<Gallery>) -> Vec<String> {
    let list = app.node("gallery.list");
    list.children
        .iter()
        .filter(|row| row.selected)
        .map(|row| row.name.clone())
        .collect()
}

#[test]
fn a_button_is_used_by_click_by_key_and_by_name() {
    let mut app = gallery();
    app.click("gallery.plain");
    assert_eq!(clicks(&app), "1 clicks");
    app.press("Space");
    app.press("Return");
    assert_eq!(clicks(&app), "3 clicks");
    app.invoke("controls", "gallery.plain", "click", None)
        .unwrap();
    assert_eq!(clicks(&app), "4 clicks");
}

#[test]
fn a_button_is_only_used_if_the_pointer_is_still_on_it() {
    let mut app = gallery();
    app.hover("gallery.plain");
    app.press_button(MouseButton::Left);
    app.hover("gallery.compact");
    app.release_button(MouseButton::Left);
    assert_eq!(clicks(&app), "0 clicks");
}

#[test]
fn a_button_that_is_off_does_nothing_and_says_why() {
    let mut app = gallery();
    app.click("gallery.disabled");
    assert_eq!(clicks(&app), "0 clicks");
    let refusal = app
        .invoke("controls", "gallery.disabled", "click", None)
        .unwrap_err();
    assert_eq!(refusal.code, "disabled");
    let refusal = app
        .invoke("controls", "gallery.nowhere", "click", None)
        .unwrap_err();
    assert_eq!(refusal.code, "not-found");
    let refusal = app
        .invoke("controls", "gallery.words", "click", None)
        .unwrap_err();
    assert_eq!(refusal.code, "unsupported");
}

#[test]
fn return_uses_the_default_button_from_anywhere() {
    let mut app = gallery();
    app.press("Return");
    assert_eq!(clicks(&app), "1 clicks");
}

#[test]
fn tab_goes_around_and_skips_what_is_off() {
    let mut app = gallery();
    let mut seen = Vec::new();
    for _ in 0..12 {
        app.press("Tab");
        let tree = app.tree();
        seen.push(focused(&tree).expect("something has the keyboard"));
    }
    assert_eq!(seen[0], "gallery.plain");
    assert!(!seen.contains(&"gallery.disabled".to_string()));
    assert!(seen.contains(&"gallery.list".to_string()));
    assert_eq!(seen.iter().filter(|id| *id == "gallery.plain").count(), 2);
    app.press("Shift+Tab");
    assert_eq!(focused(&app.tree()), seen.get(10).cloned());
}

fn focused(node: &doma_screens::protocol::Node) -> Option<String> {
    if node.focused {
        return Some(node.id.clone());
    }
    node.children.iter().find_map(focused)
}

#[test]
fn keys_move_the_selection_and_the_list_follows() {
    let mut app = gallery();
    app.click("gallery.item.0");
    app.press("Down");
    app.press("Down");
    assert_eq!(selected(&app), ["Item 2"]);
    app.press("Shift+Down");
    app.press("Shift+Down");
    assert_eq!(selected(&app), ["Item 2", "Item 3", "Item 4"]);
    app.press("End");
    assert_eq!(selected(&app), ["Item 199"]);
    let list = app.node("gallery.list").bounds;
    let row = app.node("gallery.item.199").bounds;
    assert!(
        row.y + row.height <= list.y + list.height,
        "the last row shows"
    );
    app.press("Home");
    assert_eq!(selected(&app), ["Item 0"]);
    app.press("Ctrl+A");
    assert!(selected(&app).len() > 5);
}

#[test]
fn clicks_select_one_more_or_a_range() {
    let mut app = gallery();
    app.click("gallery.item.1");
    app.click_with("gallery.item.3", MouseButton::Left, Mods::CTRL);
    assert_eq!(selected(&app), ["Item 1", "Item 3"]);
    app.click_with("gallery.item.5", MouseButton::Left, Mods::SHIFT);
    assert_eq!(selected(&app), ["Item 3", "Item 4", "Item 5"]);
    app.click_with("gallery.item.4", MouseButton::Left, Mods::CTRL);
    assert_eq!(selected(&app), ["Item 3", "Item 5"]);
    // A click on one of them leaves only that one, once the button is let go.
    app.click("gallery.item.3");
    assert_eq!(selected(&app), ["Item 3"]);
}

#[test]
fn a_right_click_keeps_a_selection_it_is_in() {
    let mut app = gallery();
    app.click("gallery.item.1");
    app.click_with("gallery.item.3", MouseButton::Left, Mods::SHIFT);
    app.right_click("gallery.item.2");
    assert_eq!(selected(&app).len(), 3);
    assert_eq!(app.open_menu().len(), 3);
    app.press("Esc");
    app.right_click("gallery.item.5");
    assert_eq!(selected(&app), ["Item 5"]);
}

#[test]
fn a_context_menu_goes_away_with_a_click_anywhere_else() {
    let mut app = gallery();
    let list = app.node("gallery.list").bounds;
    app.right_click("gallery.item.2");
    assert_eq!(app.open_menu().len(), 3);
    // On the very list that the menu belongs to.
    app.move_to(list.x + list.width * 0.7, list.y + 8.0);
    app.press_button(MouseButton::Left);
    app.release_button(MouseButton::Left);
    assert!(app.open_menu().is_empty());
    // Another right-click takes it along. The menu covers what is below it.
    app.right_click("gallery.item.5");
    app.right_click("gallery.item.2");
    assert_eq!(app.open_menu().len(), 3);
    assert_eq!(selected(&app), ["Item 2"]);
}

#[test]
fn only_the_rows_that_show_exist() {
    let mut app = gallery();
    let count = |app: &Harness<Gallery>| app.node("gallery.list").children.len();
    // The first picture has as many as fit into the whole window, and a few more.
    assert!(count(&app) < 44, "{}", count(&app));
    app.scroll("gallery.list", 2000.0);
    assert!(app.has("gallery.item.104"));
    assert!(!app.has("gallery.item.0"));
    assert!(count(&app) < 36);
}

#[test]
fn a_scroll_bar_can_be_pulled_and_its_arrows_repeat() {
    let mut app = gallery();
    let first = |app: &Harness<Gallery>| {
        let list = app.node("gallery.list").bounds;
        app.node("gallery.list")
            .children
            .iter()
            .filter(|row| row.bounds.y >= list.y && row.bounds.height > 0.0 && !row.id.is_empty())
            .map(|row| row.id.clone())
            .next()
    };
    let before = first(&app);
    // The arrow at the lower end.
    let list = app.node("gallery.list").bounds;
    app.move_to(list.x + list.width - 8.0, list.y + list.height - 8.0);
    app.press_button(MouseButton::Left);
    let once = first(&app);
    assert_ne!(once, before);
    app.pass(Duration::from_millis(600));
    assert_ne!(first(&app), once);
    app.release_button(MouseButton::Left);
    let there = first(&app);
    app.pass(Duration::from_secs(1));
    assert_eq!(first(&app), there, "it stops with the button");

    // The thumb, all the way down and further.
    app.press("Tab");
    app.scroll("gallery.list", -10_000.0);
    // Below the names of the columns and the upper arrow.
    app.move_to(list.x + list.width - 8.0, list.y + 40.0);
    app.press_button(MouseButton::Left);
    app.move_to(list.x + list.width - 8.0, list.y + 900.0);
    app.release_button(MouseButton::Left);
    assert!(app.has("gallery.item.199"));
}

/// Two fingers on a touchpad that move slowly send less than a pixel at a time.
#[test]
fn slow_fingers_scroll_too() {
    let mut app = gallery();
    let top = |app: &Harness<Gallery>| app.node("gallery.item.2").bounds.y;
    let before = top(&app);
    for _ in 0..10 {
        app.scroll("gallery.list", 0.3);
    }
    assert_eq!(top(&app), before - 3.0);
    for _ in 0..5 {
        app.scroll("gallery.list", -0.4);
    }
    assert_eq!(top(&app), before - 1.0);
}

/// How far the list of 200 rows is scrolled, from any beginning.
fn scrolled(app: &Harness<Gallery>) -> f64 {
    let high = f64::from(Look::built_in().size.row);
    let list = app.node("gallery.list");
    // One that is cut off is less high.
    let mut whole = list.children.iter().filter(|row| row.bounds.height == high);
    let (at, top) = whole
        .find_map(|row| Some((row.id.strip_prefix("gallery.item.")?, row.bounds.y)))
        .expect("a whole row");
    at.parse::<f64>().expect("a number") * high - top
}

/// Two fingers pushed the list by 40 pixels in 40 ms, and rested before they left.
fn pushed(rested: Duration) -> (Harness<Gallery>, f64) {
    let mut app = gallery();
    let start = scrolled(&app);
    app.flick("gallery.list", (0.0, 40.0), rested);
    assert_eq!(scrolled(&app), start + 40.0, "it follows the fingers");
    (app, start + 40.0)
}

#[test]
fn what_two_fingers_push_goes_on_and_comes_to_rest() {
    let (mut app, pushed_to) = pushed(Duration::ZERO);
    app.pass(Duration::from_millis(100));
    let first = scrolled(&app) - pushed_to;
    app.pass(Duration::from_millis(100));
    let second = scrolled(&app) - pushed_to - first;
    assert!(first > second && second > 0.0, "{first} and then {second}");
    app.pass(Duration::from_secs(2));
    let end = scrolled(&app);
    // 32 pixels in 40 ms, and that for a quarter of a second, but for the last few that nobody would see.
    let far = end - pushed_to;
    assert!((190.0..=200.0).contains(&far), "{far}");
    let views = app.counts();
    app.pass(Duration::from_secs(5));
    assert_eq!((scrolled(&app), app.counts()), (end, views));
}

#[test]
fn a_push_goes_as_far_if_one_finger_leaves_a_little_later() {
    let far = |rested: u64| {
        let (mut app, _) = pushed(Duration::from_millis(rested));
        app.pass(Duration::from_secs(2));
        scrolled(&app)
    };
    assert_eq!(far(0), far(40));
}

#[test]
fn fingers_that_rest_before_they_leave_push_nothing() {
    let (mut app, there) = pushed(Duration::from_millis(150));
    app.pass(Duration::from_secs(1));
    assert_eq!(scrolled(&app), there);
    // Neither does a wheel, however fast.
    app.scroll("gallery.list", 54.0);
    app.pass(Duration::from_secs(1));
    assert_eq!(scrolled(&app), there + 54.0);
}

#[test]
fn a_touch_holds_what_glides() {
    type Touch = fn(&mut Harness<Gallery>);
    let touches: [(&str, Touch); 4] = [
        ("resting fingers", Harness::rest_fingers),
        ("a click", |app| {
            app.press_button(MouseButton::Left);
            app.release_button(MouseButton::Left);
        }),
        ("a key", |app| app.press("Shift+F1")),
        ("the wheel", |app| app.scroll("gallery.list", 0.0)),
    ];
    for (what, touch) in touches {
        let (mut app, _) = pushed(Duration::ZERO);
        app.pass(Duration::from_millis(50));
        let there = scrolled(&app);
        touch(&mut app);
        app.pass(Duration::from_secs(1));
        assert_eq!(scrolled(&app), there, "{what}");
    }
}

#[test]
fn what_glides_stops_at_the_end() {
    let start = scrolled(&gallery());
    let (mut app, _) = pushed(Duration::ZERO);
    app.pass(Duration::from_secs(2));
    app.flick("gallery.list", (0.0, -100.0), Duration::ZERO);
    app.pass(Duration::from_secs(2));
    assert_eq!(scrolled(&app), start);
    let views = app.counts();
    app.pass(Duration::from_secs(5));
    assert_eq!(app.counts(), views);
}

#[test]
fn a_menu_bar_works_with_the_pointer() {
    let mut app = gallery();
    app.click("gallery.menu.edit");
    assert!(app.has("gallery.copy"));
    // With one menu open, the others open under the pointer.
    app.hover("gallery.menu.file");
    assert!(app.has("gallery.new") && !app.has("gallery.copy"));
    app.click("gallery.menu.file");
    assert!(!app.has("gallery.new"), "a second click closes it");
    // Press, pull to an item, let go.
    app.hover("gallery.menu.edit");
    app.press_button(MouseButton::Left);
    app.hover("gallery.copy");
    app.release_button(MouseButton::Left);
    assert_eq!(clicks(&app), "1 clicks");
    assert!(!app.has("gallery.copy"));
}

#[test]
fn a_menu_bar_works_with_keys() {
    let mut app = gallery();
    app.tap_alt();
    assert!(app.has("gallery.new"));
    app.tap_alt();
    assert!(app.open_menu().is_empty(), "the way in is also the way out");
    app.press("F10");
    assert!(app.has("gallery.new"));
    app.press("Right");
    assert!(app.has("gallery.copy"));
    app.press("Left");
    app.press("Left");
    assert!(app.has("gallery.software"), "it goes around");
    app.press("Right");
    // The first letter goes to an item, here to the one with a menu behind it.
    app.press("Down");
    app.press("Down");
    app.press("Right");
    assert!(app.has("gallery.recent.1"));
    app.press("Down");
    app.press("Return");
    assert_eq!(clicks(&app), "1 clicks");
    assert!(app.open_menu().is_empty());
}

#[test]
fn what_is_off_in_a_menu_is_skipped_and_its_keys_do_nothing() {
    let mut app = gallery();
    app.click("gallery.menu.edit");
    app.click("gallery.cut");
    assert!(app.has("gallery.cut"), "the menu stays");
    app.press("Down");
    assert!(app.node("gallery.copy").selected);
    app.press("Esc");
    app.press("Alt+X");
    assert_eq!(clicks(&app), "0 clicks");
    app.press("Alt+C");
    assert_eq!(clicks(&app), "1 clicks");
}

#[test]
fn a_check_mark_in_a_menu_follows_the_state() {
    let mut app = gallery();
    app.click("gallery.menu.edit");
    assert_eq!(app.node("gallery.wrap").checked, Some(true));
    assert_eq!(app.node("gallery.wrap").role, "menu-item-check-box");
    app.click("gallery.wrap");
    app.click("gallery.menu.edit");
    assert_eq!(app.node("gallery.wrap").checked, Some(false));
}

#[test]
fn a_click_elsewhere_only_closes_the_menu() {
    let mut app = gallery();
    app.click("gallery.menu.file");
    app.click("gallery.icon");
    assert_eq!(clicks(&app), "0 clicks");
    assert!(app.open_menu().is_empty());
    app.click("gallery.icon");
    assert_eq!(clicks(&app), "1 clicks");
}

#[test]
fn a_box_can_be_pulled_and_escape_puts_it_back() {
    let mut app = gallery();
    let place = |app: &Harness<Gallery>| {
        let bounds = app.node("gallery.pull").bounds;
        (bounds.x, bounds.y)
    };
    let before = place(&app);
    app.hover("gallery.pull");
    app.press_button(MouseButton::Left);
    app.move_to(300.0, 290.0);
    let there = place(&app);
    assert_ne!(there, before);
    app.release_button(MouseButton::Left);
    assert_eq!(place(&app), there);

    app.hover("gallery.pull");
    app.press_button(MouseButton::Left);
    app.move_to(400.0, 290.0);
    assert_ne!(place(&app), there);
    app.press("Esc");
    assert_eq!(place(&app), there);
}

#[test]
fn long_names_are_shortened_where_it_hurts_least() {
    let app = gallery();
    // The tree has all of it, whatever fits.
    assert!(app.node("gallery.file").name.ends_with("2026-12-24.blend"));
    assert!(app.node("gallery.long").bounds.width <= 640.0);
}

mod own_window {
    use doma_desktop::ToCompositor;

    use super::*;

    struct Plain;

    impl App for Plain {
        type Msg = ();

        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Plain", 300.0, 200.0).min_size(300.0, 200.0)]
        }

        fn view(&self, _: &str, _: &ViewCx) -> View {
            column([
                menu_bar([
                    Menu::new(
                        "plain.menu.file",
                        "File",
                        [MenuItem::new("plain.window.minimize", "Minimize")
                            .keys("Alt+M")
                            .does(WindowAction::Minimize)],
                    ),
                    Menu::help("plain"),
                ]),
                button("plain.raise", "Raise"),
            ])
        }

        fn event(&mut self, event: Event, cx: &mut Cx<()>) {
            assert!(!event.id.starts_with("plain.window"), "{event:?}");
            if event.what == What::Activate {
                cx.raise("main");
            }
        }
    }

    fn names(app: &Harness<Plain>) -> Vec<String> {
        app.open_menu().into_iter().map(|item| item.text).collect()
    }

    #[test]
    fn an_item_does_something_to_the_window_without_the_app() {
        let mut app = Harness::new(
            AppInfo {
                id: "plain",
                name: "Plain",
            },
            |_, _| Plain,
        );
        app.click("plain.menu.help");
        assert_eq!(names(&app), ["About Doma"]);
        app.press("Esc");
        app.press("Alt+M");
        let minimize = ToCompositor::OwnWindow {
            window: "main".into(),
            action: WindowAction::Minimize,
        };
        assert_eq!(std::mem::take(&mut app.told_desktop), [minimize]);
        app.activate_window("main");
        app.click("plain.raise");
        assert_eq!(app.told_desktop.len(), 1);
    }
}

#[test]
fn typing_in_the_main_menu_goes_to_the_app() {
    struct Bar(Vec<String>);
    impl App for Bar {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Bar", 300.0, 60.0).min_size(300.0, 60.0)]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            column([
                tool("bar.start", "doma").words("Doma").only_drop(),
                label("bar.heard", self.0.join(", ")),
            ])
        }
        fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
            vec![
                MenuItem::stripe("Doma", "1.0"),
                MenuItem::new("bar.settings", "Control Panel")
                    .icon("settings")
                    .big(),
            ]
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            if let What::Key(press) = event.what {
                self.0
                    .push(format!("{} {}", event.id, press.text.unwrap_or_default()));
            }
        }
    }
    let info = AppInfo {
        id: "bar",
        name: "Bar",
    };
    let mut app = Harness::new(info, |_, _| Bar(Vec::new()));
    app.click("bar.start");
    assert!(app.node("bar.settings").bounds.height > 30.0);
    app.press("s");
    assert!(!app.has("bar.settings"));
    assert_eq!(app.node("bar.heard").name, "bar.start s");
}

#[test]
fn a_window_can_lose_the_keyboard_to_another_program() {
    let mut app = gallery();
    app.leave_window("controls");
    // The gallery shows the last event.
    let tree = format!("{:?}", app.tree_of("controls"));
    assert!(tree.contains("Active(false)"), "the app is told");
}

#[test]
fn a_row_can_be_shown_in_a_window_that_only_opens_now() {
    struct Late(bool);
    impl App for Late {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            let mut windows =
                vec![WindowSpec::new("main", "Main", 200.0, 100.0).min_size(200.0, 100.0)];
            windows.extend(
                self.0
                    .then(|| WindowSpec::new("late", "Late", 200.0, 200.0).min_size(200.0, 200.0)),
            );
            windows
        }
        fn view(&self, window: &str, cx: &ViewCx) -> View {
            match window {
                "late" => List::new("late.list", 1000).show(cx, |at| {
                    row([text(at.to_string())]).id(format!("late.{at}"))
                }),
                _ => button("late.open", "Open"),
            }
        }
        fn event(&mut self, event: Event, cx: &mut Cx<()>) {
            if event.what == What::Activate {
                self.0 = true;
                cx.reveal("late", "late.list", 500);
            }
        }
    }
    let info = AppInfo {
        id: "late",
        name: "Late",
    };
    let mut app = Harness::new(info, |_, _| Late(false));
    app.click("late.open");
    app.activate_window("late");
    assert!(app.has("late.500"));
}

#[test]
fn places_in_a_bar_count_from_its_content_and_not_from_its_shadow() {
    struct Dock(usize);
    impl App for Dock {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            let bar = Bar {
                name: "taskbar".into(),
                sides: [true, true, false, false],
                margins: [Len::Px(4.0); 4],
                ..Bar::default()
            };
            vec![WindowSpec::bar("dock", bar, Extent::FitHeight(164.0))]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            column([button("dock.more", "More").with_menu()])
                .children((0..self.0).map(|_| text("Row").height(20.0)))
                .surface(Part::Taskbar)
        }
        fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
            vec![MenuItem::new("dock.item", "Item")]
        }
        fn event(&mut self, event: Event, cx: &mut Cx<()>) {
            if event.id == "dock.more" {
                self.0 += 1;
                cx.open_menu("dock", "dock.more");
            }
        }
    }
    let info = AppInfo {
        id: "dock",
        name: "Dock",
    };
    let mut app = Harness::new(info, |_, _| Dock(1));
    let before = app.node("dock.more").bounds;
    assert!(before.x < 4.0 && before.y < 4.0, "{before:?}");
    app.click("dock.more");
    assert_eq!(app.node("dock.more").bounds, before);
    assert!(app.has("dock.item"));
    app.click("dock.item");
}

#[test]
fn a_popup_is_a_part_of_the_window_it_hangs_on() {
    #[derive(Default)]
    struct Volume {
        open: bool,
        used: u32,
    }
    impl App for Volume {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            let mut windows =
                vec![WindowSpec::new("main", "Main", 300.0, 200.0).min_size(300.0, 200.0)];
            if self.open {
                windows.push(WindowSpec::popup(
                    "level",
                    "main",
                    "volume.open",
                    Extent::Fit,
                ));
            }
            windows
        }
        fn view(&self, window: &str, _: &ViewCx) -> View {
            match window {
                "level" => column([button("volume.less", self.used.to_string())]).padding(10.0),
                _ => column([button("volume.open", "Volume")]).padding(20.0),
            }
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            match (event.id.as_str(), event.what) {
                ("volume.open", What::Activate) => self.open = true,
                ("volume.less", What::Activate) => self.used += 1,
                ("", What::Close) if event.window == "level" => self.open = false,
                _ => {}
            }
        }
    }
    let info = AppInfo {
        id: "volume",
        name: "Volume",
    };
    let mut app = Harness::new(info, |_, _| Volume::default());
    app.click("volume.open");
    fn find<'a>(
        node: &'a doma_screens::protocol::Node,
        id: &str,
    ) -> Option<&'a doma_screens::protocol::Node> {
        if node.id == id {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, id))
    }
    let tree = app.tree_of("main");
    let (above, below) = (find(&tree, "volume.open"), find(&tree, "volume.less"));
    let (above, below) = (above.unwrap().bounds, below.expect("the popup").bounds);
    assert!(
        below.y >= above.y + above.height,
        "below the button: {below:?}"
    );
    app.invoke("main", "volume.less", "click", None).unwrap();
    assert_eq!(app.tree_of("level").children[0].name, "1");
}

#[test]
fn an_idle_scroll_bar_can_go_away() {
    struct Pages(usize);
    impl App for Pages {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Pages", 300.0, 200.0).min_size(300.0, 200.0)]
        }
        fn view(&self, _: &str, cx: &ViewCx) -> View {
            List::new("pages.list", self.0)
                .show(cx, |at| {
                    row([text(at.to_string())]).id(format!("pages.{at}"))
                })
                .bar_when_needed()
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            if let What::Open(_) = event.what {
                self.0 += 100;
            }
        }
    }
    let info = AppInfo {
        id: "pages",
        name: "Pages",
    };
    let mut app = Harness::new(info, |_, _| Pages(3));
    assert_eq!(app.node("pages.1").bounds.width, 300.0);
    app.double_click("pages.1");
    let bar = f64::from(Look::built_in().size.scroll.width);
    assert_eq!(app.node("pages.1").bounds.width, 300.0 - bar);
    app.press("End");
    assert!(app.has("pages.102"));
}

#[test]
fn a_click_hits_the_right_row_after_the_scale_changed() {
    let mut app = gallery();
    app.click("gallery.item.1");
    app.set_scale(1.5);
    app.click("gallery.item.6");
    assert_eq!(selected(&app), ["Item 6"]);
    let row = app.node("gallery.item.6").bounds;
    let list = app.node("gallery.list").bounds;
    app.move_to(row.x + 20.0, row.y + 5.0);
    app.press_button(MouseButton::Left);
    app.release_button(MouseButton::Left);
    assert_eq!(selected(&app), ["Item 6"], "{row:?} in {list:?}");
}

#[test]
fn the_keyboard_waits_for_a_control_that_is_still_turned_off() {
    #[derive(Default)]
    struct Wifi {
        on: bool,
        asked: bool,
    }
    impl App for Wifi {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Wi-Fi", 300.0, 200.0).min_size(300.0, 200.0)]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            column([
                button("wifi.other", "Other"),
                button("wifi.join", "Join").disabled(!self.on),
            ])
        }
        fn event(&mut self, event: Event, cx: &mut Cx<()>) {
            if event.id == "wifi.other" && !self.asked {
                self.asked = true;
                cx.focus("main", "wifi.join");
                cx.after(Duration::from_secs(1), ());
            }
        }
        fn message(&mut self, (): (), _: &mut Cx<()>) {
            self.on = true;
        }
    }
    let info = AppInfo {
        id: "wifi",
        name: "Wi-Fi",
    };
    for goes_elsewhere in [false, true] {
        let mut app = Harness::new(info, |_, _| Wifi::default());
        app.click("wifi.other");
        assert!(!app.node("wifi.join").focused);
        if goes_elsewhere {
            app.click("wifi.other");
        }
        app.pass(Duration::from_secs(2));
        assert_eq!(app.node("wifi.join").focused, !goes_elsewhere);
    }
}

#[test]
fn the_pointer_may_cross_other_lines_on_its_way_to_a_submenu() {
    struct Bar;
    impl App for Bar {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Bar", 300.0, 60.0).min_size(300.0, 60.0)]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            tool("bar.start", "doma").words("Start").only_drop()
        }
        fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
            let folder = |name: &str| {
                let app = |n: i32| MenuItem::new(format!("bar.{name}.{n}"), format!("App {n}"));
                MenuItem::submenu(format!("bar.{name}"), name, (0..8).map(app))
            };
            ["games", "office", "work"].map(folder).to_vec()
        }
        fn event(&mut self, _: Event, _: &mut Cx<()>) {}
    }
    let info = AppInfo {
        id: "bar",
        name: "Bar",
    };
    let mut app = Harness::new(info, |_, _| Bar);
    app.click("bar.start");
    app.point_at("bar.games", 0.4, 0.5);
    let (from, to) = (app.node("bar.games").bounds, app.node("bar.games.7").bounds);
    let start = (from.x + from.width * 0.4, from.y + from.height * 0.5);
    let end = (to.x + 5.0, to.y + 5.0);
    let way = |app: &mut Harness<Bar>, steps: i32| {
        for step in 1..=steps {
            let part = f64::from(step) / 40.0;
            let at = |from: f64, to: f64| from + (to - from) * part;
            app.move_to(at(start.0, end.0), at(start.1, end.1));
            app.pass(Duration::from_millis(10));
        }
    };
    way(&mut app, 40);
    assert!(app.node("bar.games.7").selected, "it got there");
    // Whoever stops on the way means the line that is there.
    app.point_at("bar.games", 0.4, 0.5);
    way(&mut app, 7);
    assert!(app.has("bar.games.7") && !app.node("bar.office").selected);
    app.pass(Duration::from_millis(300));
    assert!(app.has("bar.office.7") && app.node("bar.office").selected);
    // Straight down, nobody has to wait.
    app.point_at("bar.work", 0.4, 0.5);
    assert!(app.has("bar.work.7"));
}

/// What a right-click on a line of a menu opens, at any depth and also with keys.
#[test]
fn a_line_of_a_menu_has_more_behind_a_right_click() {
    type Heard = Rc<RefCell<Vec<String>>>;
    struct Bar(Heard, bool);
    impl App for Bar {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Bar", 300.0, 60.0).min_size(300.0, 60.0)]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            tool("bar.start", "doma").words("Start").only_drop()
        }
        fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
            let blender = MenuItem::new("bar.blender", "Blender").more([
                MenuItem::new("bar.open", "Open").bold(),
                MenuItem::submenu("bar.move", "Move to", [MenuItem::new("bar.work", "Work")]),
            ]);
            // The app may have something new to say while the menus are open.
            let extra = self.1.then(|| MenuItem::new("bar.new", "New"));
            let lines = [blender, MenuItem::new("bar.plain", "Plain")];
            vec![MenuItem::submenu(
                "bar.apps",
                "Programs",
                extra.into_iter().chain(lines),
            )]
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            if event.what == What::Activate {
                self.0.borrow_mut().push(event.id);
            }
        }
        fn message(&mut self, (): (), _: &mut Cx<()>) {
            self.1 = true;
        }
    }
    let info = AppInfo {
        id: "bar",
        name: "Bar",
    };
    let heard = Heard::default();
    let sender = Rc::new(RefCell::new(None));
    let (says, tells) = (heard.clone(), sender.clone());
    let mut app = Harness::new(info, move |_, cx| {
        *tells.borrow_mut() = Some(cx.sender());
        Bar(says.clone(), false)
    });
    let ids = |app: &Harness<Bar>| -> Vec<String> {
        app.open_menu().into_iter().map(|item| item.id).collect()
    };
    app.click("bar.start");
    app.click("bar.apps");
    app.right_click("bar.blender");
    assert_eq!(ids(&app), ["bar.open", "bar.move"]);
    // It stays while the menu that it hangs on changes.
    sender.take().unwrap().send(());
    app.wait();
    assert!(app.has("bar.new"));
    assert_eq!(ids(&app), ["bar.open", "bar.move"]);
    app.click("bar.move");
    app.click("bar.work");
    assert!(ids(&app).is_empty());
    // Where there is no more, it is a click like any other.
    app.click("bar.start");
    app.click("bar.apps");
    app.right_click("bar.plain");
    assert_eq!(*heard.borrow(), ["bar.work", "bar.plain"]);

    app.click("bar.start");
    for key in ["Down", "Right", "Down", "menu"] {
        app.press(key);
    }
    assert_eq!(ids(&app), ["bar.open", "bar.move"]);
    app.press("Escape");
    assert_eq!(ids(&app), ["bar.new", "bar.blender", "bar.plain"]);
    app.press("Shift+F10");
    app.press("Return");
    assert_eq!(heard.borrow().last().unwrap(), "bar.open");
}

#[test]
fn a_split_button_has_one_face_and_a_separate_menu_for_pointer_keyboard_and_automation() {
    struct Sample(String);
    impl App for Sample {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Sample", 360., 150.)]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            column([
                split_button("save", "Save").first_focus(),
                label("result", self.0.as_str()),
                split_button("disabled", "Disabled").disabled(true),
            ])
            .align(Align::Start)
        }
        fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
            assert_eq!(id, "save");
            vec![MenuItem::new("copy", "Save a copy")]
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            if matches!(event.what, What::Activate) {
                self.0.push_str(&event.id);
            }
        }
    }
    for scale in [1., 1.5, 2.] {
        let mut app = Harness::with(APP, scale, Default::default(), vec![], |_, _| {
            Sample(String::new())
        });
        app.click("save");
        assert_eq!(app.node("result").name, "save");
        app.point_at("save", 0.95, 0.5);
        app.press_button(MouseButton::Left);
        app.release_button(MouseButton::Left);
        assert!(app.has("copy"));
        app.click("copy");
        assert_eq!(app.node("result").name, "savecopy");
        app.press("Down");
        assert!(app.has("copy"));
        app.press("Escape");
        app.press("Space");
        assert_eq!(app.node("result").name, "savecopysave");
        app.invoke("main", "save", "show-menu", None).unwrap();
        assert!(app.has("copy"));
        app.press("Escape");
        assert!(app.invoke("main", "disabled", "show-menu", None).is_err());
        assert!(!app.has("copy"));
    }
}
