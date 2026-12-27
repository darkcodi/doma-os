//! The lock screen as somebody in front of it sees it: keys, clicks and words. Its checker is `fake-checker`.

use doma_desktop::{LockState, ToProgram};
use doma_lock::app::{INFO, LockScreen, Msg, Start};
use doma_lock::card::{CHECKING, TOO_LONG, WRONG};
use doma_lock::checker::Program;
use doma_lock::person::Person;
use doma_lock::sleep::Sleep;
use doma_toolkit::{Harness, Key, KeyPress, Mods, Sender};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

const WINDOW: &str = "lock@HEADLESS-1";

struct Screen {
    app: Harness<LockScreen>,
    /// For what comes from outside, such as sleep.
    sender: Rc<RefCell<Option<Sender<Msg>>>>,
}

impl Screen {
    fn with(keyboard: &[&str], checker: Result<Program, String>) -> Screen {
        let mut screen = Screen::before_it_knows(keyboard, checker);
        screen.says(LockState::Locked);
        screen
    }

    fn before_it_knows(keyboard: &[&str], checker: Result<Program, String>) -> Screen {
        let sender = Rc::new(RefCell::new(None));
        let give = sender.clone();
        let app = Harness::new(INFO, move |_, cx| {
            *give.borrow_mut() = Some(cx.sender());
            let start = Start {
                person: Person::new("ana", Some("Ana")),
                computer: Some("desktop".into()),
                version: "Version 1.0".into(),
                checker: checker.clone(),
                hears_system: false,
            };
            LockScreen::start(start, cx)
        });
        let mut screen = Screen { app, sender };
        screen.app.set_displays(&["HEADLESS-1"]);
        screen.app.resize(WINDOW, 1440.0, 900.0);
        screen.app.set_keyboard_layouts(keyboard);
        screen
    }

    fn new() -> Screen {
        Screen::with(&["English (US)"], Ok(fake()))
    }

    fn enter(&mut self, password: &str) {
        self.app.type_text(password);
        self.app.press("Return");
    }

    fn message(&mut self) -> String {
        if self.app.has("lock.message") {
            self.app.node("lock.message").name
        } else {
            String::new()
        }
    }

    fn until(&mut self, message: &str) {
        let what = format!("the message \"{message}\"");
        self.app.wait_until(&what, |app| {
            app.has("lock.message") && app.node("lock.message").name == message
        });
    }

    fn send(&mut self, message: Msg) {
        self.sender.borrow().as_ref().unwrap().send(message);
        self.app.settle();
    }

    /// The compositor says what it shows.
    fn says(&mut self, state: LockState) {
        self.app.from_desktop(&ToProgram::Lock { state });
    }

    fn nobody_is_there(&mut self, picture: bool, displays_off: bool) {
        self.app.from_desktop(&ToProgram::Away {
            picture,
            displays_off,
        });
    }

    fn is_open(&self) -> bool {
        self.app.windows().is_empty()
    }
}

fn fake() -> Program {
    let test = std::env::current_exe().unwrap();
    let mut folders = test.ancestors();
    folders
        .find_map(|folder| Some(folder.join("examples/fake-checker")).filter(|path| path.exists()))
        .map(Program::new)
        .expect("the example fake-checker is built")
}

