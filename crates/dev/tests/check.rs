//! From a failing case to a commit: `start`, `check` and `commit` (docs/DEVELOPMENT.md, tests 11 and 13).

mod common;

use common::*;
use doma_dev::{Cancel, CheckOptions, Error, Progress, StartOptions};
use std::fs;

#[test]
fn a_task_begins_with_a_baseline_and_leaves_the_owner_alone() {
    let project = Project::new();
    write(
        &project.owner().join("docs/README.md"),
        "# Edited by the owner\n",
    );
    write(&project.owner().join("staged.txt"), "staged by the owner\n");
    project.git(&["add", "staged.txt"]);
    let before = project.owner_state();

    let options = StartOptions {
        name: "explorer-inheritance".into(),
        case: Some("explorer.persistence".into()),
        ..StartOptions::default()
    };
    let started = project
        .engine
        .start(&project.owner(), &options, &mut |_| {}, &Cancel::new())
        .unwrap();
    let task = &started.task;
    assert_eq!(project.owner_state(), before);
    assert_eq!(
        started.not_committed.len(),
        2,
        "{:?}",
        started.not_committed
    );

    // Everything another agent needs to go on.
    assert_eq!(task.branch, "task/explorer-inheritance");
    assert_eq!(task.scope, "A subfolder is kept with its parent");
    assert_eq!(task.base, project.git(&["rev-parse", "HEAD"]));
    assert_eq!(
        task.next,
        "doma dev inspect --id explorer.persistence --json"
    );
    assert_eq!(
        git(&task.worktree, &["branch", "--show-current"]),
        task.branch
    );
    assert_eq!(git(&task.worktree, &["status", "--porcelain"]), "");
    let baseline = task.baseline.as_ref().unwrap();
    assert!(!baseline.passed);
    let failure = baseline.failure.as_ref().unwrap();
    assert_eq!(
        (failure.expected.as_deref(), failure.actual.as_deref()),
        (Some("inherited"), Some("temporary"))
    );
    assert_eq!(
        failure.at.as_deref(),
        Some("tests/cases/explorer/persistence.toml")
    );
    assert_eq!(task.known_failures, ["explorer.persistence"]);
    assert_eq!(
        project.engine.task_at(&task.worktree.join("apps")).unwrap(),
        *task
    );

    let error = project
        .engine
        .start(&project.owner(), &options, &mut |_| {}, &Cancel::new())
        .unwrap_err();
    assert_eq!(error.code(), "refused");
    let options = StartOptions {
        name: "other".into(),
        case: Some("explorer.persistance".into()),
        ..StartOptions::default()
    };
    let error = project
        .engine
        .start(&project.owner(), &options, &mut |_| {}, &Cancel::new())
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Did you mean \"explorer.persistence\"?"),
        "{error}"
    );
    assert_eq!(project.engine.tasks().unwrap().len(), 1);
}

#[test]
fn from_a_failing_case_to_a_commit() {
    let project = Project::new();
    let task = project.start("fix", Some("explorer.persistence"));
    let schema = task.worktree.join("crates/schema/src/lib.rs");

    // A first try that doesn't help. The case fails as it did before.
    write(
        &schema,
        "pub fn state() -> &'static str {\n    \"persistent\"\n}\n",
    );
    let result = project.check(&task, &[], &[]);
    let failure = result.failure.clone().unwrap();
    assert!(!result.passed && failure.known);
    assert_eq!(failure.actual.as_deref(), Some("persistent"));
    let error = project
        .engine
        .commit(&task, &result.run, "No", &mut |_| {}, &Cancel::new())
        .unwrap_err();
    assert!(matches!(error, Error::DidNotPass(_)), "{error}");

    write(&schema, FIXED);
    write(
        &task.worktree.join("crates/schema/tests/new.rs"),
        "#[test]\nfn is_new() {}\n",
    );
    let (result, said) = project.check_with(&task, &CheckOptions::default());
    assert!(result.passed, "{result:?}");
    assert_eq!(
        result.left_out,
        ["crates/schema/tests/new.rs (new, add it with --include)"]
    );
    // Tests of every app that uses the schema, and none of the crate on its own.
    assert_eq!(result.tests.passed, 2);
    assert!(
        said.iter().any(
            |p| matches!(p, Progress::Planned { why } if why[0].starts_with("Failed last time"))
        )
    );
    let why = result.why.join("\n");
    assert!(why.contains("crates/schema/src/lib.rs changed: tests of schema and of explorer and greeter, which use it"), "{why}");

    let result = project.check(&task, &["crates/schema/tests/new.rs"], &[]);
    assert!(result.passed && !result.reused);
    assert_eq!(result.tests.passed, 3);
    let committed = project
        .engine
        .commit(
            &task,
            &result.run,
            "Show it\n\nFinally.",
            &mut |_| {},
            &Cancel::new(),
        )
        .unwrap();
    assert!(!committed.checked_again);
    assert_eq!(
        committed.files,
        ["crates/schema/src/lib.rs", "crates/schema/tests/new.rs"]
    );
    assert_eq!(Some(&committed.tree), result.tree.as_ref());
    let show = git(
        &task.worktree,
        &[
            "show",
            "--no-patch",
            "--format=%T%n%P%n%an <%ae>%n%B",
            "HEAD",
        ],
    );
    assert_eq!(
        show,
        format!(
            "{}\n{}\nAmber <amber@example.org>\nShow it\n\nFinally.",
            committed.tree, task.base
        )
    );
    assert_eq!(git(&task.worktree, &["status", "--porcelain"]), "");
    assert!(!project.owner_state().3, "a hook ran");

    // The next check starts from there.
    let error = project
        .engine
        .commit(&task, &result.run, "Again", &mut |_| {}, &Cancel::new())
        .unwrap_err();
    assert!(error.to_string().contains("nothing to commit"), "{error}");
    let result = project.check(&project.engine.task("fix").unwrap(), &[], &[]);
    assert_eq!(
        result.why,
        [
            "This task is about explorer.persistence",
            "Nothing has changed since the last commit that passed"
        ]
    );
}

