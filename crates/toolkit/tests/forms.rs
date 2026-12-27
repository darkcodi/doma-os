//! Check boxes, choices, sliders, forms and dialogs: by pointer, by keyboard, for tests and turned off.

#[path = "gallery/forms.rs"]
mod forms;

use std::{cell::RefCell, rc::Rc, time::Duration};

use doma_toolkit::*;
use forms::{Forms, Msg};

const APP: AppInfo = AppInfo {
    id: "forms",
    name: "Forms",
};

/// The page, with a way to read what the app was told.
struct Heard {
    forms: Forms,
    heard: Rc<RefCell<Vec<String>>>,
}

impl App for Heard {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        self.forms.windows()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        self.forms.view(window, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        self.forms.event(&event, cx);
        self.heard.borrow_mut().append(&mut self.forms.heard);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        self.forms.message(message, cx);
    }
}

fn page() -> (Harness<Heard>, impl Fn() -> Vec<String>) {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let own = heard.clone();
    let app = Harness::new(APP, move |_, _| Heard {
        forms: Forms::in_window("forms"),
        heard: own.clone(),
    });
    // What the window itself is told, such as that it became active, is no matter here.
    let take = move || {
        let all = std::mem::take(&mut *heard.borrow_mut());
        all.into_iter()
            .filter(|line| !line.starts_with(' '))
            .collect()
    };
    (app, take)
}

#[test]
fn a_check_box_changes_when_the_app_says_so() {
    let (mut app, heard) = page();
    let share = app.node("forms.share");
    assert_eq!(
        (share.role.as_str(), share.checked),
        ("check-box", Some(false))
    );
    assert_eq!(share.name, "thinkpad  Arrives when it gets the changes");
    app.click("forms.share");
    assert_eq!(heard(), ["forms.share Change(Bool(true))"]);
    assert_eq!(app.node("forms.share").checked, Some(true));
    app.click("forms.share");
    assert_eq!(app.node("forms.share").checked, Some(false));
}

#[test]
fn space_uses_a_check_box_and_return_leaves_it_to_the_dialog() {
    let (mut app, heard) = page();
    assert_eq!(app.node("forms.wifi").role, "switch");
    assert!(app.node("forms.wifi").focused);
    app.press("Space");
    assert_eq!(app.node("forms.wifi").checked, Some(false));
    app.press("Return");
    assert_eq!(app.node("forms.wifi").checked, Some(false));
    assert_eq!(heard().len(), 1);
}

#[test]
fn what_is_turned_off_does_nothing() {
    let (mut app, heard) = page();
    for id in ["forms.never", "forms.lonely", "forms.off"] {
        assert!(app.node(id).disabled, "{id}");
        app.click(id);
    }
    assert_eq!(heard(), Vec::<String>::new());
}

#[test]
fn arrows_go_through_radio_buttons_and_choose() {
    let (mut app, heard) = page();
    app.click("forms.light.warm");
    assert_eq!(heard(), Vec::<String>::new(), "it was chosen already");
    app.press("Right");
    assert_eq!(heard(), ["forms.light.warmer Change(Bool(true))"]);
    assert!(app.node("forms.light.warmer").focused);
    assert_eq!(app.node("forms.light.warmer").checked, Some(true));
    assert_eq!(app.node("forms.light.warm").checked, Some(false));
    app.press("Down");
    assert_eq!(
        app.node("forms.light.off").checked,
        Some(true),
        "it goes round"
    );
    app.press("Up");
    assert_eq!(app.node("forms.light.warmer").checked, Some(true));
}

#[test]
fn a_drop_down_opens_its_menu_and_chooses() {
    let (mut app, heard) = page();
    let rate = app.node("forms.rate");
    assert_eq!(
        (
            rate.role.as_str(),
            rate.name.as_str(),
            rate.value.as_deref()
        ),
        ("combo-box", "Rate", Some("144 Hz"))
    );
    assert_eq!(rate.expanded, Some(false));
    app.click("forms.rate");
    assert_eq!(app.node("forms.rate").expanded, Some(true));
    let menu = app.open_menu();
    assert_eq!(
        menu.iter().map(|item| item.checked).collect::<Vec<_>>(),
        [Some(false), Some(false), Some(true)]
    );
    app.click("forms.rate.0");
    assert_eq!(heard(), ["forms.rate Change(Choice(0))"]);
    assert_eq!(app.node("forms.rate").value.as_deref(), Some("60 Hz"));
    assert!(app.open_menu().is_empty());
}

