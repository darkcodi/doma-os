//! `nix/side-by-side.sh`: a release runs its VM tests three at a time. Here, small programs that wait at a gate stand in for them.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::{fs, str};

#[path = "common/ends.rs"]
mod ends;
use ends::Gate;
use tempfile::TempDir;

/// Says something, writes down how many are there with it, and waits until the test lets it go on. `two` fails.
const WORK: &str = r#"echo "$1 has a log"; mkdir "here/$1"; ls here | wc -l >> together; read -r _ < "$1"; rmdir "here/$1"; [ "$1" != two ]"#;

fn begins(folder: &Path, names: &[&str]) -> Child {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix/side-by-side.sh");
    fs::create_dir(folder.join("here")).unwrap();
    Command::new("bash")
        .arg(script)
        .arg("3")
        .args(names)
        .args(["--", "bash", "-c", WORK, "work", "{}"])
        .current_dir(folder)
        .env("DOMA_FAILED", folder.join("failed"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("this test needs bash")
}

#[tokio::test]
async fn all_of_them_run_three_at_a_time_and_one_that_fails_shows_its_log() {
    let folder = TempDir::new().unwrap();
    let names = ["one", "two", "three", "four", "five"];
    let gates = names.map(|name| Gate::at(folder.path().join(name)));
    let run = begins(folder.path(), &names);
    for gate in &gates[..3] {
        gate.reached().await;
    }
    assert!(!folder.path().join("here/four").exists());
    // The second one ends first, and it fails. The next one begins at once.
    gates[1].lets_go();
    gates[3].reached().await;
    gates[0].lets_go();
    gates[4].reached().await;
    for at in [2, 3, 4] {
        gates[at].lets_go();
    }

    let done = run.wait_with_output().unwrap();
    let said = str::from_utf8(&done.stdout).unwrap();
    assert_eq!(done.status.code(), Some(1), "{said}");
    let failed = fs::read_to_string(folder.path().join("failed")).unwrap();
    assert_eq!(failed, "two\n");
    let together = fs::read_to_string(folder.path().join("together")).unwrap();
    assert_eq!(together.lines().max(), Some("3"), "{together}");
    for name in names {
        let how = if name == "two" { "failed" } else { "passed" };
        for line in [
            format!("== {name} begins, "),
            format!("== {name} {how} after "),
        ] {
            assert_eq!(said.matches(&line).count(), 1, "{line}: {said}");
        }
        let shows_its_log = said.contains(&format!("{name} has a log"));
        assert_eq!(shows_its_log, name == "two", "{name}: {said}");
    }
}

#[tokio::test]
async fn whoever_ends_it_ends_all_of_them() {
    for (signal, code) in [("INT", 130), ("TERM", 143)] {
        let folder = TempDir::new().unwrap();
        let names = ["one", "two", "three", "four"];
        let gates = names.map(|name| Gate::at(folder.path().join(name)));
        let mut run = begins(folder.path(), &names);
        for gate in &gates[..3] {
            gate.reached().await;
        }
        let sent = Command::new("kill")
            .args([&format!("-{signal}"), &run.id().to_string()])
            .status();
        assert!(sent.unwrap().success());
        assert_eq!(run.wait().unwrap().code(), Some(code), "{signal}");
        for gate in &gates[..3] {
            gate.left().await;
        }
        assert!(!folder.path().join("here/four").exists(), "{signal}");
    }
}