#[test]
fn typing_and_return_is_all_it_takes() {
    let mut screen = Screen::new();
    assert_eq!(screen.app.node("lock.who").value.as_deref(), Some("Ana"));
    assert_eq!(screen.app.node("lock.clock").name, "14:05");
    assert_eq!(screen.app.node("lock.date").name, "Thursday, 24 December");
    assert!(screen.app.node("lock.password").focused);
    screen.enter("late");
    assert_eq!(screen.message(), CHECKING);
    screen.until(WRONG);
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

#[test]
fn a_wrong_password_leaves_it_locked_and_the_field_ready() {
    let mut screen = Screen::new();
    screen.app.type_text("late");
    screen.app.click("lock.unlock");
    assert!(screen.app.node("lock.unlock").disabled);
    screen.until(WRONG);
    assert!(!screen.is_open());
    assert_eq!(
        screen.app.node("lock.message").value.as_deref(),
        Some("wrong")
    );
    let field = screen.app.node("lock.password");
    assert!(field.focused && !field.disabled, "typing goes on at once");
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

/// The no takes a while, and whoever has seen the typo doesn't wait for it.
#[test]
fn the_next_password_can_be_typed_while_one_is_checked() {
    let mut screen = Screen::new();
    screen.app.type_text("late");
    screen.app.click("lock.unlock");
    screen.app.type_text("amb");
    assert_eq!(screen.message(), CHECKING);
    screen.until(WRONG);
    screen.enter("er");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());

    // With `Return` behind it, nothing is left to press.
    let mut screen = Screen::new();
    screen.enter("late");
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

/// Neither the tree nor the saved state may hold it. Both leave the program.
#[test]
fn a_password_is_nowhere_to_be_read() {
    let mut screen = Screen::new();
    screen.app.type_text("hunter2");
    let tree = serde_json::to_string(&screen.app.tree()).unwrap();
    assert!(!tree.contains("hunter2") && tree.contains("password-input"));
    assert_eq!(screen.app.node("lock.password").value, None);
    let saved = screen.app.saved().to_string();
    assert!(!saved.contains("hunter2"), "{saved}");
}

/// The clipboard belongs to the session, and whoever stands here may not.
#[test]
fn the_clipboard_stays_out_of_reach() {
    let mut screen = Screen::new();
    screen.app.clipboard().push_str("code");
    for keys in ["Ctrl+V", "Shift+Insert", "Menu", "Ctrl+C", "Ctrl+A"] {
        screen.app.press(keys);
        assert!(screen.app.open_menu().is_empty(), "{keys}");
    }
    assert_eq!(*screen.app.clipboard(), "code");
    screen.enter("ember");
    screen.until(WRONG);
}

#[test]
fn a_second_question_shows_what_is_typed() {
    let mut screen = Screen::new();
    screen.enter("code");
    screen.app.wait_until("the question", |app| {
        app.node("lock.password").name == "Verification code"
    });
    screen.app.type_text("123");
    assert_eq!(
        screen.app.node("lock.password").value.as_deref(),
        Some("123")
    );
    screen.app.press("Escape");
    assert_eq!(screen.app.node("lock.password").name, "Password");
    assert_eq!(screen.app.node("lock.password").value, None);
    assert!(!screen.is_open());
}

#[test]
fn a_checker_that_never_answers_doesnt_keep_the_owner_out() {
    let mut screen = Screen::new();
    screen.enter("never");
    // The time begins once more when the checker says that it is there, whenever that is.
    screen.app.wait_until("the end of the patience", |app| {
        app.pass(Duration::from_secs(61));
        app.node("lock.message").name == TOO_LONG
    });
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

#[test]
fn a_missing_checker_says_so() {
    let mut screen = Screen::with(&["German"], Err("There is no checker.".into()));
    screen.enter("amber");
    assert_eq!(screen.message(), "There is no checker.");
    assert!(!screen.is_open());
}

#[test]
fn sleep_empties_the_field_and_waking_up_shows_the_right_time() {
    let mut screen = Screen::new();
    screen.enter("late");
    screen.send(Msg::Sleep(Sleep::Coming));
    assert_eq!(screen.message(), "");
    screen.send(Msg::Sleep(Sleep::Over));
    assert!(!screen.is_open());
    assert!(screen.app.node("lock.password").focused);
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

#[test]
fn the_clock_goes_on_and_nothing_else_wakes_up() {
    let mut screen = Screen::new();
    let before = screen.app.counts();
    screen.app.pass(Duration::from_secs(59));
    assert_eq!(screen.app.counts().frames, before.frames);
    screen.app.pass(Duration::from_secs(2));
    assert_eq!(screen.app.node("lock.clock").name, "14:06");
    assert_eq!(screen.app.counts().frames, before.frames + 1);
    assert_eq!(screen.app.repaint(WINDOW).1, 0);
}

#[test]
fn every_display_is_covered() {
    let mut screen = Screen::new();
    screen.app.set_displays(&["HEADLESS-1", "HEADLESS-2"]);
    assert_eq!(screen.app.windows().len(), 2);
    let has = |screen: &Screen, window: &str, id: &str| {
        let tree = serde_json::to_string(&screen.app.tree_of(window)).unwrap();
        tree.contains(id)
    };
    let other = "lock@HEADLESS-2";
    screen.app.activate_window(WINDOW);
    assert!(has(&screen, WINDOW, "lock.password") && !has(&screen, other, "lock.password"));
    assert!(has(&screen, other, "lock.cover"));
    // The window follows the keyboard, with what was typed.
    screen.app.type_text("amb");
    screen.app.activate_window(other);
    assert!(has(&screen, other, "lock.password") && !has(&screen, WINDOW, "lock.password"));
    screen.enter("er");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

#[test]
fn caps_lock_and_the_layout_show_as_soon_as_they_change() {
    let mut screen = Screen::with(&["English (US)", "German"], Ok(fake()));
    assert!(!screen.app.has("lock.caps-lock"));
    screen.app.set_keyboard(true, 1);
    assert_eq!(screen.app.node("lock.caps-lock").name, "Caps Lock is on");
    assert_eq!(screen.app.node("lock.keyboard").name, "German");
    screen.app.set_keyboard(false, 0);
    assert!(!screen.app.has("lock.caps-lock"));
}

#[test]
fn the_layout_goes_on_to_the_next_one() {
    let mut screen = Screen::new();
    screen.app.click("lock.keyboard");
    let told = serde_json::to_string(&screen.app.told_desktop).unwrap();
    assert!(!told.contains("set-layout"), "with one there is no choice");
    let mut screen = Screen::with(&["English (US)", "German"], Ok(fake()));
    let told = |screen: &Screen| serde_json::to_string(&screen.app.told_desktop).unwrap();
    assert_eq!(screen.app.node("lock.keyboard").name, "English (US)");
    screen.app.click("lock.keyboard");
    assert!(told(&screen).ends_with(r#"{"type":"set-layout","layout":1}]"#));
    screen.app.set_keyboard(false, 1);
    assert_eq!(screen.app.node("lock.keyboard").name, "German");
    screen.app.click("lock.keyboard");
    assert!(told(&screen).ends_with(r#"{"type":"set-layout","layout":0}]"#));
    // Typing goes on in the field, without a click.
    assert!(screen.app.node("lock.password").focused);
}

#[test]
fn while_nobody_is_there_the_picture_lies_over_the_dialog() {
    let mut screen = Screen::new();
    assert!(!screen.app.has("lock.picture"));
    let dialog = screen.app.picture_of(WINDOW);
    screen.nobody_is_there(true, false);
    assert_eq!(screen.app.node("lock.picture").name, "14:05");
    let picture = screen.app.picture_of(WINDOW);
    assert_ne!(picture, dialog);
    // Whoever types blind has typed the password.
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());

    // Before a password is needed it looks the same, and it doesn't open by itself.
    let mut screen = Screen::new();
    screen.says(LockState::Picture);
    assert_eq!(screen.app.picture_of(WINDOW), picture);
    screen.says(LockState::Covered);
    assert_eq!(screen.app.picture_of(WINDOW), dialog);
    assert!(!screen.is_open());
}

/// The dialog for a moment, and then the picture, would look like a mistake.
#[test]
fn before_it_knows_what_to_show_it_is_only_blue() {
    let mut screen = Screen::new();
    screen.says(LockState::Picture);
    let mut early = Screen::before_it_knows(&["English (US)"], Ok(fake()));
    assert!(!early.app.has("lock.picture"));
    let blue = early.app.picture_of(WINDOW);
    early.says(LockState::Locked);
    assert_ne!(early.app.picture_of(WINDOW), blue);
}

#[test]
fn a_clock_that_nobody_sees_stands_still() {
    let mut screen = Screen::new();
    screen.nobody_is_there(true, true);
    screen.app.pass(Duration::from_secs(60 * 10));
    assert_eq!(screen.app.node("lock.picture").name, "14:05");
    screen.nobody_is_there(false, false);
    assert_eq!(screen.app.node("lock.clock").name, "14:15");
    screen.app.pass(Duration::from_secs(61));
    assert_eq!(screen.app.node("lock.clock").name, "14:16");
}

/// Pictures to look at: `DOMA_PICTURES=folder cargo test -p doma-lock --test screen pictures`.
#[test]
fn pictures() {
    let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) else {
        return;
    };
    let mut screen = Screen::with(&["English (US)", "German"], Ok(fake()));
    let save = |screen: &mut Screen, name: &str| {
        let path = folder.join(format!("lock-{name}.png"));
        screen.app.save_picture(path).unwrap();
    };
    save(&mut screen, "empty");
    screen.nobody_is_there(true, false);
    save(&mut screen, "picture");
    screen.nobody_is_there(false, false);
    screen.app.type_text("late");
    screen.app.set_keyboard(true, 1);
    save(&mut screen, "typed");
    screen.app.press("Return");
    save(&mut screen, "checking");
    screen.until(WRONG);
    save(&mut screen, "wrong-caps-lock");
    screen.app.set_keyboard(false, 0);
    screen.enter("late");
    screen.app.type_text("amb");
    save(&mut screen, "typed-ahead");
    screen.app.press("Escape");
    screen.enter("late");
    screen.until(WRONG);
    save(&mut screen, "wrong");
    screen.enter("reason");
    screen.until("The account is locked for 10 minutes.");
    screen.enter("code");
    screen.app.wait_until("the question", |app| {
        app.node("lock.password").name == "Verification code"
    });
    screen.app.type_text("123");
    save(&mut screen, "code");
    press_the_power_button(&mut screen);
    save(&mut screen, "power-button");
    screen.send(Msg::Stays(String::new()));
    save(&mut screen, "power-button-stays");
}

fn press_the_power_button(screen: &mut Screen) {
    let button = Key::Other(doma_lock::power::BUTTON);
    screen.app.press_key(&KeyPress::new(button, Mods::NONE));
}

#[test]
fn the_power_button_asks_and_says_nothing_private() {
    let mut screen = Screen::new();
    screen.app.type_text("am");
    press_the_power_button(&mut screen);
    assert!(!screen.app.has("lock.password"));
    // A second press, or `Return`, turns nothing off.
    press_the_power_button(&mut screen);
    assert!(screen.app.has("lock.leave.shut-down"));
    screen.app.press("Return");
    assert!(!screen.app.has("lock.leave"));
    // The password goes on where it was.
    screen.enter("ber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());

    let mut screen = Screen::new();
    press_the_power_button(&mut screen);
    // What is in the way may be somebody's file.
    screen.send(Msg::Stays(
        "Text Editor asks to wait: diary.txt isn't saved".into(),
    ));
    let shown = format!("{:?}", screen.app.tree());
    assert!(shown.contains("The computer stays on"), "{shown}");
    assert!(!shown.contains("diary"), "{shown}");
    screen.app.press("Escape");
    assert!(screen.app.has("lock.password"));
    // The button has woken the computer, and that is all it was for.
    screen.send(Msg::Sleep(Sleep::Over));
    press_the_power_button(&mut screen);
    assert!(screen.app.has("lock.password"));
    screen.app.pass(Duration::from_secs(3));
    press_the_power_button(&mut screen);
    assert!(!screen.app.has("lock.password"));
}