#[test]
fn a_drop_down_works_by_keyboard() {
    let (mut app, heard) = page();
    app.invoke("forms", "forms.rate", "focus", None).unwrap();
    app.press("Alt+Down");
    // The list begins at what is chosen.
    app.press("Up");
    app.press("Return");
    assert_eq!(heard(), ["forms.rate Change(Choice(1))"]);
    // Closing it changes nothing, and typing goes to the next one that begins so.
    app.press("Space");
    app.press("Esc");
    app.type_text("6");
    assert_eq!(heard(), ["forms.rate Change(Choice(0))"]);
}

#[test]
fn a_test_can_choose_by_name() {
    let (mut app, heard) = page();
    app.invoke("forms", "forms.app", "set-value", Some("Terminal"))
        .unwrap();
    assert_eq!(heard(), ["forms.app Change(Choice(1))"]);
    assert_eq!(app.node("forms.app").value.as_deref(), Some("Terminal"));
    let off = app.invoke("forms", "forms.app", "set-value", Some("Blender"));
    assert_eq!(off.unwrap_err().code, "disabled");
    let unknown = app.invoke("forms", "forms.app", "set-value", Some("Nothing"));
    assert_eq!(unknown.unwrap_err().code, "not-found");
}

#[test]
fn a_menu_is_as_wide_as_its_drop_down() {
    let (mut app, _) = page();
    app.click("forms.app");
    let menu = app.node("forms.app.0").bounds;
    let own = app.node("forms.app").bounds;
    assert!(menu.width + 10.0 >= own.width, "{menu:?} {own:?}");
}

/// More choices than a display is high, as with the apps for a shortcut in Control Panel.
struct Many(usize);

impl App for Many {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("many", "Many", 300.0, 200.0).min_size(300.0, 200.0)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        let choices = (0..60).map(|at| format!("Choice {at}"));
        column([drop_down("many", Some(self.0), choices).name("Many")])
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        if let What::Change(Value::Choice(at)) = event.what {
            self.0 = at;
        }
    }
}

#[test]
fn a_menu_longer_than_the_display_scrolls() {
    let mut app = Harness::new(APP, |_, _| Many(50));
    let shows = |app: &Harness<Many>, id: &str| app.node(id).bounds.height > 15.0;
    app.click("many");
    assert!(shows(&app, "many.50"), "it opens where the choice is");
    assert!(!shows(&app, "many.0"));

    app.hover("many.50");
    app.scroll("many.50", -5000.0);
    assert!(shows(&app, "many.0") && !shows(&app, "many.50"));
    app.click("many.3");
    assert_eq!(app.node("many").value.as_deref(), Some("Choice 3"));

    app.press("Space");
    assert!(shows(&app, "many.3"));
    app.press("End");
    assert!(shows(&app, "many.59"), "the keyboard takes the menu along");
    app.press("Up");
    app.press("Return");
    assert_eq!(app.node("many").value.as_deref(), Some("Choice 58"));

    app.click("many");
    if let Ok(folder) = std::env::var("DOMA_PICTURES") {
        app.save_picture(std::path::Path::new(&folder).join("long.png"))
            .unwrap();
    }
}

#[test]
fn a_slider_follows_the_pointer() {
    let (mut app, heard) = page();
    app.point_at("forms.volume", 0.75, 0.5);
    app.press_button(MouseButton::Left);
    app.point_at("forms.volume", 2.0, 0.5);
    app.release_button(MouseButton::Left);
    let heard = heard();
    assert_eq!(heard.len(), 3, "{heard:?}");
    assert_eq!(heard[1], "forms.volume Change(Number(1.0))");
    assert_eq!(heard[2], "forms.volume Submit");
    assert_eq!(app.node("forms.volume").value.as_deref(), Some("1"));
}

#[test]
fn taking_the_knob_beside_its_middle_does_not_move_it() {
    let (mut app, heard) = page();
    let own = app.node("forms.speed").bounds;
    app.point_at("forms.speed", 0.5 + 3.0 / own.width, 0.5);
    app.press_button(MouseButton::Left);
    app.release_button(MouseButton::Left);
    assert_eq!(heard(), ["forms.speed Submit"]);
}

#[test]
fn a_slider_works_by_keyboard_and_by_value() {
    let (mut app, heard) = page();
    app.invoke("forms", "forms.speed", "focus", None).unwrap();
    app.press("Right");
    assert_eq!(app.node("forms.speed").value.as_deref(), Some("6"));
    app.press("End");
    app.press("End");
    assert_eq!(
        heard(),
        [
            "forms.speed Change(Number(6.0))",
            "forms.speed Submit",
            "forms.speed Change(Number(9.0))",
            "forms.speed Submit",
        ]
    );
    app.invoke("forms", "forms.speed", "set-value", Some("2.4"))
        .unwrap();
    assert_eq!(app.node("forms.speed").value.as_deref(), Some("2"));
    assert!(
        app.invoke("forms", "forms.speed", "set-value", Some("fast"))
            .is_err()
    );
}

