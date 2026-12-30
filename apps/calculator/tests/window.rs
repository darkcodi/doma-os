//! The window without a display: every key by a click and by the keyboard. The toolkit looks for mistakes in the layout of
//! whatever shows here, at every scale.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-calculator --test window` writes a picture of it.

use doma_calculator::model::{Button, Operation};
use doma_calculator::{APP, CalculatorApp, MAIN, id_of};
use doma_numbers::Notation;
use doma_toolkit::*;
use serde_json::{Value as Json, json};
use std::time::Duration;

fn start(notation: Notation, choices: Json) -> Harness<CalculatorApp> {
    Harness::with_preferences(
        APP,
        1.0,
        Json::Null,
        Vec::new(),
        choices,
        move |start, cx| CalculatorApp::with(notation, start, cx),
    )
}

/// What the app finds if somebody has turned it on.
fn grouped() -> Json {
    json!({ "digit-grouping": true })
}

fn calculator() -> Harness<CalculatorApp> {
    start(Notation::Point, json!({}))
}

fn shows(app: &Harness<CalculatorApp>) -> String {
    app.node("calculator.display").value.unwrap_or_default()
}

/// Every button, its key, and what shows after `6 + 4`, `MS` and this button.
const BUTTONS: [(Button, &str, &str); 27] = [
    (Button::Digit(0), "0", "0"),
    (Button::Digit(1), "1", "1"),
    (Button::Digit(2), "2", "2"),
    (Button::Digit(3), "3", "3"),
    (Button::Digit(4), "4", "4"),
    (Button::Digit(5), "5", "5"),
    (Button::Digit(6), "6", "6"),
    (Button::Digit(7), "7", "7"),
    (Button::Digit(8), "8", "8"),
    (Button::Digit(9), "9", "9"),
    (Button::Point, ".", "0."),
    (Button::Sign, "F9", "-4"),
    (Button::Do(Operation::Add), "Plus", "10"),
    (Button::Do(Operation::Subtract), "-", "10"),
    (Button::Do(Operation::Multiply), "*", "10"),
    (Button::Do(Operation::Divide), "/", "10"),
    (Button::Equals, "Return", "10"),
    (Button::Percent, "%", "0.24"),
    (Button::Root, "@", "2"),
    (Button::Reciprocal, "r", "0.25"),
    (Button::Backspace, "Backspace", "4"),
    (Button::ClearEntry, "Delete", "0"),
    (Button::Clear, "Escape", "0"),
    (Button::MemoryClear, "Ctrl+L", "4"),
    (Button::MemoryRecall, "Ctrl+R", "4"),
    (Button::MemoryStore, "Ctrl+M", "4"),
    (Button::MemoryAdd, "Ctrl+P", "4"),
];

#[test]
fn every_key_works_by_click_and_by_keyboard() {
    let mut clicked = calculator();
    let mut pressed = calculator();
    for (button, keys, shown) in BUTTONS {
        for app in [&mut clicked, &mut pressed] {
            app.press("Escape");
            app.press("Ctrl+L");
            app.type_text("6+4");
            app.press("Ctrl+M");
        }
        clicked.click(id_of(button));
        pressed.press(keys);
        assert_eq!(shows(&clicked), shown, "{button:?} by click");
        assert_eq!(shows(&pressed), shown, "{button:?} by {keys}");
        let memory = |app: &Harness<CalculatorApp>| app.node("calculator.memory").value;
        assert_eq!(memory(&clicked), memory(&pressed), "{button:?}");
        let name = clicked.node(id_of(button)).name;
        assert!(!name.is_empty(), "{button:?} has a name");
    }
}

#[test]
fn a_key_presses_its_button_for_a_moment() {
    let mut app = calculator();
    app.press("5");
    app.press("5");
    let down = app.picture();
    app.pass(Duration::from_millis(100));
    let up = app.picture();
    let node = app.node("calculator.5").bounds;
    let mut different = (0..down.height).flat_map(|y| (0..down.width).map(move |x| (x, y)));
    assert_ne!(down.pixels, up.pixels, "it goes down and comes up");
    assert!(
        different.all(|(x, y)| {
            let (across, below) = (f64::from(x) - node.x, f64::from(y) - node.y);
            let inside = (0.0..node.width).contains(&across) && (0.0..node.height).contains(&below);
            inside || down.pixel(x, y) == up.pixel(x, y)
        }),
        "and nothing else"
    );

    // Then nothing happens any more.
    let before = app.counts();
    app.pass(Duration::from_secs(60));
    assert_eq!(app.counts(), before);
}

#[test]
fn return_is_for_the_sum_wherever_the_keyboard_is() {
    let mut app = calculator();
    app.click("calculator.7");
    app.type_text("+1\n");
    assert_eq!(shows(&app), "8", "after a click on 7");
    // Who goes from button to button uses them with the space bar.
    while !app.node("calculator.7").focused {
        app.press("Tab");
    }
    app.press("Space");
    app.type_text("+2\n");
    assert_eq!(shows(&app), "9");
}

#[test]
fn the_memory_shows_that_there_is_something() {
    let mut app = calculator();
    assert_eq!(app.node("calculator.memory").value.as_deref(), Some(""));
    let empty = app.picture();
    app.type_text("7");
    app.press("Ctrl+M");
    app.press("Escape");
    app.pass(Duration::from_secs(1));
    assert_eq!(app.node("calculator.memory").value.as_deref(), Some("7"));
    assert_ne!(app.picture().pixels, empty.pixels, "an M");
    app.press("Ctrl+L");
    app.pass(Duration::from_secs(1));
    assert_eq!(app.picture().pixels, empty.pixels);
}

