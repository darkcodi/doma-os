//! The lock screen against programs that answer, answer late, lie, crash and never answer.

use doma_lock::card::{CHECKING, TOO_LONG, WRONG};
use doma_lock::checker::Check;
use doma_lock::layouts::Layouts;
use doma_lock::lock::{Do, Lock};
use doma_lock::person::Person;
use doma_lock::secret::Secret;
use doma_lock::talk::Say;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(20);

/// Does what the real program does with [`Do`], without a window.
struct Screen {
    lock: Lock,
    check: Option<Check>,
    argument: &'static str,
    heard: Receiver<(doma_lock::card::Attempt, Say)>,
    tell: Sender<(doma_lock::card::Attempt, Say)>,
    open: bool,
}

impl Screen {
    fn new(argument: &'static str) -> Screen {
        let (tell, heard) = channel();
        let person = Person::new("ana", Some("Ana"));
        Screen {
            lock: Lock::new(person, None, Layouts::default()),
            check: None,
            argument,
            heard,
            tell,
            open: false,
        }
    }

    fn follow(&mut self, next: Vec<Do>) {
        for next in next {
            match next {
                Do::Begin(attempt) => {
                    let tell = self.tell.clone();
                    let heard = move |say| drop(tell.send((attempt, say)));
                    let arguments: &[&str] = match &self.argument {
                        &"" => &[],
                        argument => std::slice::from_ref(argument),
                    };
                    match Check::begin(&fake(), arguments, heard) {
                        Ok(check) => self.check = Some(check),
                        Err(why) => {
                            let next = self.lock.no_checker(attempt, &why);
                            self.follow(next);
                        }
                    }
                }
                Do::Answer(_, secret) => self.check.as_mut().unwrap().answer(&secret),
                Do::Stop(_) => self.check = None,
                Do::Open => self.open = true,
            }
        }
    }

    fn enter(&mut self, password: &str) {
        self.lock.card.typing(Secret::new(password));
        let next = self.lock.submit();
        self.follow(next);
    }

    /// Goes on until nothing is being checked any more.
    fn settle(&mut self) {
        let deadline = Instant::now() + SOON;
        while self.lock.card.is_busy() && !self.open {
            let left = deadline.saturating_duration_since(Instant::now());
            let (attempt, say) = self.heard.recv_timeout(left).expect("a verdict");
            let next = self.lock.hear(attempt, say);
            self.follow(next);
        }
    }

    fn note(&self) -> String {
        self.lock
            .card
            .note()
            .map(|note| note.text)
            .unwrap_or_default()
    }
}

/// Cargo builds the examples together with the tests.
fn fake() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let mut folders = test.ancestors();
    folders
        .find_map(|folder| Some(folder.join("examples/fake-checker")).filter(|path| path.exists()))
        .expect("the example fake-checker is built")
}

#[test]
fn the_right_password_opens_the_session() {
    let mut screen = Screen::new("");
    screen.enter("ember");
    assert_eq!(screen.note(), CHECKING);
    screen.settle();
    assert_eq!(screen.note(), WRONG);
    assert!(!screen.open);
    screen.enter("amber");
    screen.settle();
    assert!(screen.open);
}

#[test]
fn a_late_answer_is_waited_for() {
    let mut screen = Screen::new("late");
    screen.enter("amber");
    screen.settle();
    assert!(screen.open);
}

#[test]
fn a_program_that_isnt_sure_is_no_yes() {
    for argument in ["vanish", "garbage", "crash"] {
        let mut screen = Screen::new(argument);
        screen.enter("amber");
        screen.settle();
        assert!(!screen.open, "{argument}");
        assert!(screen.note().contains("stopped"), "{argument}");
    }
}

#[test]
fn a_reason_is_shown() {
    let mut screen = Screen::new("reason");
    screen.enter("ember");
    screen.settle();
    assert_eq!(screen.note(), "The account is locked for 10 minutes.");
}

#[test]
fn a_code_is_asked_for_after_the_password() {
    let mut screen = Screen::new("code");
    screen.enter("amber");
    screen.settle();
    assert_eq!(screen.lock.card.question(), "Verification code");
    assert!(!screen.lock.card.is_hidden());
    screen.enter("123456");
    screen.settle();
    assert!(screen.open);
}

#[test]
fn a_program_that_never_answers_is_ended() {
    let mut screen = Screen::new("never");
    screen.enter("amber");
    let (attempt, ask) = screen.heard.recv_timeout(SOON).unwrap();
    let next = screen.lock.hear(attempt, ask);
    screen.follow(next);

    let turn = screen.lock.card.waits().unwrap();
    let next = screen.lock.took_too_long(turn);
    screen.follow(next);
    assert_eq!(screen.note(), TOO_LONG);
    // Its thread ends with it and reports to nobody.
    let (attempt, say) = screen.heard.recv_timeout(SOON).unwrap();
    assert!(matches!(say, Say::Failed { .. }));
    assert_eq!(screen.lock.hear(attempt, say), []);
    assert_eq!(screen.note(), TOO_LONG);
    drop(screen.tell);
    assert_eq!(
        screen.heard.recv_timeout(SOON),
        Err(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn a_missing_program_leaves_the_session_covered() {
    let gone = Check::begin(
        std::path::Path::new("/nowhere/doma-check-password"),
        &[],
        drop,
    );
    let why = gone.unwrap_err();
    assert!(why.contains("can't be started"), "{why}");
}