#[test]
fn labels_name_their_controls() {
    let (app, _) = page();
    assert_eq!(app.node("forms.resolution").name, "Resolution");
    assert_eq!(app.node("forms.volume").name, "Volume");
    let progress = app.node("forms.progress");
    assert_eq!(
        (
            progress.role.as_str(),
            progress.name.as_str(),
            progress.value.as_deref()
        ),
        ("progress-indicator", "Building", Some("42 %"))
    );
}

#[test]
fn controls_of_a_form_line_up() {
    let (app, _) = page();
    let left = |id: &str| app.node(id).bounds.x;
    assert_eq!(left("forms.resolution"), left("forms.app"));
    assert_eq!(left("forms.volume"), left("forms.progress"));
}

#[test]
fn a_question_answers_to_return_and_escape() {
    let (mut app, heard) = page();
    app.click("forms.ask");
    assert_eq!(app.active_window(), "forms.question");
    assert_eq!(app.node("forms.question").role, "alert-dialog");
    assert_eq!(
        app.node("forms.question.question").name,
        "Delete “studio-notes.txt” for good?"
    );
    heard();
    app.press("Return");
    assert_eq!(heard(), ["forms.question.delete Activate"]);
    assert_eq!(app.active_window(), "forms");
    app.click("forms.ask");
    heard();
    app.press("Esc");
    assert_eq!(heard(), ["forms.question.cancel Activate"]);
    app.click("forms.ask");
    app.close("forms.question");
    assert_eq!(app.windows().len(), 2);
}

#[test]
fn a_countdown_answers_by_itself() {
    let (mut app, _) = page();
    app.click("forms.try");
    let left = |app: &Harness<Heard>| app.node("forms.trial.more").name;
    assert_eq!(left(&app), "The previous one returns in 15 seconds.");
    for _ in 0..14 {
        app.pass(Duration::from_secs(1));
    }
    assert_eq!(left(&app), "The previous one returns in 1 second.");
    assert_eq!(app.node("forms.trial.left").value.as_deref(), Some("1"));
    app.pass(Duration::from_secs(1));
    assert_eq!(app.windows().len(), 2);
}

#[test]
fn tabs_change_the_page_by_pointer_and_keyboard() {
    let (mut app, heard) = page();
    app.activate_window("arranged");
    let first = app.node("forms.tabs.0");
    assert_eq!((first.role.as_str(), first.selected), ("tab", true));
    app.click("forms.tabs.1");
    assert_eq!(heard(), ["forms.tabs Change(Choice(1))"]);
    assert!(app.node("forms.tabs.1").selected);
    assert_eq!(app.node("forms.tabs.page").name, "Second");
    // The one that is turned off is left out, and after the last comes the first.
    app.press("Right");
    assert!(app.node("forms.tabs.3").focused);
    app.press("Right");
    assert!(app.node("forms.tabs.0").focused);
    assert_eq!(
        heard(),
        [
            "forms.tabs Change(Choice(3))",
            "forms.tabs Change(Choice(0))"
        ]
    );
}

#[test]
fn a_splitter_gives_room_and_stops_at_its_limits() {
    let (mut app, heard) = page();
    app.activate_window("arranged");
    let width = |app: &Harness<Heard>| app.node("forms.empty").bounds.width;
    assert_eq!(width(&app), 140.0);
    let bar = app.node("forms.split").bounds;
    app.point_at("forms.split", 0.5, 0.5);
    app.press_button(MouseButton::Left);
    app.move_to(bar.x + bar.width / 2.0 + 30.0, bar.y + 20.0);
    assert_eq!(width(&app), 170.0);
    app.move_to(bar.x + 400.0, bar.y + 20.0);
    app.release_button(MouseButton::Left);
    assert_eq!(width(&app), 220.0);
    heard();
    app.press("Left");
    assert_eq!(heard(), ["forms.split Change(Number(202.0))"]);
    app.press("Home");
    assert_eq!(width(&app), 90.0);
}

