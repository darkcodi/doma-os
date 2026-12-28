//! The greeter as somebody in front of it sees it: keys, clicks and words. Its login service is the one in `common`.

mod common;

use doma_greeter::app::{GreeterScreen, INFO, Msg, Start};
use doma_greeter::greetd::Greetd;
use doma_greeter::greeter::STARTING;
use doma_lock::card::{CHECKING, WRONG};
use doma_lock::known::Known;
use doma_lock::person::Person;
use doma_lock::sleep::Sleep;
use doma_profile::Portrait;
use doma_toolkit::{Harness, Key, KeyPress, Kind, Mods, Sender};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const ONE: &[&str] = &["English (US)"];
const TWO: &[&str] = &["English (US)", "German"];

struct Screen {
    app: Harness<GreeterScreen>,
    sender: Rc<RefCell<Option<Sender<Msg>>>>,
    asked: common::Asked,
    folder: tempfile::TempDir,
}

impl Screen {
    fn with(people: &'static [&'static str], keyboard: &[&str]) -> Screen {
        let people = people.iter().map(|name| {
            // Who has chosen one is up to the test.
            let picture = (*name == "Ana Sommer").then_some(Portrait::SailingBoat.into());
            Person::new(&name.to_lowercase(), Some(name)).with_picture(picture)
        });
        Screen::of(people.collect(), keyboard)
    }

    fn of(people: Vec<Person>, keyboard: &[&str]) -> Screen {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("greetd.sock");
        let ready = folder.path().join("ready");
        let asked = common::serve(&socket).unwrap();
        let sender = Rc::new(RefCell::new(None));
        let give = sender.clone();
        let app = Harness::new(INFO, move |_, cx| {
            *give.borrow_mut() = Some(cx.sender());
            let start = Start {
                people: people.clone(),
                computer: Some("desktop".into()),
                version: "Version 1.0".into(),
                service: Greetd::new(Some(socket.clone())),
                hears_sleep: false,
                ready: Some(ready.clone()),
            };
            GreeterScreen::start(start, cx)
        });
        let mut screen = Screen {
            app,
            sender,
            asked,
            folder,
        };
        screen.app.resize("greeter", 1440.0, 900.0);
        screen.app.set_keyboard_layouts(keyboard);
        screen
    }

    fn new() -> Screen {
        Screen::with(&["Ana"], ONE)
    }

    fn enter(&mut self, password: &str) {
        self.app.type_text(password);
        self.app.press("Return");
    }

    fn message(&mut self) -> String {
        if self.app.has("greeter.message") {
            self.app.node("greeter.message").name
        } else {
            String::new()
        }
    }

    fn until(&mut self, message: &str) {
        let what = format!("the message \"{message}\"");
        self.app.wait_until(&what, |app| {
            app.has("greeter.message") && app.node("greeter.message").name == message
        });
    }

    fn send(&mut self, message: Msg) {
        self.sender.borrow().as_ref().unwrap().send(message);
        self.app.settle();
    }
}

#[test]
fn typing_and_return_is_all_it_takes() {
    let mut screen = Screen::new();
    let who = screen.app.node("greeter.who");
    assert_eq!((&*who.name, who.value.as_deref()), ("Name", Some("Ana")));
    assert_eq!(screen.app.node("greeter.computer").name, "desktop");
    assert!(screen.app.node("greeter.password").focused);
    screen.enter("late");
    assert_eq!(screen.message(), CHECKING);
    assert!(screen.app.node("greeter.sign-in").disabled);
    screen.until(WRONG);
    screen.enter("amber");
    screen
        .app
        .wait_until("the greeter ends", |app| app.has_quit());
    assert_eq!(screen.message(), STARTING);
    assert!(screen.app.node("greeter.password").disabled);
    let asked = screen.asked.lock().unwrap();
    assert_eq!(asked[1]["username"], "ana");
    assert_eq!(asked.last().unwrap()["type"], "start_session");
}

#[test]
fn a_wrong_password_can_be_corrected() {
    let mut screen = Screen::new();
    screen.enter("ember");
    screen.until(WRONG);
    assert!(screen.app.node("greeter.password").focused);
    assert!(!screen.app.has_quit());
    screen.enter("amber");
    screen
        .app
        .wait_until("the greeter ends", |app| app.has_quit());
}

/// The no takes a while, and whoever has seen the typo doesn't wait for it.
#[test]
fn the_next_password_can_be_typed_while_one_is_checked() {
    let mut screen = Screen::new();
    screen.app.type_text("late");
    screen.app.click("greeter.sign-in");
    screen.app.type_text("amb");
    assert_eq!(screen.message(), CHECKING);
    screen.until(WRONG);
    screen.enter("ex");
    screen.enter("amber");
    screen
        .app
        .wait_until("the greeter ends", |app| app.has_quit());
    let asked = screen.asked.lock().unwrap();
    let begun = asked.iter().filter(|line| line["type"] == "create_session");
    assert_eq!(begun.count(), 3, "every Return was one attempt");
}

