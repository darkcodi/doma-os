//! Killing Doma in the middle of its work, after every single run of git (docs/ARCHITECTURE.md, "When something fails").

mod common;

use common::{Computer, Shared, files_in, git};
use doma_history::{NoKey, Options, Repository};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const FOLDER: &str = "DOMA_TEST_FOLDER";
const WHAT: &str = "DOMA_TEST_WHAT";

fn options(git: &Path, folder: &Path) -> Options {
    Options {
        computer: Some("desktop".into()),
        home: Some(folder.join("../home")),
        git: git.into(),
        ..Options::default()
    }
}

fn act(repository: &Repository, what: &str) -> Result<(), doma_history::Error> {
    match what.split_once(' ').unwrap_or((what, "")) {
        ("commit", _) => repository.commit("New", &[]).map(|_| ()),
        ("visit", version) => repository.visit(version).map(|_| ()),
        ("return", _) => repository.end_visit().map(|_| ()),
        ("keep", _) => repository.keep_version().map(|_| ()),
        ("undo", _) => repository.undo(&[]).map(|_| ()),
        ("get", _) => repository.get_changes(&[], &NoKey).map(|_| ()),
        (other, _) => panic!("{other}"),
    }
}

/// The program that gets killed: this test, started again by the others.
#[test]
#[ignore = "started by the other tests"]
fn victim() {
    let (Some(folder), Ok(what)) = (std::env::var_os(FOLDER), std::env::var(WHAT)) else {
        return;
    };
    let folder = PathBuf::from(folder);
    let git = folder.join("../git-that-kills");
    let repository = Repository::open(&folder, options(&git, &folder)).unwrap();
    act(&repository, &what).unwrap();
}

/// Does `what` in copies of a profile, and kills it after the first run of git, after the second, and so on.
fn kill_everywhere(computer: &Computer, what: &str) {
    let real = PathBuf::from("git");
    let state = |folder: &Path| -> (BTreeMap<PathBuf, Vec<u8>>, String) {
        let refs = git(
            folder,
            &["for-each-ref", "--format=%(refname) %(tree) %(object)"],
        );
        // Commits made at another second have other IDs. Their trees are the same.
        let trees = refs.lines().map(|line| {
            let mut words = line.split(' ');
            let (name, tree) = (words.next().unwrap(), words.next().unwrap());
            let name = if name.starts_with("refs/doma/local/") {
                "local"
            } else {
                name
            };
            format!("{name} {tree}\n")
        });
        (files_in(folder), trees.collect())
    };
    let copy = |to: &Path| {
        let from = computer.folder();
        let copied = Command::new("cp")
            .arg("-a")
            .arg(from)
            .arg(to)
            .status()
            .unwrap();
        assert!(copied.success());
    };

    let dir = tempfile::tempdir().unwrap();
    let whole = dir.path().join("whole");
    copy(&whole);
    let before = state(&whole);
    act(
        &Repository::open(&whole, options(&real, &whole)).unwrap(),
        what,
    )
    .unwrap();
    let after = state(&whole);
    assert_ne!(before, after);

    let mut kills = 0;
    for stop in 1.. {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("doma");
        copy(&folder);
        let (script, count) = (dir.path().join("git-that-kills"), dir.path().join("count"));
        std::fs::write(&count, "0").unwrap();
        let count = count.display();
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nn=$(($(cat {count}) + 1))\necho $n > {count}\n\
                 if [ $n = {stop} ]; then git \"$@\" > /dev/null 2>&1; kill -9 $PPID; exit 1; fi\n\
                 exec git \"$@\"\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ended = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "victim", "--ignored", "--quiet"])
            .env(FOLDER, &folder)
            .env(WHAT, what)
            .output()
            .unwrap();
        if ended.status.success() {
            assert_eq!(state(&folder), after);
            break;
        }
        assert_eq!(
            ended.status.signal(),
            Some(9),
            "{}",
            String::from_utf8_lossy(&ended.stdout)
        );
        kills += 1;

        // The next start finds a usable repository: nothing has happened, or all of it.
        let repository = Repository::open(&folder, options(&real, &folder)).unwrap();
        let now = state(&folder);
        assert!(
            now == before || now == after,
            "stopped after {stop}: {now:#?}"
        );
        repository.uncommitted().unwrap();
        repository.versions(0).unwrap();
        if now == before {
            act(&repository, what).unwrap();
            assert_eq!(state(&folder), after);
        }
        // Nobody has written the file from the other computer yet.
        let arriving = repository.arriving().unwrap();
        assert_eq!(arriving.len(), usize::from(what == "get"));
        git(&folder, &["fsck", "--strict", "--no-dangling"]);
        let left = std::fs::read_dir(folder.join(".git/doma/aside"));
        assert_eq!(left.map_or(0, Iterator::count), 0);
    }
    assert!(kills > 5, "only {kills} runs of git");
}

