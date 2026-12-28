//! The lock screen as somebody in front of it sees it: keys, clicks and words. Its checker is `fake-checker`.

use doma_desktop::{LockState, ToCompositor, ToProgram};
use doma_lock::app::{INFO, LockScreen, Msg, Start};
use doma_lock::behind::Tries;
use doma_lock::card::{CHECKING, TOO_LONG, WRONG};
use doma_lock::checker::Program;
use doma_lock::clock::Clock;
use doma_lock::face::Face;
use doma_lock::person::Person;
use doma_lock::sleep::Sleep;
use doma_look::Picture;
use doma_profile::{Portrait, Scene, ScreenSaver};
use doma_toolkit::{
    App, Control, Cx, DrawCx, Event, Harness, Key, KeyPress, Kit, Mods, Sender, View, ViewCx,
    WindowSpec,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const WINDOW: &str = "lock@HEADLESS-1";

struct Screen {
    app: Harness<LockScreen>,
    /// For what comes from outside, such as sleep.
    sender: Rc<RefCell<Option<Sender<Msg>>>>,
}

impl Screen {
    fn with(keyboard: &[&str], checker: Result<Program, String>) -> Screen {
        let mut screen = Screen::before_it_knows(keyboard, checker, saver(Scene::DomaStreet));
        screen.says(LockState::Locked);
        // Somebody has pressed a key already.
        screen.nobody_is_there(false, false);
        screen
    }

    /// Somebody has just locked this session.
    fn showing(saver: ScreenSaver) -> Screen {
        let mut screen = Screen::before_it_knows(&["English (US)"], Ok(fake()), saver);
        screen.says(LockState::Locked);
        screen.nobody_is_there(true, false);
        screen
    }

    fn before_it_knows(
        keyboard: &[&str],
        checker: Result<Program, String>,
        saver: ScreenSaver,
    ) -> Screen {
        Screen::at_home(keyboard, checker, saver, "/nonexistent".as_ref())
    }

    fn at_home(
        keyboard: &[&str],
        checker: Result<Program, String>,
        saver: ScreenSaver,
        home: &Path,
    ) -> Screen {
        Screen::whole(
            Person::new("ana", Some("Ana")),
            keyboard,
            checker,
            saver,
            home,
        )
    }

    /// The dialog of this person.
    fn of(person: Person) -> Screen {
        let saver = ScreenSaver {
            shows: Scene::None,
            ..ScreenSaver::default()
        };
        let keyboard = ["English (US)"];
        let mut screen = Screen::whole(
            person,
            &keyboard,
            Ok(fake()),
            saver,
            "/nonexistent".as_ref(),
        );
        screen.says(LockState::Locked);
        screen.nobody_is_there(false, false);
        screen
    }

    fn whole(
        person: Person,
        keyboard: &[&str],
        checker: Result<Program, String>,
        saver: ScreenSaver,
        home: &Path,
    ) -> Screen {
        let home = home.to_owned();
        let sender = Rc::new(RefCell::new(None));
        let give = sender.clone();
        let app = Harness::new(INFO, move |_, cx| {
            *give.borrow_mut() = Some(cx.sender());
            let start = Start {
                person: person.clone(),
                computer: Some("desktop".into()),
                version: "Version 1.0".into(),
                checker: checker.clone(),
                hears_system: false,
                saver: Some(saver.clone()),
                home: home.clone(),
                tries: Tries::default(),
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
        self.away(picture, displays_off, false);
    }

    fn away(&mut self, picture: bool, displays_off: bool, unused: bool) {
        self.app.from_desktop(&ToProgram::Away {
            picture,
            displays_off,
            unused,
        });
    }

    /// What the compositor was told about the picture, the oldest first.
    fn told_about_picture(&self) -> Vec<bool> {
        let picture = |line: &ToCompositor| match line {
            ToCompositor::LockPicture { shows } => Some(*shows),
            _ => None,
        };
        self.app.told_desktop.iter().filter_map(picture).collect()
    }

    /// Waits until a drawing has this color at this place, for a display of 1280 x 720.
    fn until_color(&mut self, what: &str, (x, y): (u32, u32), color: [u8; 3]) {
        self.app.wait_until(what, |app| {
            let [r, g, b, _] = app.picture_of(WINDOW).pixel(x, y);
            let is = [r, g, b];
            is.iter()
                .zip(color)
                .all(|(is, wanted)| is.abs_diff(wanted) <= 14)
        });
    }

    /// Waits until there is light in this place, or none.
    fn until_lit(&mut self, what: &str, (x, y): (u32, u32), lit: bool) {
        self.app.wait_until(what, |app| {
            (app.picture_of(WINDOW).pixel(x, y)[0] > 200) == lit
        });
    }

    fn is_open(&self) -> bool {
        self.app.windows().is_empty()
    }
}

fn saver(shows: Scene) -> ScreenSaver {
    ScreenSaver {
        shows,
        ..ScreenSaver::default()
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
    // The other one has the picture and the time, which is in the dialog here.
    let behind = |window: &str| format!(r#""id":"lock.behind","role":"image","name":"{window}"#);
    assert!(has(&screen, other, &behind("14:05")) && has(&screen, WINDOW, &behind("")));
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
    let mut screen = Screen::with(&["English (US)"], Ok(fake()));
    assert!(!screen.app.has("lock.picture"));
    screen.nobody_is_there(true, false);
    assert_eq!(screen.app.node("lock.picture").name, "14:05");
    // Whoever types blind has typed the password.
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());

    // Before a password is needed it is the same picture, and it doesn't open by itself.
    let mut screen = Screen::showing(saver(Scene::Blue));
    let picture = screen.app.picture_of(WINDOW);
    let mut early = Screen::before_it_knows(&["English (US)"], Ok(fake()), saver(Scene::Blue));
    early.says(LockState::Picture);
    assert_eq!(early.app.picture_of(WINDOW), picture);
    early.nobody_is_there(true, false);
    early.says(LockState::Locked);
    assert_eq!(early.app.picture_of(WINDOW), picture);
    early.nobody_is_there(false, false);
    assert_ne!(early.app.picture_of(WINDOW), picture);
    assert!(early.app.has("lock.password") && !early.is_open());
}

/// The dialog for a moment, and then the picture, would look like a mistake.
#[test]
fn before_it_knows_what_to_show_it_is_only_blue() {
    let mut early =
        Screen::before_it_knows(&["English (US)"], Ok(fake()), saver(Scene::DomaStreet));
    let blue = early.app.picture_of(WINDOW);
    assert!(!early.app.has("lock.picture"));
    let one = blue.pixels[0];
    assert!(blue.pixels.iter().all(|pixel| *pixel == one));
    early.says(LockState::Locked);
    assert_eq!(
        early.app.picture_of(WINDOW),
        blue,
        "nobody has said whether somebody is there"
    );
    early.nobody_is_there(false, false);
    assert_ne!(early.app.picture_of(WINDOW), blue);
}

/// The street at night, with somebody who comes back.
#[test]
fn lights_go_on_in_your_houses_while_you_type() {
    const WALL: ((u32, u32), [u8; 3]) = ((280, 583), [39, 97, 166]);
    // At five past two, everything has moved aside by five pixels.
    const PANES: [(u32, u32); 4] = [(249, 567), (311, 531), (311, 566), (376, 561)];
    let mut screen = Screen::showing(saver(Scene::DomaStreet));
    screen.app.resize(WINDOW, 1280.0, 720.0);
    // The time is there before the picture is, and nothing waits for that.
    assert_eq!(screen.app.node("lock.picture").name, "14:05");
    screen.until_color("the street", WALL.0, WALL.1);
    screen.until_lit("nobody is at home", PANES[0], false);

    screen.nobody_is_there(false, false);
    assert!(!screen.app.has("lock.picture") && screen.app.node("lock.password").focused);
    for letter in ["l", "a", "t"] {
        screen.app.type_text(letter);
    }
    screen.until_lit("three letters", PANES[2], true);
    screen.until_lit("the last house is still dark", PANES[3], false);
    screen.app.type_text("e");
    screen.until_lit("four letters", PANES[3], true);
    screen.app.press("Return");
    // They stay on until somebody knows.
    screen.until_lit("it is checked", PANES[3], true);
    screen.until(WRONG);
    for pane in PANES {
        screen.until_lit("all of them are dark again", pane, false);
    }
}

#[test]
fn escape_and_a_pause_lead_back_to_the_picture_with_an_empty_field() {
    let mut screen = Screen::new();
    screen.app.type_text("amb");
    screen.app.press("Escape");
    assert_eq!(screen.told_about_picture(), [true]);
    screen.nobody_is_there(true, false);
    screen.nobody_is_there(false, false);
    screen.enter("amb");
    screen.until(WRONG);
    // The compositor says that nobody has been there for a while.
    screen.app.type_text("amb");
    press_the_power_button(&mut screen);
    screen.nobody_is_there(true, false);
    assert_eq!(screen.app.node("lock.picture").name, "14:05");
    screen.nobody_is_there(false, false);
    assert!(!screen.app.has("lock.message") && screen.app.node("lock.password").focused);
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

/// Nobody sees behind the picture that a button has the keyboard. Return would press that, and not check the password.
#[test]
fn behind_the_picture_the_password_has_the_keyboard_again() {
    let mut screen = Screen::new();
    let away: [fn(&mut Screen); 3] = [
        |screen| screen.nobody_is_there(true, false),
        |screen| screen.app.press("Escape"),
        |screen| {
            press_the_power_button(screen);
            screen.nobody_is_there(true, false);
        },
    ];
    for leaves in away {
        screen.nobody_is_there(false, false);
        screen.app.type_text("a");
        screen.app.press("Tab");
        assert!(!screen.app.node("lock.password").focused);
        leaves(&mut screen);
        assert!(screen.app.node("lock.password").focused);
        screen.nobody_is_there(true, false);
    }
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

/// Somebody has typed the password without Return, and was called away. The next one could just press Return.
#[test]
fn without_a_picture_what_was_typed_and_left_is_forgotten_too() {
    let mut screen = Screen::showing(saver(Scene::None));
    screen.away(false, false, false);
    screen.app.type_text("amber");
    screen.away(false, false, true);
    // That the displays are off now says nothing new, and whoever comes types again.
    screen.away(false, true, true);
    screen.app.press("Return");
    assert!(screen.app.has("lock.password"));
    screen.away(false, false, false);
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

/// Whoever wants no picture still has a password.
#[test]
fn without_a_picture_the_dialog_is_there_at_once_on_plain_blue() {
    let mut screen = Screen::showing(saver(Scene::None));
    assert!(!screen.app.has("lock.picture") && screen.app.node("lock.password").focused);
    // So that the space bar is the first letter of a password.
    assert_eq!(screen.told_about_picture(), [false]);
    let corner = screen.app.picture_of(WINDOW).pixels[0];
    let blue = Screen::showing(saver(Scene::Blue))
        .app
        .picture_of(WINDOW)
        .pixels[0];
    assert_eq!(corner, blue);
    screen.app.press("Escape");
    assert_eq!(screen.told_about_picture(), [false]);
    screen.enter("amber");
    screen
        .app
        .wait_until("the session opens", |app| app.windows().is_empty());
}

/// They were on a stick that somebody has taken along.
#[test]
fn without_any_photo_it_is_plain_blue_with_the_time() {
    let mut plain = Screen::showing(saver(Scene::Blue));
    let blue = plain.app.picture_of(WINDOW);
    for photos in [
        None,
        Some("~/gone"),
        Some("~/gone.jpg"),
        Some("/etc/passwd"),
    ] {
        let mut screen = Screen::showing(ScreenSaver {
            photos: photos.map(str::to_owned),
            ..saver(Scene::Photos)
        });
        screen.app.settle();
        assert_eq!(screen.app.picture_of(WINDOW), blue, "{photos:?}");
        // The clock goes on, and the dialog doesn't mind.
        screen.app.pass(Duration::from_secs(61));
        assert_eq!(screen.app.node("lock.picture").name, "14:06");
        screen.nobody_is_there(false, false);
        screen.enter("amber");
        screen
            .app
            .wait_until("the session opens", |app| app.windows().is_empty());
    }
}

/// What reads the pictures of this test, started by it.
#[test]
fn reads_pictures() {
    doma_picture_reader::testing::reader();
}

/// Everything about the time of the next one, with photos of one color each.
#[test]
fn photos_follow_each_other_after_the_time_that_was_chosen() {
    doma_picture_reader::testing::read_here("reads_pictures");
    let home = tempfile::tempdir().unwrap();
    let colors = [[200, 30, 30], [30, 200, 30], [30, 30, 200]];
    for (n, [r, g, b]) in colors.into_iter().enumerate() {
        let photo = image::RgbImage::from_pixel(64, 36, image::Rgb([r, g, b]));
        photo.save(home.path().join(format!("{n}.png"))).unwrap();
    }
    for (next_photo, step, times) in [(60, 61, 1), (120, 61, 2), (5, 6, 1)] {
        let saver = ScreenSaver {
            photos: Some("~/".into()),
            next_photo,
            ..saver(Scene::Photos)
        };
        let mut screen = Screen::at_home(&[], Ok(fake()), saver, home.path());
        screen.app.resize(WINDOW, 1280.0, 720.0);
        screen.says(LockState::Locked);
        screen.nobody_is_there(true, false);
        let place = (900, 700);
        screen.until_color("the first photo", place, colors[0]);
        for color in [colors[1], colors[2], colors[0]] {
            for _ in 0..times {
                screen.app.pass(Duration::from_secs(step));
            }
            screen.until_color(
                &format!("the next one after {next_photo} seconds"),
                place,
                color,
            );
        }
        // While the displays are off, they stay where they are.
        screen.nobody_is_there(true, true);
        screen.app.pass(Duration::from_secs(600));
        let before = screen.app.counts().frames;
        screen.app.pass(Duration::from_secs(600));
        assert_eq!(screen.app.counts().frames, before);
    }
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

/// The picture that somebody has chosen stands beside the name, and the balloon still points into the field.
#[test]
fn a_picture_stands_beside_the_name() {
    let screen = Screen::new();
    assert!(!screen.app.has("lock.picture-of"));
    let field = |screen: &Screen| screen.app.node("lock.password").bounds;
    let without = field(&screen);
    let person =
        Person::new("ana", Some("Ana Sommer")).with_picture(Some(Portrait::SailingBoat.into()));
    let mut screen = Screen::of(person);
    assert_eq!(screen.app.node("lock.picture-of").name, "Sailing boat");
    assert_eq!(field(&screen).y, without.y);
    screen.enter("ember");
    screen.until(WRONG);
    let balloon = screen.app.node("lock.message").bounds;
    let field = field(&screen);
    assert!(
        balloon.x >= field.x && balloon.x < field.x + 4.0,
        "{balloon:?} {field:?}"
    );
    for scale in [2.0, 1.5, 1.0] {
        screen.app.set_scale(scale);
        if let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) {
            let path = folder.join(format!("lock-with-a-picture-{scale}.png"));
            screen.app.save_picture(path).unwrap();
        }
    }
}

/// A photo of somebody's own is as large as a drawing, at every scale.
#[test]
fn a_photo_stands_where_the_drawing_was() {
    let svg = include_str!("../../../tests/fixtures/photo/home/Pictures/ana-at-the-sea.svg");
    let face = svg.replacen("0 0 900 600", "106 84 360 360", 1);
    let face = Arc::new(Picture::from_svg(&face, 256, 256).unwrap());
    let of = |picture: Face| Person::new("ana", Some("Ana Sommer")).with_picture(Some(picture));
    let place = |screen: &Screen| screen.app.node("lock.picture-of").bounds;
    let drawing = place(&Screen::of(of(Portrait::Cat.into())));
    let mut screen = Screen::of(of(Face::Photo(face)));
    assert_eq!(screen.app.node("lock.picture-of").name, "Photo");
    assert_eq!(place(&screen), drawing);
    for scale in [2.0, 1.5, 1.0] {
        screen.app.set_scale(scale);
        // Her hair, a bit above the middle of the picture.
        let at = |part: f64| f64::from(scale) * part;
        let x = at(drawing.x + drawing.width / 2.0) as u32;
        let y = at(drawing.y + drawing.height * 0.2) as u32;
        let [red, green, blue, _] = screen.app.picture_of(WINDOW).pixel(x, y);
        assert!(red > blue && red < 140, "{scale}: {red} {green} {blue}");
        if let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) {
            let path = folder.join(format!("lock-with-a-photo-{scale}.png"));
            screen.app.save_picture(path).unwrap();
        }
    }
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
    screen.app.wait_until("the street", |app| {
        app.picture_of(WINDOW).pixel(10, 10)[2] < 60
    });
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

/// The small monitor in Display Properties, which draws a scene by itself.
struct Monitor(Scene, Clock);

#[derive(Debug, PartialEq)]
struct Glass(Scene, Clock);

impl Control for Glass {
    fn draw(&self, cx: &mut DrawCx) {
        doma_lock::scene::draw(cx, self.0, &self.1);
    }
}

impl App for Monitor {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("monitor", "Monitor", 200.0, 112.0)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        View::of("monitor.glass", Kit::Image, Glass(self.0, self.1.clone())).pinned(0, 0, 0, 0)
    }

    fn event(&mut self, _: Event, _: &mut Cx<()>) {}
}

#[test]
fn a_small_monitor_shows_every_scene() {
    let clock = Clock::at(&"2026-12-27T22:10:00+01:00[Europe/Berlin]".parse().unwrap());
    let mut seen = Vec::new();
    for shows in Scene::ALL {
        let clock = clock.clone();
        let mut app = Harness::new(INFO, move |_, _| Monitor(shows, clock.clone()));
        app.set_scale(1.5);
        app.resize("monitor", 200.0, 112.0);
        let picture = app.picture_of("monitor");
        assert_eq!((picture.width, picture.height), (300, 168));
        let is_plain = picture
            .pixels
            .iter()
            .all(|pixel| *pixel == picture.pixels[0]);
        let is_drawn = doma_lock::scene::is_drawn(shows);
        assert_eq!(is_plain, !is_drawn, "{shows:?}");
        if is_drawn {
            assert!(!seen.contains(&picture), "{shows:?} looks like another one");
            seen.push(picture);
        }
        // Drawn again without a difference.
        assert_eq!(app.repaint("monitor").1, 0);
    }
    assert_eq!(seen.len(), 3);
}