/// Test 11.
#[test]
fn an_edit_after_passing_is_checked_again() {
    let project = Project::new();
    write(
        &project.owner().join("docs/README.md"),
        "# Edited by the owner\n",
    );
    project.git(&["add", "docs/README.md"]);
    let owner = project.owner_state();
    let task = project.start("edit", None);
    let schema = task.worktree.join("crates/schema/src/lib.rs");
    write(&schema, FIXED);
    // Unrelated work: one edit that is staged, one new file that is staged, and one edit that isn't.
    write(&task.worktree.join("docs/README.md"), "# Staged\n");
    write(&task.worktree.join("notes.txt"), "Staged, too\n");
    git(&task.worktree, &["add", "docs/README.md", "notes.txt"]);
    write(&task.worktree.join("crates/alone/src/lib.rs"), "// Later\n");
    let staged = git(&task.worktree, &["diff", "--cached"]);

    let result = project.check(&task, &[], &["docs", "crates/alone"]);
    assert!(result.passed, "{result:?}");
    let expected = [
        "crates/alone/src/lib.rs (excluded)",
        "docs/README.md (excluded)",
        "notes.txt (new, add it with --include)",
    ];
    assert_eq!(result.left_out, expected);

    let edited = format!("{FIXED}// One more line\n");
    write(&schema, &edited);
    let mut said = Vec::new();
    let committed = project
        .engine
        .commit(
            &task,
            &result.run,
            "Fix",
            &mut |p| said.push(p),
            &Cancel::new(),
        )
        .unwrap();
    assert!(committed.checked_again && committed.run != result.run);
    assert_eq!(
        project.engine.result(&committed.run).unwrap().tree,
        Some(committed.tree.clone())
    );
    assert_eq!(committed.files, ["crates/schema/src/lib.rs"]);
    assert_eq!(
        git(&task.worktree, &["show", "HEAD:crates/schema/src/lib.rs"]),
        edited.trim_end()
    );
    // What was staged is still staged, and nothing else is.
    assert_eq!(git(&task.worktree, &["diff", "--cached"]), staged);
    let status = git(&task.worktree, &["status", "--porcelain"]);
    assert_eq!(
        status,
        " M crates/alone/src/lib.rs\nM  docs/README.md\nA  notes.txt"
    );
    assert_eq!(project.owner_state(), owner);

    // An edit that breaks something is never committed, however well the last run went.
    write(
        &schema,
        "pub fn state() -> &'static str {\n    \"broken\"\n}\n",
    );
    let head = git(&task.worktree, &["rev-parse", "HEAD"]);
    let error = project
        .engine
        .commit(&task, &committed.run, "Break", &mut |_| {}, &Cancel::new())
        .unwrap_err();
    let Error::DidNotPass(result) = error else {
        panic!("{error}");
    };
    assert_eq!(
        result.failure.unwrap().name,
        "greeter::greeter$tests::greets"
    );
    assert_eq!(git(&task.worktree, &["rev-parse", "HEAD"]), head);
}

