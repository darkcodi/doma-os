//! The welcome window as somebody in front of it sees it: keys, clicks and words.

use doma_lock::person::Person;
use doma_toolkit::Harness;
use doma_welcome::app::{Desktop, Here, INFO, WelcomeWindow};
use doma_welcome::service::Answer;
use doma_welcome::welcome::{SETTING_UP, Trouble};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

/// Doma's other programs, on strings.
#[derive(Default)]
struct Fake {
    asked: Mutex<Vec<String>>,
    /// What comes next, instead of a yes.
    refuses: Mutex<Option<Trouble>>,
    /// Answers wait for this, if it is set.
    late: Option<Arc<Notify>>,
    there: Arc<Notify>,
}

impl Fake {
    fn note(&self, what: String) {
        self.asked.lock().unwrap().push(what);
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn answer(&self) -> Answer {
        let result = self.refuses.lock().unwrap().take().map_or(Ok(()), Err);
        let late = self.late.clone();
        Box::pin(async move {
            if let Some(late) = late {
                late.notified().await;
            }
            result
        })
    }
}

impl Desktop for Fake {
    fn create(self: Arc<Self>, name: String, computer: String) -> Answer {
        self.note(format!("create {name} on {computer}"));
        self.answer()
    }

    fn open(self: Arc<Self>, app: &'static str, files: &'static [&'static str]) -> Answer {
        self.note(format!("open {app} {files:?}"));
        self.answer()
    }

    fn until_there_is_a_profile(self: Arc<Self>) -> Answer {
        let there = self.there.clone();
        Box::pin(async move {
            there.notified().await;
            Ok(())
        })
    }
}

fn window(desktop: &Arc<Fake>, computer: Option<&'static str>) -> Harness<WelcomeWindow> {
    let desktop = desktop.clone();
    Harness::new(INFO, move |start, cx| {
        let here = Here {
            person: Person::new("ana", Some("Ana")),
            computer: computer.map(str::to_owned),
            suggestion: "laptop".into(),
        };
        WelcomeWindow::start(here, desktop.clone(), start, cx)
    })
}

fn message(app: &Harness<WelcomeWindow>) -> String {
    app.node("welcome.message").name
}

#[test]
fn start_fresh_is_one_click() {
    let desktop = Arc::new(Fake::default());
    let mut app = window(&desktop, Some("desktop"));
    assert_eq!(app.node("welcome.greeting").name, "Hello, Ana");
    app.click("welcome.start-fresh");
    app.wait();
    assert!(app.has_quit());
    assert_eq!(
        desktop.asked(),
        ["create My desktop on desktop", "open explorer []"]
    );
}

#[test]
fn a_slow_service_is_waited_for_and_asked_once() {
    let late = Arc::new(Notify::new());
    let desktop = Arc::new(Fake {
        late: Some(late.clone()),
        ..Fake::default()
    });
    let mut app = window(&desktop, Some("desktop"));
    app.click("welcome.start-fresh");
    assert_eq!(message(&app), SETTING_UP);
    assert!(app.node("welcome.start-fresh").disabled);
    app.close("welcome");
    assert_eq!(app.windows().len(), 1, "not in the middle of it");
    late.notify_one();
    app.wait_until("the window closes", |app| app.windows().is_empty());
    assert!(!app.has_quit(), "Explorer hasn't been asked for yet");
    late.notify_one();
    app.wait();
    assert!(app.has_quit());
    assert_eq!(desktop.asked().len(), 2);
}

#[test]
fn a_computer_without_a_name_gets_one() {
    let desktop = Arc::new(Fake::default());
    let mut app = window(&desktop, None);
    app.click("welcome.start-fresh");
    let field = app.node("welcome.computer");
    assert_eq!(field.value.as_deref(), Some("laptop"));
    assert!(field.focused);
    app.type_text("My Studio");
    assert!(app.node("welcome.create").disabled);
    assert_eq!(app.node("welcome.message").value.as_deref(), Some("wrong"));
    app.press("Escape");
    assert!(app.has("welcome.open-profile"), "Esc leads back");
    app.click("welcome.start-fresh");
    app.press("Ctrl+A");
    app.type_text("Studio");
    app.press("Return");
    app.wait();
    assert_eq!(desktop.asked()[0], "create My desktop on studio");
}

#[test]
fn it_works_by_keyboard() {
    let desktop = Arc::new(Fake::default());
    let mut app = window(&desktop, Some("desktop"));
    app.press("Tab");
    assert!(app.node("welcome.start-fresh").focused);
    app.press("Tab");
    assert!(app.node("welcome.open-profile").focused);
    app.press("Return");
    app.wait();
    assert_eq!(desktop.asked(), [r#"open about ["doma:sources?open="]"#]);
    assert_eq!(
        app.windows().len(),
        1,
        "it stays, in case the owner thinks again"
    );
}

#[test]
fn a_refusal_is_shown_and_the_window_stays_usable() {
    let desktop = Arc::new(Fake::default());
    let why = "The disk is full. Make some room, for example in the folder Downloads, and then try again.";
    *desktop.refuses.lock().unwrap() = Some(Trouble::Said(why.into()));
    let mut app = window(&desktop, Some("desktop"));
    app.click("welcome.start-fresh");
    app.wait();
    assert_eq!(message(&app), why);
    app.click("welcome.start-fresh");
    app.wait();
    assert!(app.has_quit());
}

#[test]
fn a_profile_from_elsewhere_closes_it() {
    let desktop = Arc::new(Fake::default());
    let mut app = window(&desktop, Some("desktop"));
    desktop.there.notify_one();
    app.wait_until("the window closes", |app| app.has_quit());
    assert!(desktop.asked().is_empty());
}

#[test]
fn it_stays_until_there_is_a_profile() {
    let desktop = Arc::new(Fake::default());
    let mut app = window(&desktop, Some("desktop"));
    app.close("welcome");
    assert!(!app.has_quit() && app.windows().len() == 1);
    assert!(desktop.asked().is_empty());
    app.click("welcome.start-fresh");
    app.wait();
    assert!(app.has_quit());
}

#[test]
fn a_new_version_shows_the_same_page() {
    let desktop = Arc::new(Fake::default());
    let mut app = window(&desktop, None);
    app.click("welcome.start-fresh");
    app.press("End");
    app.type_text("-2");
    app.restart();
    assert_eq!(
        app.node("welcome.computer").value.as_deref(),
        Some("laptop-2")
    );
}

/// Pictures to look at: `DOMA_PICTURES=folder cargo test -p doma-welcome --test window pictures`.
#[test]
fn pictures() {
    let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) else {
        return;
    };
    let save = |app: &mut Harness<WelcomeWindow>, name: &str| {
        app.save_picture(folder.join(format!("welcome-{name}.png")))
            .unwrap();
    };
    let late = Arc::new(Notify::new());
    let desktop = Arc::new(Fake {
        late: Some(late.clone()),
        ..Fake::default()
    });
    let mut app = window(&desktop, Some("desktop"));
    save(&mut app, "choose");
    let why = "Doma can't write to ~/.config/doma, because the disk is full. Make some room, for example in the folder Downloads, and then try again.";
    *desktop.refuses.lock().unwrap() = Some(Trouble::Said(why.into()));
    app.click("welcome.start-fresh");
    save(&mut app, "busy");
    late.notify_one();
    app.wait();
    save(&mut app, "wrong");

    let mut app = window(&desktop, None);
    app.click("welcome.start-fresh");
    save(&mut app, "name");
    app.press("End");
    app.type_text(" 2");
    save(&mut app, "name-wrong");
}