#[test]
fn a_password_is_nowhere_to_be_read() {
    let mut screen = Screen::new();
    screen.app.type_text("hunter2");
    let tree = serde_json::to_string(&screen.app.tree()).unwrap();
    assert!(!tree.contains("hunter2") && tree.contains("password-input"));
    assert!(!screen.app.saved().to_string().contains("hunter2"));
}

#[test]
fn the_boot_hears_that_the_greeter_shows() {
    let mut screen = Screen::new();
    let ready: PathBuf = screen.folder.path().join("ready");
    screen.app.wait_until("the file", |_| ready.exists());
}

#[test]
fn several_people_are_a_choice() {
    let mut screen = Screen::with(&["Ana", "Bo"], ONE);
    let who = |screen: &Screen| screen.app.node("greeter.who").value;
    assert_eq!(who(&screen).as_deref(), Some("Ana"));
    screen.app.type_text("half");
    screen.app.click("greeter.who");
    assert_eq!(screen.app.open_menu().len(), 2);
    screen.app.press("Down");
    screen.app.press("Down");
    screen.app.press("Return");
    assert_eq!(who(&screen).as_deref(), Some("Bo"));
    assert!(screen.app.node("greeter.password").focused);
    screen.enter("amber");
    screen
        .app
        .wait_until("the greeter ends", |app| app.has_quit());
    assert_eq!(screen.asked.lock().unwrap()[1]["username"], "bo");
}

#[test]
fn a_computer_that_knows_nobody_asks_for_the_name() {
    let mut screen = Screen::with(&[], ONE);
    assert!(screen.app.node("greeter.account").focused);
    screen.app.type_text("ana");
    assert_eq!(
        screen.app.node("greeter.account").value.as_deref(),
        Some("ana")
    );
    screen.app.press("Tab");
    assert!(screen.app.node("greeter.password").focused);
    screen.enter("amber");
    screen
        .app
        .wait_until("the greeter ends", |app| app.has_quit());
    assert_eq!(screen.asked.lock().unwrap()[1]["username"], "ana");
}