/// Test 13, as far as a check goes.
#[test]
fn a_color_runs_no_rust_and_a_schema_runs_every_app() {
    let project = Project::new();
    let task = project.start("color", None);
    write(
        &task.worktree.join("crates/schema/look/colors.toml"),
        "accent = \"#ff0000\"\n",
    );
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    let result = project.check(&task, &[], &["crates/schema/src"]);
    assert_eq!(
        result.why,
        ["crates/schema/look/colors.toml changed (colors): the cases explorer.persistence"]
    );
    assert_eq!((result.tests.passed, result.cases.len()), (0, 1));

    let result = project.check(&task, &[], &[]);
    assert!(result.passed);
    // `schema` itself has lost its test in the edit.
    assert_eq!((result.tests.passed, result.cases.len()), (2, 1));
    // A file that nobody has put on the map runs everything.
    write(&task.worktree.join("assets/new.svg"), "<svg/>\n");
    let result = project.check(&task, &["assets"], &[]);
    assert_eq!(
        result.why,
        ["assets/new.svg changed and isn't on the map: the full suite"]
    );
    assert_eq!(result.tests.passed, 3);
}

#[test]
fn the_same_check_counts_only_if_everything_is_the_same() {
    let project = Project::new();
    let task = project.start("same", None);
    let alone = task.worktree.join("crates/alone/src/lib.rs");
    write(
        &alone,
        &fs::read_to_string(&alone)
            .unwrap()
            .replace("fn is_one", "fn is_still_one"),
    );
    let first = project.check(&task, &[], &[]);
    assert!(first.passed && !first.reused);
    let again = project.check(&task, &[], &[]);
    assert!(again.reused);
    assert_eq!(again.run, first.run);
    let forced = CheckOptions {
        again: true,
        ..CheckOptions::default()
    };
    assert_ne!(project.check_with(&task, &forced).0.run, first.run);
    // Another base, although the files are the same.
    git(
        &task.worktree,
        &["commit", "--quiet", "--allow-empty", "-m", "By hand"],
    );
    assert!(!project.check(&task, &[], &[]).reused);
}

#[test]
fn a_failed_build_says_where() {
    let project = Project::new();
    let task = project.start("broken", None);
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        "pub fn one() -> u32 {\n    \"1\"\n}\n",
    );
    let result = project.check(&task, &[], &[]);
    let failure = result.failure.unwrap();
    assert_eq!(failure.code, "build-failed");
    assert_eq!(failure.at.as_deref(), Some("crates/alone/src/lib.rs:2:5"));
    // A manifest that Cargo can't even read is a result, too.
    write(&task.worktree.join("crates/alone/Cargo.toml"), "[package\n");
    let result = project.check(&task, &[], &[]);
    let failure = result.failure.unwrap();
    assert_eq!(failure.code, "build-failed");
    assert!(
        failure.message.contains("crates/alone/Cargo.toml"),
        "{}",
        failure.message
    );
}

#[test]
fn examples_in_the_documentation_are_tests() {
    let project = Project::new();
    let task = project.start("docs", None);
    let source = |result: u32| {
        format!(
            "/// ```\n/// assert_eq!(alone::one(), {result});\n/// ```\npub fn one() -> u32 {{\n    1\n}}\n"
        )
    };
    write(&task.worktree.join("crates/alone/src/lib.rs"), &source(2));
    let result = project.check(&task, &[], &[]);
    let failure = result.failure.unwrap();
    assert_eq!(failure.at.as_deref(), Some("crates/alone/src/lib.rs:1"));
    assert_eq!(
        (failure.actual.as_deref(), failure.expected.as_deref()),
        (Some("1"), Some("2"))
    );
    write(&task.worktree.join("crates/alone/src/lib.rs"), &source(1));
    let result = project.check(&task, &[], &[]);
    assert!(result.passed);
    assert_eq!(result.tests.passed, 1);
}