fn changed() -> (Computer, String) {
    let computer = Computer::with_profile("desktop");
    let start = computer.head();
    computer.write("assets/harbor.jpg", "a harbor");
    computer.edit("doma.toml", "assets/default.jpg", "assets/harbor.jpg");
    computer.remove("assets/default.jpg");
    computer.commit("Harbor");
    computer.edit("doma.toml", "printing = true", "printing = false");
    computer.edit("doma.toml", "  \"~/Projects\",\n", "  \"~/Films\",\n");
    (computer, start)
}

#[test]
fn a_commit() {
    kill_everywhere(&changed().0, "commit");
}

#[test]
fn an_undo() {
    kill_everywhere(&changed().0, "undo");
}

#[test]
fn a_visit() {
    let (computer, start) = changed();
    kill_everywhere(&computer, &format!("visit {start}"));
}

#[test]
fn a_return() {
    let (computer, start) = changed();
    computer.repository.visit(&start).unwrap();
    kill_everywhere(&computer, "return");
}

#[test]
fn keeping_a_version() {
    let (computer, start) = changed();
    computer.repository.visit(&start).unwrap();
    kill_everywhere(&computer, "keep");
}

#[test]
fn getting_changes() {
    let shared = Shared::new();
    let desktop = Computer::with_profile("desktop");
    desktop.push(&shared);
    let thinkpad = Computer::joining("thinkpad", &shared);
    thinkpad.edit("doma.toml", "printing = true", "printing = false");
    thinkpad.write("assets/more.jpg", "more");
    thinkpad.write("home/notes.txt", "hello");
    let files = "\n[files]\n\"~/notes.txt\" = { include = true }\n";
    thinkpad.write("doma.toml", thinkpad.read("doma.toml") + files);
    thinkpad.commit("No printing");
    thinkpad.push(&shared);
    desktop.edit(
        "doma.toml",
        "  \"firefox\",\n",
        "  \"firefox\",\n  \"foot\",\n",
    );
    desktop.commit("Foot");
    desktop.edit("doma.toml", "Animation studio", "Studio");
    desktop.look(&shared);
    kill_everywhere(&desktop, "get");
}

/// A git that was killed takes its lock with it, or its note says whose it is. A power cut in the middle of a look does neither.
#[test]
fn a_look_that_the_power_has_ended_is_in_nobodys_way() {
    let (computer, _) = changed();
    let before = computer.repository.uncommitted().unwrap().len();
    computer.write(".git/doma/index.lock", "");
    // Git only needs the lock if there is something new.
    computer.edit("doma.toml", "Animation studio", "Studio");
    let repository = Repository::open(&computer.folder(), Options::default()).unwrap();
    assert_eq!(repository.uncommitted().unwrap().len(), before + 1);
    repository.commit("After the power cut", &[]).unwrap();
    assert!(repository.uncommitted().unwrap().is_empty());
}
