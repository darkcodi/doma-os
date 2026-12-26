//! A combined tree before it is merged (test 12), and somebody else's failure (test 6).

mod common;

use common::*;
use doma_dev::{Cancel, Combined, Engine, Error};
use std::fs;
use std::path::Path;

fn combine(engine: &Engine, folder: &Path, branches: &[&str]) -> Combined {
    let branches: Vec<_> = branches.iter().map(|branch| branch.to_string()).collect();
    engine
        .combine(
            folder,
            "main",
            &branches,
            &options(&[], &[]),
            &mut |_| {},
            &Cancel::new(),
        )
        .unwrap()
}

/// Commits these edits as a task of its own, checked like any other.
fn finished_task(project: &Project, name: &str, edits: &[(&str, &str)]) {
    let task = project.start(name, None);
    for (path, text) in edits {
        write(&task.worktree.join(path), text);
    }
    let result = project.check(&task, &[], &[]);
    assert!(result.passed, "{name}: {result:?}");
    project
        .engine
        .commit(&task, &result.run, name, &mut |_| {}, &Cancel::new())
        .unwrap();
}

const TWO: &str = "pub fn one() -> u32 {\n    2\n}\n";

fn uses_alone(expected: u32) -> String {
    format!(
        "fn main() {{}}\n\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn greets() {{\n        assert_eq!(alone::one(), {expected});\n    }}\n}}\n"
    )
}

/// Test 12.
#[test]
fn fine_alone_broken_together() {
    let project = Project::new();
    let manifest = fs::read_to_string(project.owner().join("apps/greeter/Cargo.toml")).unwrap();
    let manifest = format!("{manifest}alone = {{ path = \"../../crates/alone\" }}\n");
    write(&project.owner().join("apps/greeter/Cargo.toml"), &manifest);
    let lock = fs::read_to_string(project.owner().join("Cargo.lock")).unwrap();
    let lock = lock.replace(
        "name = \"greeter\"\nversion = \"0.1.0\"\ndependencies = [\n",
        "name = \"greeter\"\nversion = \"0.1.0\"\ndependencies = [\n \"alone\",\n",
    );
    write(&project.owner().join("Cargo.lock"), &lock);
    project.git(&["commit", "--quiet", "--all", "-m", "Use alone"]);

    // One changes what a function returns. The other begins to rely on what it returned before.
    finished_task(&project, "returns-two", &[("crates/alone/src/lib.rs", TWO)]);
    finished_task(
        &project,
        "relies-on-one",
        &[("apps/greeter/src/main.rs", &uses_alone(1))],
    );
    let before = project.owner_state();
    for branch in ["task/returns-two", "task/relies-on-one"] {
        assert!(
            combine(&project.engine, &project.owner(), &[branch]).ready,
            "{branch}"
        );
    }
    let combined = combine(
        &project.engine,
        &project.owner(),
        &["task/returns-two", "task/relies-on-one"],
    );
    assert!(!combined.ready && combined.conflicts.is_empty() && combined.commit.is_none());
    let result = combined.result.unwrap();
    let failure = result.failure.unwrap();
    assert_eq!(failure.name, "greeter::greeter$tests::greets");
    assert_eq!(
        (failure.actual.as_deref(), failure.expected.as_deref()),
        (Some("2"), Some("1"))
    );
    let error = project
        .engine
        .merge(&project.owner(), &result.run)
        .unwrap_err();
    assert!(matches!(error, Error::DidNotPass(_)), "{error}");
    assert_eq!(project.owner_state(), before);

    // The failure can be replayed, although no branch holds this tree.
    let bundle = result.bundle.unwrap();
    assert_eq!(failure.replay, Some(format!("doma replay {bundle}")));
    let replayed = project
        .engine
        .replay(
            &project.owner(),
            Path::new(&bundle),
            &mut |_| {},
            &Cancel::new(),
        )
        .unwrap();
    assert!(replayed.same_failure, "{replayed:#?}");
}