#[test]
fn a_misspelled_file_stops_the_check() {
    let project = Project::new();
    let task = project.start("typo", None);
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        "pub fn one() -> u32 {\n    1\n}\n",
    );
    write(&task.worktree.join("key.secret"), "ignored\n");
    let check = |include: &[&str], exclude: &[&str]| {
        project.engine.check(
            &task,
            &options(include, exclude),
            &mut |_| {},
            &Cancel::new(),
        )
    };
    let error = check(&[], &["crates/alone/src/lib.r"]).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Did you mean \"crates/alone/src/lib.rs\"?"),
        "{error}"
    );
    assert_eq!(
        check(&["crates/new.rs"], &[]).unwrap_err().code(),
        "not-found"
    );
    assert_eq!(
        check(&["../doma/.git/config"], &[]).unwrap_err().code(),
        "refused"
    );
    // A file that Git ignores goes along if it is named, and never with a folder.
    let result = project.check(&task, &["."], &[]);
    assert!(result.passed && result.left_out.is_empty());
    let tree = result.tree.unwrap();
    assert!(
        !project
            .git(&["ls-tree", "-r", "--name-only", &tree])
            .contains("key.secret")
    );
    let tree = project
        .check(&task, &["key.secret"], &["crates/alone"])
        .tree
        .unwrap();
    assert!(
        project
            .git(&["ls-tree", "-r", "--name-only", &tree])
            .contains("key.secret")
    );
}

#[test]
fn a_task_can_be_finished() {
    let project = Project::new();
    let task = project.start("done", None);
    write(&task.worktree.join("crates/alone/src/lib.rs"), "\n");
    let error = project.engine.finish(&task, false).unwrap_err();
    assert!(
        error.to_string().contains("crates/alone/src/lib.rs"),
        "{error}"
    );
    let status = project.engine.status(&task).unwrap();
    assert_eq!(status.changed, ["crates/alone/src/lib.rs"]);
    assert!(status.diff.contains("-pub fn one()"));
    project.engine.finish(&task, true).unwrap();
    assert!(!task.worktree.exists());
    assert!(project.engine.tasks().unwrap().is_empty());
    // The branch stays, and Git doesn't miss a worktree.
    assert!(
        project
            .git(&["branch", "--list", "task/done"])
            .contains("task/done")
    );
    assert_eq!(project.git(&["worktree", "list"]).lines().count(), 1);
}

#[test]
fn a_test_that_hangs_is_named() {
    let project = Project::new();
    let task = project.start("hang", None);
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        "#[test]\nfn hangs() {\n    loop {\n        std::thread::park();\n    }\n}\n",
    );
    // Long enough to build, on a computer that may be busy.
    let failure = [6, 30, 120].iter().find_map(|&seconds| {
        let options = CheckOptions {
            seconds,
            ..CheckOptions::default()
        };
        let failure = project.check_with(&task, &options).0.failure.unwrap();
        (failure.name == "alone::alone$hangs").then_some(failure)
    });
    assert_eq!(failure.unwrap().code, "timeout");
}

#[test]
fn a_cancelled_check_leaves_nothing() {
    let project = Project::new();
    let task = project.start("cancel", None);
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    let cancel = Cancel::new();
    let mut stop = |progress| {
        if matches!(progress, Progress::Output { .. }) {
            cancel.cancel();
        }
    };
    let error = project
        .engine
        .check(&task, &CheckOptions::default(), &mut stop, &cancel)
        .unwrap_err();
    assert_eq!(error.code(), "cancelled");
    let runs = fs::read_dir(project.folder.path().join("state/runs")).unwrap();
    assert!(
        runs.flatten()
            .all(|entry| entry.file_name() == "by-identity")
    );
    // The next one works in the same place.
    assert!(project.check(&task, &[], &[]).passed);
}

#[test]
fn a_new_dependency_needs_a_new_lock_file() {
    let project = Project::new();
    let task = project.start("lock", None);
    let manifest = task.worktree.join("apps/greeter/Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    write(
        &manifest,
        &format!("{text}alone = {{ path = \"../../crates/alone\" }}\n"),
    );
    let failure = project.check(&task, &[], &[]).failure.unwrap();
    assert!(
        failure.message.contains("cargo update --workspace"),
        "{}",
        failure.message
    );
    project
        .engine
        .fetch(&task, &mut |_| {}, &Cancel::new())
        .unwrap();
    let result = project.check(&task, &[], &[]);
    assert!(result.passed, "{result:?}");
}

/// Each case would build the same programs again, only to fail in the same way.
#[test]
fn one_case_is_enough_to_see_that_nothing_builds() {
    let project = Project::new();
    let task = project.start("broken", None);
    write(&task.worktree.join("tests/run-case.sh"), "exit 1\n");
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    let second = "tests/cases/explorer/second.toml";
    write(&task.worktree.join(second), "schema = 1\n");
    let result = project.check(&task, &[second], &[]);
    assert_eq!(result.cases.len(), 2, "{result:?}");
    // Both go first now, and the first one says it all.
    write(&task.worktree.join("tests/run-case.sh"), "exit 8\n");
    let result = project.check(&task, &[second], &[]);
    assert_eq!(result.cases.len(), 1, "{result:?}");
}