#[test]
fn every_display_is_covered_and_one_has_the_field() {
    let mut screen = Screen::new();
    let mut line = serde_json::json!({"type": "displays", "list": [
        {"name": "Side", "x": 1440, "y": 0, "width": 1920, "height": 1200, "refresh": 60000},
        {"name": "Studio", "x": 0, "y": 0, "width": 1440, "height": 900, "refresh": 60000},
        {"name": "Off", "on": false, "x": 0, "y": 0, "width": 1, "height": 1, "refresh": 60000},
    ]});
    screen
        .app
        .from_desktop(&serde_json::from_value(line.clone()).unwrap());
    let keys: Vec<String> = screen
        .app
        .windows()
        .iter()
        .map(|spec| spec.key.clone())
        .collect();
    assert_eq!(keys, ["greeter@Studio", "greeter@Side"]);
    // The compositor only sees the names, and finds the controls by them.
    let names: Vec<String> = screen
        .app
        .windows()
        .iter()
        .filter_map(|spec| match &spec.kind {
            Kind::Bar(bar) => Some(bar.name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(names, keys);
    let tree = |window| serde_json::to_string(&screen.app.tree_of(window)).unwrap();
    assert!(tree("greeter@Studio").contains("greeter.password"));
    assert!(!tree("greeter@Side").contains("greeter.password"));
    assert!(tree("greeter@Side").contains("greeter.cover"));
    line["list"][0]["main"] = true.into();
    screen
        .app
        .from_desktop(&serde_json::from_value(line).unwrap());
    let tree = |window| serde_json::to_string(&screen.app.tree_of(window)).unwrap();
    assert!(!tree("greeter@Studio").contains("greeter.password"));
    assert!(tree("greeter@Side").contains("greeter.password"));
}

#[test]
fn the_layout_goes_on_to_the_next_one() {
    let mut screen = Screen::with(&["Ana"], TWO);
    screen.app.click("greeter.keyboard");
    let told = serde_json::to_string(&screen.app.told_desktop).unwrap();
    assert!(
        told.contains(r#"{"type":"set-layout","layout":1}"#),
        "{told}"
    );
}

#[test]
fn a_computer_that_stays_on_says_why() {
    let mut screen = Screen::new();
    screen.send(Msg::Stays("nobody asked".into()));
    assert_eq!(
        screen.message(),
        "",
        "without a click there is nothing to say"
    );
}

#[test]
fn sleep_empties_the_field() {
    let mut screen = Screen::new();
    screen.enter("late");
    screen.send(Msg::Sleep(Sleep::Coming));
    assert_eq!(screen.message(), "");
    screen.send(Msg::Sleep(Sleep::Over));
    screen.enter("amber");
    screen
        .app
        .wait_until("the greeter ends", |app| app.has_quit());
}

#[test]
fn a_picture_stands_beside_who_has_chosen_one() {
    let mut screen = Screen::with(&["Ana Sommer", "Bo"], TWO);
    assert_eq!(screen.app.node("greeter.picture-of").name, "Sailing boat");
    if let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) {
        let path = folder.join("greeter-with-a-picture.png");
        screen.app.save_picture(path).unwrap();
    }
    screen.app.click("greeter.who");
    screen.app.press("Down");
    screen.app.press("Return");
    assert!(!screen.app.has("greeter.picture-of"));
}

/// The greeter runs as another user and reads what the profile service has made of the photo: pixels, and no file of a camera.
#[test]
fn a_photo_from_the_folder_of_the_greeter_shows() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(folder.path().join(name), bytes).unwrap();
    let text = r#"{"version":1,"users":[{"name":"ana","full-name":"Ana Sommer","picture":"cat","photo":"1f"}],
        "keyboard":"us","language":"en_US.UTF-8"}"#;
    write("greeter.json", text.as_bytes());
    let who = |folder: &std::path::Path| Known::read(folder).everybody();
    write("photo", b"\x89PNG and then something hostile");
    assert_eq!(who(folder.path())[0].picture, Some(Portrait::Cat.into()));
    write("photo", &[200, 60, 40, 255].repeat(256 * 256));
    let mut screen = Screen::of(who(folder.path()), ONE);
    assert_eq!(screen.app.node("greeter.picture-of").name, "Photo");
    for scale in [2.0, 1.5, 1.0] {
        screen.app.set_scale(scale);
        let place = screen.app.node("greeter.picture-of").bounds;
        let at = |from: f64, long: f64| ((from + long / 2.0) * f64::from(scale)) as u32;
        let (x, y) = (at(place.x, place.width), at(place.y, place.height));
        let pixel = screen.app.picture().pixels[(y * screen.app.picture().width + x) as usize];
        assert_eq!(pixel, [200, 60, 40, 255], "{scale}");
    }
}

/// Pictures to look at: `DOMA_PICTURES=folder cargo test -p doma-greeter --test screen pictures`.
#[test]
fn pictures() {
    let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) else {
        return;
    };
    let save = |screen: &mut Screen, name: &str| {
        let path = folder.join(format!("greeter-{name}.png"));
        screen.app.save_picture(path).unwrap();
    };
    let mut screen = Screen::new();
    save(&mut screen, "empty");
    // As in the design.
    screen.app.type_text("workshop");
    save(&mut screen, "typed");
    let button = Key::Other(doma_lock::power::BUTTON);
    screen.app.press_key(&KeyPress::new(button, Mods::NONE));
    save(&mut screen, "power-button");
    screen.app.press("Escape");
    screen.app.press("Escape");
    screen.enter("ember");
    screen.until(WRONG);
    screen.app.set_keyboard(true, 0);
    save(&mut screen, "wrong");
    screen.enter("nosession");
    screen.until("Your session can't start: no such file.");
    screen.enter("vanish");
    screen.until("The sign-in service doesn't answer. Try again, or restart the computer.");
    save(&mut screen, "gone");

    let mut screen = Screen::with(&["Ana", "Bo"], TWO);
    screen.app.click("greeter.who");
    save(&mut screen, "several");
    let mut screen = Screen::with(&[], ONE);
    save(&mut screen, "nobody");
    let long = "Annegret Wilhelmine Theodora von Hohenstein-Rabenau";
    let mut screen = Screen::with(Box::leak(Box::new([long])), ONE);
    screen.app.type_text(&"x".repeat(100));
    save(&mut screen, "long");
    screen.app.resize("greeter", 1280.0, 720.0);
    save(&mut screen, "small");
    screen.app.resize("greeter", 640.0, 480.0);
    screen.app.set_scale(1.5);
    save(&mut screen, "scaled");
}

#[test]
fn the_power_button_asks_before_anybody_has_signed_in() {
    let mut screen = Screen::new();
    screen.app.type_text("amb");
    let press = KeyPress::new(Key::Other(doma_lock::power::BUTTON), Mods::NONE);
    // The second one comes from the same press on some laptops, and answers nothing.
    screen.app.press_key(&press);
    screen.app.press_key(&press);
    assert!(screen.app.node("greeter.leave.shut-down").focused);
    screen.app.press("Escape");
    // The password goes on where it was.
    screen.enter("er");
    screen
        .app
        .wait_until("the greeter ends", |app| app.has_quit());
}