#[test]
fn a_tooltip_shows_when_the_pointer_rests() {
    let (mut app, heard) = page();
    app.activate_window("arranged");
    let tip = |app: &Harness<Heard>| {
        let tree = app.tree_of("arranged");
        let tip = tree.children.iter().find(|node| node.role == "tooltip");
        tip.map(|node| (node.name.clone(), node.bounds))
    };
    app.hover("forms.again");
    app.pass(Duration::from_millis(300));
    assert!(tip(&app).is_none(), "too early");
    app.pass(Duration::from_millis(400));
    let (words, place) = tip(&app).expect("a tooltip");
    assert_eq!(words, "Reads the list once more");
    let own = app.node("forms.again").bounds;
    assert!(place.y >= own.y + own.height, "{place:?} {own:?}");
    assert_eq!(app.active_window(), "arranged");
    // A click puts it away, and it stays away while the pointer does.
    app.press_button(MouseButton::Left);
    assert!(tip(&app).is_none());
    app.release_button(MouseButton::Left);
    app.pass(Duration::from_secs(5));
    assert!(tip(&app).is_none());
    assert_eq!(heard(), ["forms.again Activate"]);
    app.hover("forms.split");
    app.hover("forms.again");
    app.pass(Duration::from_secs(1));
    assert!(tip(&app).is_some());
    app.hover("forms.split");
    assert!(tip(&app).is_none());
}

/// Where a page says something else about its left half than about its right one.
struct Halves {
    right: bool,
}

impl App for Halves {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("halves", "Halves", 300.0, 200.0)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        let (x, words) = if self.right {
            (150, "Right")
        } else {
            (0, "Left")
        };
        let page = button("halves.page", "Page").height(150.0).width(300.0);
        page.tooltip_of(Rect::new(x, 20, 150, 10), words)
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        self.right |= event.what == What::Activate;
    }
}

#[test]
fn a_tooltip_follows_what_it_is_about() {
    let info = AppInfo {
        id: "halves",
        name: "Halves",
    };
    let mut app = Harness::new(info, |_, _| Halves { right: false });
    let tip = |app: &Harness<Halves>| {
        let tree = app.tree();
        let tip = tree.children.iter().find(|node| node.role == "tooltip");
        tip.map(|node| (node.name.clone(), node.bounds.x, node.bounds.y))
    };
    app.hover("halves.page");
    app.pass(Duration::from_secs(1));
    let (words, _, y) = tip(&app).expect("a tooltip");
    assert_eq!(words, "Left");
    assert!(
        (30.0..50.0).contains(&y),
        "below the part and not below all of it: {y}"
    );
    // The pointer stays, and something else is there.
    app.click("halves.page");
    assert_eq!(tip(&app), None);
    app.pass(Duration::from_secs(1));
    let (words, x, _) = tip(&app).expect("another tooltip");
    assert_eq!(words, "Right");
    assert!(x >= 150.0, "{x}");
}

#[test]
fn only_what_changed_is_painted() {
    let (mut app, _) = page();
    app.picture();
    app.click("forms.share");
    app.click("forms.light.off");
    app.press("Right");
    app.invoke("forms", "forms.volume", "set-value", Some("0.8"))
        .unwrap();
    app.picture();
    assert!(app.repaint("forms").1 <= 2);
}

#[test]
fn everything_has_a_name_and_a_role() {
    fn walk(node: &doma_screens::protocol::Node) {
        if !node.actions.is_empty() {
            assert!(!node.id.is_empty(), "no ID: {node:?}");
            assert!(!node.role.is_empty(), "no role: {}", node.id);
            assert!(!node.name.is_empty(), "no name: {}", node.id);
        }
        node.children.iter().for_each(walk);
    }
    let (mut app, _) = page();
    walk(&app.tree());
    walk(&app.tree_of("arranged"));
    app.click("forms.try");
    walk(&app.tree());
}

#[test]
fn pictures_for_the_eye() {
    let Ok(folder) = std::env::var("DOMA_PICTURES") else {
        return;
    };
    let folder = std::path::Path::new(&folder);
    let (mut app, _) = page();
    app.save_picture(folder.join("forms.png")).unwrap();
    app.click("forms.rate");
    app.save_picture(folder.join("forms-menu.png")).unwrap();
    app.press("Esc");
    app.press("Tab");
    app.save_picture(folder.join("forms-focus.png")).unwrap();
    app.click("forms.ask");
    app.save_picture(folder.join("forms-question.png")).unwrap();
    app.press("Esc");
    app.click("forms.try");
    app.save_picture(folder.join("forms-trial.png")).unwrap();
    app.activate_window("arranged");
    app.hover("forms.again");
    app.pass(Duration::from_secs(1));
    app.save_picture(folder.join("arranged.png")).unwrap();
}
