//! `tests/queue.sh`: heavy commands of several agents take turns.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};

#[path = "common/ends.rs"]
mod ends;
use ends::Gate;
use tempfile::TempDir;

fn queue(line: &Path, script: &str) -> Child {
    let queue = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/queue.sh");
    Command::new("bash")
        .arg(queue)
        .args(["bash", "-c", script])
        .current_dir(line)
        .env("DOMA_QUEUE_DIR", line)
        .env("DOMA_QUEUE_PLACES", "1")
        // These tests may be in the real queue themselves.
        .env_remove("DOMA_QUEUE_PLACE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("this test needs bash")
}

/// Reads one line of what a command says, and waits for it.
fn hears(from: impl Read) -> String {
    let mut line = String::new();
    BufReader::new(from).read_line(&mut line).unwrap();
    line
}

#[test]
fn the_next_one_waits_and_somebody_who_gave_up_holds_nobody_back() {
    let folder = TempDir::new().unwrap();
    let line = folder.path();
    let gate = Gate::at(line.join("go"));

    let mut one = queue(
        line,
        "echo started; read -r _ < go; echo one >> order; exit 7",
    );
    assert_eq!(hears(one.stdout.take().unwrap()), "started\n");
    let mut gone = queue(line, "echo gone >> order");
    assert!(hears(gone.stderr.take().unwrap()).contains("0 before this one, 1 at once"));
    let mut two = queue(line, "echo two >> order");
    assert!(hears(two.stderr.take().unwrap()).contains("1 before this one"));

    gone.kill().unwrap();
    gone.wait().unwrap();
    assert!(!line.join("order").exists());
    gate.lets_go();

    assert_eq!(
        one.wait().unwrap().code(),
        Some(7),
        "the command's own result"
    );
    assert!(two.wait().unwrap().success());
    assert_eq!(
        std::fs::read_to_string(line.join("order")).unwrap(),
        "one\ntwo\n"
    );
}

#[test]
fn a_program_that_is_left_behind_and_a_command_inside_another_need_no_place() {
    let folder = TempDir::new().unwrap();
    let inside = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/queue.sh");
    // The program in the background lives on until this lets it go.
    let gate = Gate::at(folder.path().join("end"));
    let script = format!(
        "(read -r _ < end > /dev/null 2>&1 &) ; bash '{}' true",
        inside.display()
    );
    assert!(queue(folder.path(), &script).wait().unwrap().success());
    assert!(queue(folder.path(), "true").wait().unwrap().success());
    gate.lets_go();
}