#[test]
fn a_combined_tree_that_passed_can_be_merged() {
    let project = Project::new();
    finished_task(&project, "one", &[("crates/alone/src/lib.rs", TWO)]);
    finished_task(&project, "two", &[("crates/schema/src/lib.rs", FIXED)]);
    let combined = combine(&project.engine, &project.owner(), &["task/one", "task/two"]);
    assert!(combined.ready);
    let commit = combined.commit.unwrap();
    let run = combined.result.unwrap().run;
    // The owner has the branch open. Doma says what to do and leaves the folder alone.
    let before = project.owner_state();
    let merged = project.engine.merge(&project.owner(), &run).unwrap();
    assert!(!merged.moved);
    assert_eq!(merged.next, Some(format!("git merge --ff-only {commit}")));
    assert_eq!(project.owner_state(), before);
    // Somewhere else, it moves by itself.
    project.git(&["switch", "--quiet", "--detach"]);
    let merged = project.engine.merge(&project.owner(), &run).unwrap();
    assert!(merged.moved);
    assert_eq!(project.git(&["rev-parse", "main"]), commit);
    assert_eq!(
        project.git(&["log", "--format=%s", "--first-parent", "main"]),
        "Merge task/two\nMerge task/one\nStart"
    );
    // `main` has moved, so the same check says nothing any more.
    assert_eq!(
        project
            .engine
            .merge(&project.owner(), &run)
            .unwrap_err()
            .code(),
        "refused"
    );
}

#[test]
fn a_new_commit_makes_a_combined_check_worthless() {
    let project = Project::new();
    finished_task(&project, "one", &[("crates/alone/src/lib.rs", TWO)]);
    let run = combine(&project.engine, &project.owner(), &["task/one"])
        .result
        .unwrap()
        .run;
    project.git(&["commit", "--quiet", "--allow-empty", "-m", "Later"]);
    let error = project.engine.merge(&project.owner(), &run).unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("New commits have arrived on main"),
        "{error}"
    );
}

#[test]
fn edits_to_the_same_line_are_named() {
    let project = Project::new();
    finished_task(&project, "one", &[("crates/alone/src/lib.rs", TWO)]);
    finished_task(
        &project,
        "two",
        &[(
            "crates/alone/src/lib.rs",
            "pub fn one() -> u32 {\n    3\n}\n",
        )],
    );
    let combined = combine(&project.engine, &project.owner(), &["task/one", "task/two"]);
    assert_eq!(combined.conflicts, ["crates/alone/src/lib.rs"]);
    assert_eq!(combined.conflicting_branch.as_deref(), Some("task/two"));
    assert!(!combined.ready && combined.result.is_none());
}

/// Test 6.
#[test]
fn someone_elses_failure() {
    let project = Project::new();
    let task = project.start("sends", None);
    let test = task.worktree.join("crates/alone/tests/new.rs");
    write(
        &test,
        "#[test]\nfn is_two() {\n    assert_eq!(alone::one(), 2);\n}\n",
    );
    write(
        &task.worktree.join("crates/alone/picture.bin"),
        "\u{0}\u{1}binary\u{0}",
    );
    let result = project.check(&task, &["crates/alone"], &[]);
    let sent = project.folder.path().join("sent.doma");
    fs::copy(result.bundle.as_ref().unwrap(), &sent).unwrap();
    // The first workspace moves on.
    fs::remove_file(&test).unwrap();
    write(&task.worktree.join("crates/alone/src/lib.rs"), TWO);

    // The second agent has a clone and a state folder of its own.
    let other = project.folder.path().join("clone");
    project.git(&["clone", "--quiet", ".", &other.display().to_string()]);
    write(&other.join("staged.txt"), "staged\n");
    git(&other, &["add", "staged.txt"]);
    let index = fs::read(other.join(".git/index")).unwrap();
    let engine = engine(&project.folder.path().join("other-state"));
    let replayed = engine
        .replay(&other, &sent, &mut |_| {}, &Cancel::new())
        .unwrap();
    assert!(replayed.same_failure, "{replayed:#?}");
    assert_eq!(replayed.result.tree, result.tree);
    assert_eq!(replayed.result.failure.unwrap().name, "alone::new$is_two");
    assert_eq!(fs::read(other.join(".git/index")).unwrap(), index);
    assert_eq!(git(&other, &["status", "--porcelain"]), "A  staged.txt");

    // Nothing in the bundle says where it was made.
    let content = fs::read(&sent).unwrap();
    let text = String::from_utf8_lossy(&content).into_owned();
    assert!(!text.contains(&project.folder.path().display().to_string()));
}