#[test]
fn copying_and_pasting() {
    let mut app = calculator();
    app.click("calculator.menu.view");
    app.click("calculator.digit-grouping");
    app.type_text("1234.5*1000=");
    assert_eq!(shows(&app), "1,234,500");
    app.press("Ctrl+C");
    assert_eq!(app.clipboard(), "1234500");

    *app.clipboard() = " 1,234.50 ".into();
    app.press("Escape");
    app.press("Ctrl+V");
    assert_eq!(shows(&app), "1,234.5");
    *app.clipboard() = "twelve".into();
    app.press("Ctrl+V");
    assert_eq!(shows(&app), "1,234.5");

    // The same with the menu, and the one of a right click.
    *app.clipboard() = "7".into();
    app.click("calculator.menu.edit");
    app.click("calculator.paste");
    assert_eq!(shows(&app), "7");
    app.right_click("calculator.display");
    app.click("calculator.copy");
    assert_eq!(app.clipboard(), "7");

    app.type_text("/0=");
    assert_eq!(shows(&app), "Cannot divide by zero");
    app.click("calculator.menu.edit");
    assert!(app.node("calculator.copy").disabled, "that is no number");
    app.press("Escape");
    app.press("Escape");
    assert_eq!(shows(&app), "0");
}

#[test]
fn only_digit_grouping_is_remembered() {
    let mut app = calculator();
    app.restart_with(json!({"app": grouped()}));
    assert_eq!(app.preferences(), json!({"digit-grouping": false}));
    app.click("calculator.menu.view");
    app.click("calculator.digit-grouping");
    app.type_text("5000");
    app.press("Ctrl+M");
    assert_eq!(app.preferences(), grouped());
    assert!(app.saved()["app"].is_null());
    app.restart();
    assert_eq!(shows(&app), "0");
    assert_eq!(app.node("calculator.memory").value.as_deref(), Some(""));
    app.type_text("5000");
    assert_eq!(shows(&app), "5,000");
    app.set_preferences(json!({}));
    assert_eq!(shows(&app), "5000");
    app.set_preferences(grouped());
    assert_eq!(shows(&app), "5,000");
}

#[test]
fn the_decimal_sign_is_the_one_of_the_region() {
    let mut app = start(Notation::Comma, grouped());
    app.type_text("1234.5");
    assert_eq!(shows(&app), "1.234,5");
    app.press("Escape");
    app.click("calculator.point");
    app.type_text("5+0,25=");
    assert_eq!(shows(&app), "0,75");
}

#[test]
fn the_longest_numbers_fit() {
    let mut app = start(Notation::Point, grouped());
    app.type_text(&"8".repeat(32));
    app.press("F9");
    assert_eq!(shows(&app).len(), 1 + 32 + 10);
    all_of_it_shows(&mut app);
    let small = format!("-8.{}e-9999", "8".repeat(31));
    *app.clipboard() = small.clone();
    app.press("Ctrl+V");
    assert_eq!(shows(&app), small);
    all_of_it_shows(&mut app);
    app.press("Escape");
    app.type_text("5");
    app.press("F9");
    app.press("@");
    assert!(shows(&app).starts_with("Cannot take"));
    all_of_it_shows(&mut app);
}

/// The number ends at the right, so there is white before its first sign.
fn all_of_it_shows(app: &mut Harness<CalculatorApp>) {
    let room = app.node("calculator.display").bounds;
    for scale in [1.0, 1.25, 1.5, 2.0] {
        app.set_scale(scale);
        let picture = app.picture();
        let place = |far: f64| (far * f64::from(scale)).round() as u32;
        let edge = place(room.x + 2.0) + 1;
        let white = picture.pixel(edge, place(room.y + 4.0));
        for y in place(room.y + 4.0)..place(room.y + room.height - 4.0) {
            for x in edge..edge + 2 {
                assert_eq!(picture.pixel(x, y), white, "at {scale}, {x}, {y}");
            }
        }
    }
    app.set_scale(1.0);
}

#[test]
fn the_window_keeps_its_size() {
    let mut app = start(Notation::Point, grouped());
    let size = app.size_of(MAIN);
    assert!(app.windows().iter().all(|window| !window.resizable));
    app.type_text(&"8".repeat(32));
    app.press("Ctrl+M");
    assert_eq!(app.size_of(MAIN), size);
}

#[test]
fn pictures() {
    let Some(folder) = std::env::var_os("DOMA_PICTURES") else {
        return;
    };
    let mut app = start(Notation::Point, grouped());
    app.type_text("1234567.89*2=");
    app.press("Ctrl+M");
    app.pass(Duration::from_secs(1));
    for scale in [1.0, 1.25, 1.5, 2.0] {
        app.set_scale(scale);
        let name = format!("calculator-{}.png", (scale * 100.0) as u32);
        app.save_picture(std::path::Path::new(&folder).join(name))
            .expect("written");
    }
    app.set_scale(1.0);
    app.press("Escape");
    app.type_text(&"8".repeat(32));
    app.press("F9");
    app.save_picture(std::path::Path::new(&folder).join("calculator-long.png"))
        .expect("written");
}
