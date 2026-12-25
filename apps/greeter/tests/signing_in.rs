//! The greeter against a login service that answers, answers late, refuses, hangs up and never answers.

mod common;

use doma_greeter::greetd::Greetd;
use doma_greeter::greeter::{Do, Greeter, STARTING, session};
use doma_lock::card::{Attempt, TOO_LONG, WRONG, WRONG_ANSWER};
use doma_lock::layouts::Layouts;
use doma_lock::person::Person;
use doma_lock::secret::Secret;
use doma_lock::talk::Say;
use serde_json::json;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(20);

enum Heard {
    Say(Attempt, Say),
    Started(Attempt, Result<(), String>),
}

/// Does what the real program does with [`Do`], without a window.
struct Screen {
    greeter: Greeter,
    service: Arc<Greetd>,
    asked: common::Asked,
    heard: Receiver<Heard>,
    tell: Sender<Heard>,
    ended: bool,
    _folder: tempfile::TempDir,
}

impl Screen {
    fn new(account: &str) -> Screen {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("greetd.sock");
        let asked = common::serve(&socket).unwrap();
        let (tell, heard) = channel();
        Screen {
            greeter: Greeter::new(
                vec![Person::new(account, None)],
                None,
                "Doma 1.0".into(),
                Layouts::default(),
            ),
            service: Arc::new(Greetd::new(Some(socket))),
            asked,
            heard,
            tell,
            ended: false,
            _folder: folder,
        }
    }

    fn follow(&mut self, next: Vec<Do>) {
        for next in next {
            let (service, tell) = (self.service.clone(), self.tell.clone());
            match next {
                Do::Begin(attempt, account) => drop(std::thread::spawn(move || {
                    let say = |say| drop(tell.send(Heard::Say(attempt, say)));
                    say(service.begin(&account, &say));
                })),
                Do::Answer(attempt, secret) => drop(std::thread::spawn(move || {
                    let say = |say| drop(tell.send(Heard::Say(attempt, say)));
                    say(service.answer(&secret, &say));
                })),
                Do::Start(attempt) => drop(std::thread::spawn(move || {
                    let (command, environment) = session();
                    let result = service.start(&command, &environment);
                    let _ = tell.send(Heard::Started(attempt, result));
                })),
                Do::Stop(_) => self.service.stop(),
                Do::End => self.ended = true,
                Do::Leave(_) => {}
            }
        }
    }

    fn enter(&mut self, password: &str) {
        self.greeter.card.typing(Secret::new(password));
        let next = self.greeter.submit();
        self.follow(next);
    }

    fn one(&mut self, deadline: Instant) {
        let left = deadline.saturating_duration_since(Instant::now());
        let next = match self.heard.recv_timeout(left).expect("an answer") {
            Heard::Say(attempt, say) => self.greeter.hear(attempt, say),
            Heard::Started(attempt, result) => self.greeter.started(attempt, result),
        };
        self.follow(next);
    }

    /// Goes on until nothing is under way any more.
    fn settle(&mut self) {
        let deadline = Instant::now() + SOON;
        while self.greeter.is_busy() && !self.ended {
            self.one(deadline);
        }
    }

    fn note(&self) -> String {
        self.greeter
            .note()
            .map(|note| note.text)
            .unwrap_or_default()
    }
}

#[test]
fn the_right_password_starts_the_session() {
    let mut screen = Screen::new("ana");
    screen.enter("amber");
    screen.settle();
    assert!(screen.ended);
    assert_eq!(screen.note(), STARTING);
    let asked = screen.asked.lock().unwrap();
    assert_eq!(asked[0], json!({"type":"cancel_session"}));
    assert_eq!(asked[1], json!({"type":"create_session","username":"ana"}));
    assert_eq!(asked[2]["type"], "start_session");
    let command = asked[2]["cmd"].as_array().unwrap();
    assert_eq!(command.len(), 1);
    let program = command[0].as_str().unwrap();
    assert!(program.starts_with('/') && program.ends_with("/doma-session-manager"));
    assert_eq!(
        asked[2]["env"],
        json!(["XDG_SESSION_TYPE=wayland", "XDG_CURRENT_DESKTOP=Doma"])
    );
}

#[test]
fn a_wrong_password_can_be_corrected() {
    let mut screen = Screen::new("ana");
    screen.enter("ember");
    screen.settle();
    assert_eq!(screen.note(), WRONG);
    screen.enter("late");
    screen.settle();
    assert_eq!(screen.note(), WRONG);
    screen.enter("amber");
    screen.settle();
    assert!(screen.ended);
}

#[test]
fn a_service_that_hangs_up_is_asked_anew() {
    let mut screen = Screen::new("ana");
    screen.enter("vanish");
    screen.settle();
    assert!(screen.note().contains("doesn't answer"));
    // The service still has the attempt that broke off. The next one gets through all the same.
    screen.enter("amber");
    screen.settle();
    assert!(screen.ended);
}

#[test]
fn a_service_that_never_answers_is_left() {
    let mut screen = Screen::new("ana");
    screen.enter("never");
    screen.one(Instant::now() + SOON);
    let turn = screen.greeter.card.waits().unwrap();
    let next = screen.greeter.took_too_long(turn);
    screen.follow(next);
    assert_eq!(screen.note(), TOO_LONG);
    // The thread that waited comes back, and what it brings counts for nothing.
    screen.one(Instant::now() + SOON);
    assert_eq!(screen.note(), TOO_LONG);
    screen.enter("amber");
    screen.settle();
    assert!(screen.ended);
}

#[test]
fn no_service_at_all_is_said() {
    let mut screen = Screen::new("ana");
    screen.service = Arc::new(Greetd::new(None));
    screen.enter("amber");
    screen.settle();
    assert!(screen.note().contains("doesn't answer"));
    screen.service = Arc::new(Greetd::new(Some("/nowhere/greetd.sock".into())));
    screen.enter("amber");
    screen.settle();
    assert!(screen.note().contains("doesn't answer"));
    assert!(!screen.ended);
}

#[test]
fn a_code_is_asked_for_after_the_password() {
    let mut screen = Screen::new("ana");
    screen.enter("code");
    screen.settle();
    assert_eq!(screen.greeter.card.question(), "Verification code");
    screen.enter("1");
    screen.settle();
    assert_eq!(screen.note(), WRONG_ANSWER);
    screen.enter("code");
    screen.settle();
    screen.enter("123456");
    screen.settle();
    assert!(screen.ended);
}

#[test]
fn reasons_and_failures_are_told_apart() {
    let mut screen = Screen::new("ana");
    screen.enter("reason");
    screen.settle();
    assert_eq!(screen.note(), "The account is locked for 10 minutes.");
    screen.enter("broken");
    screen.settle();
    assert_eq!(
        screen.note(),
        "Signing in doesn't work right now: the worker is gone."
    );
    screen.enter("nosession");
    screen.settle();
    assert_eq!(screen.note(), "Your session can't start: no such file.");
    screen.enter("amber");
    screen.settle();
    assert!(screen.ended);
}

#[test]
fn an_account_without_a_password_needs_only_return() {
    let mut screen = Screen::new("nopassword");
    screen.enter("");
    screen.settle();
    assert!(screen.ended);
}
