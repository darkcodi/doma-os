//! The lock screen against programs that answer, answer late, lie, crash and never answer.

use doma_lock::card::{CHECKING, TOO_LONG, WRONG};
use doma_lock::checker::{Check, Program};
use doma_lock::lock::{Do, Lock};
use doma_lock::person::Person;
use doma_lock::secret::Secret;
use doma_lock::talk::Say;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(20);

/// Set in the process that `the_checker_is_found_in_the_build` starts.
const IN_A_BUILD: &str = "DOMA_TEST_IN_A_BUILD";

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
            lock: Lock::new(person, None),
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
                    let program = Program {
                        path: fake(),
                        arguments: vec![self.argument.into()],
                    };
                    match Check::begin(&program, heard) {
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
    let nowhere = Program::new("/nowhere/doma-check-password".into());
    let gone = Check::begin(&nowhere, drop);
    let why = gone.unwrap_err();
    assert!(why.contains("can't be started"), "{why}");
}

/// In the store, each program is in a folder of its own, and only `bin/` of the build has links to both. This test starts
/// itself through such a link, as the session manager starts the lock screen.
#[test]
fn the_checker_is_found_in_the_build() {
    if std::env::var_os(IN_A_BUILD).is_some() {
        println!("\nfound: {}", Program::here().unwrap().path.display());
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    for part in ["checker/bin", "build/bin", "build/share/doma"] {
        fs::create_dir_all(root.join(part)).unwrap();
    }
    fs::write(root.join("build/share/doma/session.toml"), "").unwrap();
    let real = root.join("checker/bin/doma-check-password");
    fs::write(&real, "").unwrap();
    let lock = root.join("build/bin/doma-lock");
    let checker = root.join("build/bin/doma-check-password");
    symlink(std::env::current_exe().unwrap(), &lock).unwrap();
    symlink(&real, &checker).unwrap();

    let output = Command::new(&lock)
        .args(["--exact", "the_checker_is_found_in_the_build"])
        .arg("--nocapture")
        .env(IN_A_BUILD, "1")
        .env_remove("DOMA_SCREEN")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    let found = said.lines().find_map(|line| line.strip_prefix("found: "));
    assert_eq!(found.map(PathBuf::from), Some(checker), "{output:?}");
}