/// Cargo would take the line out, and a case that calls it can't change the source.
#[test]
fn a_line_too_many_in_the_lock_file_does_no_harm() {
    let project = Project::new();
    let task = project.start("leftover", None);
    let lock = task.worktree.join("Cargo.lock");
    let text = fs::read_to_string(&lock).unwrap();
    let text = format!("{text}\n[[package]]\nname = \"zombie\"\nversion = \"0.1.0\"\n");
    write(&lock, &text);
    write(
        &task.worktree.join("tests/run-case.sh"),
        "cargo build --quiet --package explorer && echo '{\"passed\":true}'\n",
    );
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    let result = project.check(&task, &[], &[]);
    assert!(result.passed, "{result:?}");
    assert_eq!(result.cases.len(), 1);
    assert_eq!(fs::read_to_string(&lock).unwrap(), text);
}

/// A second task begins with what the first one has built from the owner's commit.
#[test]
fn finished_dependencies_are_shared() {
    let project = Project::new();
    project.start("first", Some("explorer"));
    let options = StartOptions {
        name: "second".into(),
        case: Some("explorer".into()),
        ..StartOptions::default()
    };
    let mut said = Vec::new();
    let second = project
        .engine
        .start(
            &project.owner(),
            &options,
            &mut |p| said.push(p),
            &Cancel::new(),
        )
        .unwrap();
    assert!(
        said.iter().any(
            |p| matches!(p, Progress::Step { text } if text.contains("finished dependencies"))
        )
    );
    assert_eq!(second.task.known_failures, ["explorer.persistence"]);
}

#[test]
fn a_start_that_fails_leaves_nothing() {
    let project = Project::new();
    write(&project.owner().join("tests/map.toml"), "schema = 1\n");
    project.git(&["commit", "--quiet", "--all", "-m", "No command"]);
    let options = StartOptions {
        name: "none".into(),
        case: Some("explorer".into()),
        ..StartOptions::default()
    };
    for _ in 0..2 {
        let error = project
            .engine
            .start(&project.owner(), &options, &mut |_| {}, &Cancel::new())
            .unwrap_err();
        assert!(
            error.to_string().contains("Add a command to [cases]"),
            "{error}"
        );
    }
    assert!(project.engine.tasks().unwrap().is_empty());
    assert_eq!(project.git(&["branch", "--list", "task/*"]), "");
    assert_eq!(project.git(&["worktree", "list"]).lines().count(), 1);
}

/// What an agent has built never ends up in the build of another one.
#[test]
fn dependencies_from_a_branch_of_an_agent_stay_there() {
    let project = Project::new();
    let task = project.start("agent", None);
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    let run = project.check(&task, &[], &[]).run;
    let commit = project
        .engine
        .commit(&task, &run, "Fix", &mut |_| {}, &Cancel::new())
        .unwrap()
        .commit;
    let options = StartOptions {
        name: "on-top".into(),
        case: Some("explorer".into()),
        base: Some(commit),
        ..StartOptions::default()
    };
    project
        .engine
        .start(&project.owner(), &options, &mut |_| {}, &Cancel::new())
        .unwrap();
    let shared = fs::read_dir(project.folder.path().join("state/dependencies")).unwrap();
    assert_eq!(
        shared
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .count(),
        0
    );
}

/// A retry that passes doesn't wipe out the failure before it.
#[test]
fn a_test_that_fails_now_and_then_stays_on_record() {
    let project = Project::new();
    let task = project.start("flaky", None);
    // Fails the first time it runs, and never again.
    let test = r#"#[test]
fn comes_and_goes() {
    let marker = concat!(env!("CARGO_TARGET_TMPDIR"), "/ran-before");
    let first = !std::path::Path::new(marker).exists();
    std::fs::write(marker, "").unwrap();
    assert!(!first, "not yet");
}
"#;
    write(&task.worktree.join("crates/alone/tests/flaky.rs"), test);
    let first = project.check(&task, &["crates/alone"], &[]);
    assert!(!first.passed && first.failed_before.is_empty());
    let second = project.check(&task, &["crates/alone"], &[]);
    assert!(second.passed);
    assert_eq!(second.failed_before, [first.run.as_str()]);
    assert!(!project.engine.result(&first.run).unwrap().passed);
}
