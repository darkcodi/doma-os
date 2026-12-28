//! A new password with programs that ask, refuse, hang and lie: `fake-passwd` in the place of `passwd`, of the program that
//! checks a password and of the service that stores it. What each step leaves behind is in the tests of `change.rs`, and PAM
//! itself in `tests/real_password.rs`.

use doma_lock::change::{Outcome, Programs, Step, change};
use doma_lock::checker::Program;
use doma_lock::saved::Saved;
use doma_lock::secret::Secret;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tempfile::TempDir;

struct Computer {
    folder: TempDir,
    programs: Programs,
}

impl Computer {
    /// `mode` is what `passwd` does, and `store` the program that stores.
    fn new(mode: &str) -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("password").display().to_string();
        let fake = |mode: &str| Program {
            path: fake(),
            arguments: vec![file.clone(), mode.into()],
        };
        let programs = Programs {
            check: fake("check"),
            swap: fake(mode),
            store: fake("store"),
            saved: Saved::default(),
            patience: Duration::from_secs(20),
        };
        Computer { folder, programs }
    }

    fn change(&mut self, old: &str, new: &str) -> Outcome {
        let steps = Mutex::new(Vec::<Step>::new());
        let tell = |step| steps.lock().unwrap().push(step);
        change(
            &mut self.programs,
            &Secret::new(old),
            &Secret::new(new),
            &tell,
        )
    }

    fn file(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.folder.path().join(name)).ok()
    }
}

fn fake() -> PathBuf {
    let here = std::env::current_exe().unwrap();
    here.ancestors()
        .find_map(|folder| Some(folder.join("examples/fake-passwd")).filter(|path| path.exists()))
        .expect("the example fake-passwd is built")
}

#[test]
fn passwd_gets_an_answer_to_each_of_its_questions() {
    let mut computer = Computer::new("");
    // Letters of every kind arrive as they were typed.
    let new = "zwölf \"blaue\" \\ $Boote' ";
    assert_eq!(
        computer.change("amber", new),
        Outcome::Done { behind: false }
    );
    assert_eq!(computer.file("password").as_deref(), Some(new));
    assert_eq!(computer.file("password.stored").as_deref(), Some(new));
    // And from there on, the new one is the old one.
    assert_eq!(computer.change("amber", "x"), Outcome::WrongOld);
    let next = computer.change(new, "correct horse");
    assert_eq!(next, Outcome::Done { behind: false });
}

#[test]
fn the_reason_of_passwd_is_passed_on() {
    let mut computer = Computer::new("short");
    let why = "You must choose a longer password.".to_owned();
    assert_eq!(computer.change("amber", "ab"), Outcome::Refused(why));
    assert_eq!(computer.file("password"), None);
    assert_eq!(computer.file("password.stored"), None);
}

#[test]
fn nobody_else_gets_a_password() {
    let mut computer = Computer::new("code");
    let outcome = computer.change("amber", "correct horse");
    assert!(matches!(outcome, Outcome::Refused(_)), "{outcome:?}");
    assert_eq!(computer.file("password"), None);
}

#[test]
fn a_passwd_that_never_answers_ends() {
    let mut computer = Computer::new("never");
    computer.programs.patience = Duration::from_millis(500);
    let check = computer.programs.check.clone();
    let outcome = computer.change("amber", "correct horse");
    assert!(matches!(outcome, Outcome::Refused(_)), "{outcome:?}");
    computer.programs.swap = check;
    computer.programs.check.path = "/nowhere".into();
    let outcome = computer.change("amber", "correct horse");
    assert!(matches!(outcome, Outcome::Unchecked(_)), "{outcome:?}");
}

#[test]
fn a_passwd_that_lies_is_found_out() {
    let mut computer = Computer::new("half");
    let done = computer.change("amber", "correct horse");
    assert_eq!(done, Outcome::Done { behind: true });
    assert_eq!(
        computer.file("password.stored").as_deref(),
        Some("correct horse")
    );

    let mut computer = Computer::new("broken");
    let outcome = computer.change("amber", "correct horse");
    assert_eq!(outcome, Outcome::PutBack { stored: true });
    assert_eq!(computer.file("password").as_deref(), Some("amber"));
    assert_eq!(computer.file("password.stored").as_deref(), Some("amber"));
}

#[test]
fn a_service_that_fails_says_that_it_wont_last() {
    let mut computer = Computer::new("");
    computer.programs.store = Program {
        path: Path::new("/bin/sh").into(),
        arguments: vec![
            "-c".into(),
            "echo 'No space left on device' >&2; exit 1".into(),
        ],
    };
    let why = "No space left on device.".to_owned();
    let outcome = computer.change("amber", "correct horse");
    assert_eq!(outcome, Outcome::NotStored(why));
    assert_eq!(computer.file("password").as_deref(), Some("correct horse"));
}