/// The other side can look at what the case did, and not only run it again.
#[test]
fn what_a_case_left_behind_goes_along() {
    let project = Project::new();
    let task = project.start("leaves", None);
    write(&task.worktree.join("tests/run-case.sh"), LEAVES_FILES);
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    let result = project.check(&task, &[], &[]);
    let left = result.cases[0].bundle.as_ref().unwrap();
    let state = Path::new(left).ancestors().nth(3).unwrap();
    assert!(state.join("runs").is_dir() && !state.join("snapshots").exists());
    assert_eq!(fs::read_to_string(left).unwrap(), "input events\n");
    let failure = result.failure.unwrap();
    assert_eq!(failure.at.as_deref(), Some("tests/a.toml:3"));
    let picture = failure.picture.unwrap();
    assert_eq!(fs::read_to_string(picture).unwrap(), "picture\n");

    let bundle = fs::File::open(result.bundle.unwrap()).unwrap();
    let mut bundle = tar::Archive::new(bundle);
    let mut entries = bundle.entries().unwrap().map(Result::unwrap);
    let mut left = entries
        .find(|entry| {
            entry.path().unwrap().as_ref() == Path::new("cases/explorer.persistence.doma")
        })
        .unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut left, &mut text).unwrap();
    assert_eq!(text, "input events\n");
}

#[test]
fn a_damaged_bundle_is_refused() {
    let project = Project::new();
    let task = project.start("bad", None);
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        "pub fn one() -> u32 {\n    \"\"\n}\n",
    );
    let bundle = project.check(&task, &[], &[]).bundle.unwrap();
    let replay = |path: &Path| {
        project
            .engine
            .replay(&project.owner(), path, &mut |_| {}, &Cancel::new())
    };
    // A failed build is a failure like any other.
    assert!(replay(Path::new(&bundle)).unwrap().same_failure);
    let content = fs::read(&bundle).unwrap();
    let broken = project.folder.path().join("broken.doma");
    let at = content
        .windows(5)
        .position(|part| part == b"+    ")
        .unwrap();
    let mut changed = content.clone();
    changed[at + 5] = b'x';
    for text in [&content[..700], &changed, b"nothing", b""] {
        fs::write(&broken, text).unwrap();
        let error = replay(&broken).unwrap_err().to_string();
        assert!(
            error.contains("can't be replayed") || error.contains("Doma couldn't"),
            "{error}"
        );
    }
}

/// What CI runs, on a clone without any task.
#[test]
fn a_commit_can_be_checked_without_a_task() {
    let project = Project::new();
    let check = |since: Option<&str>| {
        let options = options(&[], &[]);
        project
            .engine
            .check_commit(
                &project.owner(),
                "HEAD",
                since,
                &options,
                &mut |_| {},
                &Cancel::new(),
            )
            .unwrap()
    };
    let result = check(None);
    assert!(!result.passed);
    assert_eq!((result.tests.passed, result.cases.len()), (4, 1));
    write(&project.owner().join("crates/alone/src/lib.rs"), TWO);
    project.git(&["commit", "--quiet", "--all", "-m", "Two"]);
    let result = check(Some("HEAD~1"));
    assert!(result.passed && result.cases.is_empty());
}
