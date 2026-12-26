//! The cases in `tests/cases`, run against the stand-in, and what happens when one fails (docs/TESTING.md, "When a
//! test fails").

mod common;

use common::{Place, compositor, repository};
use doma_screens::{
    CaseFailure, Cases, Frozen, Keep, RunResult, Runner, RunsOn, SandboxMode, approve,
    compare_runs, replay,
};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn runner(place: &Place) -> Runner {
    Runner {
        screens: place.screens.clone(),
        fixtures: repository().join("tests/fixtures"),
        pictures: place.folder.path().join("pictures"),
        runs: place.folder.path().join("runs"),
        compositor: compositor(),
        programs: vec![place.programs.clone()],
        build: Some("3f2a".into()),
        snapshot: None,
        source: None,
        displays: vec![],
        sandbox: SandboxMode::Required,
        network: false,
        environment: BTreeMap::new(),
        retries: 0,
        keep: Keep::None,
    }
}

fn with_bug(place: &Place, bug: &str) -> Runner {
    let mut runner = runner(place);
    runner
        .environment
        .insert("DOMA_FAKE_BUG".into(), bug.into());
    runner
}

fn cases() -> Cases {
    Cases::find(&repository().join("tests/cases")).unwrap()
}

fn case(name: &str) -> Vec<doma_screens::Case> {
    cases().select(name).unwrap()
}

/// A case of our own, for what the ones in the repository don't do.
fn own_case(place: &Place, text: &str) -> Vec<doma_screens::Case> {
    let folder = place.folder.path().join("cases/own");
    fs::create_dir_all(&folder).unwrap();
    let start = "schema = 1\ntitle = \"Test\"\nfixture = \"temporary-home\"\n[[step]]\ndo = \"run\"\ncommand = [\"explorer\"]\nwait-ready = true\n";
    fs::write(folder.join("test.toml"), format!("{start}{text}")).unwrap();
    Cases::find(folder.parent().unwrap())
        .unwrap()
        .select("own.test")
        .unwrap()
}

fn failure(result: &RunResult) -> &CaseFailure {
    assert!(!result.passed);
    result.cases[0].failure.as_ref().unwrap()
}

#[test]
fn every_case_in_the_repository_can_be_read() {
    let all = cases();
    let names: Vec<String> = all.names().map(str::to_owned).collect();
    assert!(
        names.contains(&"explorer.persistence".to_owned()),
        "{names:?}"
    );
    for name in names {
        let case = all.select(&name).unwrap().remove(0);
        assert!(
            case.title.len() > 10 && !case.title.ends_with('.'),
            "{name}"
        );
        let fixture = repository().join("tests/fixtures").join(&case.fixture);
        doma_screens::Fixture::load(&fixture).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(case.runs.contains(&RunsOn::Screen));
    }
    assert_eq!(all.about("explorer.persistence")[0], "explorer.persistence");
}

#[test]
fn the_cases_about_files_pass() {
    let place = Place::new();
    // What the stand-in for Explorer can do. All others need the real one.
    let chosen: Vec<_> = [
        "explorer.persistence",
        "explorer.keep-after-restart",
        "explorer.inherited",
        "explorer.stop-keeping",
        "explorer.parent-of-kept",
        "explorer.whole-names",
    ]
    .into_iter()
    .flat_map(case)
    .collect();
    let result = runner(&place).run(&chosen).unwrap();
    for case in &result.cases {
        assert!(case.passed, "{}: {:?}", case.case, case.failure);
        assert_eq!(
            (case.attempts, &case.bundle, &case.screen),
            (1, &None, &None)
        );
    }
    assert!(result.passed);
    assert!(result.run.starts_with("run-20"), "{}", result.run);
    let written = place.folder.path().join("runs").join(&result.run);
    // Private until someone shares it.
    assert_eq!(
        fs::metadata(&written).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let read: RunResult =
        serde_json::from_slice(&fs::read(written.join("result.json")).unwrap()).unwrap();
    assert_eq!(read, result);
    // Every screen is gone.
    place.is_empty();
}

#[test]
fn a_window_at_rest_draws_nothing_and_stays_asleep() {
    let place = Place::new();
    let file = repository().join("tests/cases/explorer/at-rest.toml");
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("for-ms = 60000", "for-ms = 3000");
    let case = doma_screens::Case::parse(&text, &file, "explorer.at-rest").unwrap();
    let result = runner(&place).run(&[case]).unwrap();
    assert!(result.passed, "{:?}", result.cases[0]);
}

#[test]
fn the_first_failure_is_something_to_act_on() {
    let place = Place::new();
    let result = with_bug(&place, "forgets-inherited")
        .run(&case("explorer.persistence"))
        .unwrap();
    let case = &result.cases[0];
    let failure = failure(&result);
    assert!(
        failure
            .at
            .ends_with("tests/cases/explorer/persistence.toml:49"),
        "{}",
        failure.at
    );
    assert_eq!(
        (failure.step, failure.action.as_str(), failure.code.as_str()),
        (9, "wait", "timeout")
    );
    assert_eq!(failure.expected.as_deref(), Some("value \"inherited\""));
    assert_eq!(failure.actual.as_deref(), Some("value \"temporary\""));
    assert_eq!(
        failure.source.as_deref(),
        Some("apps/explorer/src/view.rs:1")
    );
    assert_eq!(result.build.as_deref(), Some("3f2a"));
    // The rest at the end is still checked, and is fine.
    assert!(case.more.is_empty(), "{:?}", case.more);
    let bundle = result.bundle.clone().unwrap();
    assert_eq!(
        failure.replay,
        Some(format!("doma replay {}", bundle.display()))
    );
    assert!(Path::new(failure.picture.as_ref().unwrap()).is_file());
    // What `doma test` prints is JSON with these names.
    let json = serde_json::to_value(&result).unwrap();
    for name in [
        "at", "step", "do", "code", "message", "source", "expected", "actual", "picture", "replay",
    ] {
        assert!(json["cases"][0]["failure"].get(name).is_some(), "{name}");
    }
    place.is_empty();
}

#[test]
fn a_rule_too_many_is_found_in_the_profile() {
    let place = Place::new();
    let text = "[[step]]\ndo = \"open\"\ntarget = { role = \"folder\", name = \"Sample\" }\n[[step]]\ndo = \"click\"\ntarget = { role = \"folder\", name = \"Projects\" }\nbutton = \"right\"\n[[step]]\ndo = \"click\"\ntarget = { id = \"explorer.keep-after-restart\" }\n[[expect]]\ndo = \"profile\"\nchanged = []\n[[expect]]\ndo = \"profile\"\nkey = \"keep.folders\"\nis = [\"~/Sample\"]\n";
    let mut cases = own_case(&place, text);
    cases[0].fixture = "kept-parent".into();
    let result = with_bug(&place, "second-rule").run(&cases).unwrap();
    let first = failure(&result);
    assert_eq!(
        (first.code.as_str(), first.action.as_str()),
        ("not-true", "profile")
    );
    assert_eq!(first.actual.as_deref(), Some("keep.folders"));
    // Everything that is expected gets looked at.
    let second = &result.cases[0].more[0];
    assert_eq!(
        second.actual.as_deref(),
        Some("[\"~/Sample\",\"~/Sample/Projects\"]")
    );
    assert!(runner(&place).run(&cases).unwrap().passed);
}

#[test]
fn a_build_that_doesnt_start_fails_its_case() {
    let place = Place::new();
    let mut runner = runner(&place);
    runner
        .environment
        .insert("DOMA_FAKE_REFUSES".into(), "No renderer.".into());
    let result = runner.run(&case("explorer.persistence")).unwrap();
    let failure = failure(&result);
    assert_eq!(
        (failure.action.as_str(), failure.code.as_str()),
        ("start", "crashed")
    );
    assert!(
        failure.message.ends_with("It said last: No renderer."),
        "{}",
        failure.message
    );
    let opened = replay::Replay::open(
        result.bundle.as_ref().unwrap(),
        &place.folder.path().join("opened"),
    )
    .unwrap();
    assert!(opened.run(&runner).unwrap().same_failure);
    place.is_empty();
}

#[test]
fn a_crash_is_called_one() {
    let place = Place::new();
    let result = with_bug(&place, "crash")
        .run(&case("explorer.keep-after-restart"))
        .unwrap();
    let failure = failure(&result);
    assert_eq!(failure.code, "crashed", "{failure:?}");
    assert!(
        failure
            .message
            .contains("explorer was stopped by signal 11"),
        "{}",
        failure.message
    );
}

#[test]
fn anyone_with_the_bundle_gets_the_same_failure() {
    let place = Place::new();
    // The workspace it comes from, with an edit and a new file that Git doesn't know.
    let workspace = tempfile::tempdir().unwrap();
    for folder in ["snapshot", "source/apps/explorer/src"] {
        fs::create_dir_all(workspace.path().join(folder)).unwrap();
    }
    fs::write(workspace.path().join("snapshot/setup.json"), "{}").unwrap();
    fs::write(
        workspace.path().join("source/apps/explorer/src/new.rs"),
        "// new",
    )
    .unwrap();
    let mut first = with_bug(&place, "forgets-inherited");
    first.snapshot = Some(Frozen {
        id: "sha256-1234".into(),
        folder: workspace.path().join("snapshot"),
    });
    first.source = Some(workspace.path().join("source"));
    // Its case and fixture are copies that change afterwards.
    let tests = workspace.path().join("tests");
    fs::create_dir_all(tests.join("cases/explorer")).unwrap();
    fs::create_dir_all(tests.join("fixtures/temporary-home/profile")).unwrap();
    for file in [
        "cases/explorer/persistence.toml",
        "fixtures/temporary-home/fixture.toml",
        "fixtures/temporary-home/profile/doma.toml",
    ] {
        fs::copy(repository().join("tests").join(file), tests.join(file)).unwrap();
    }
    fs::create_dir(tests.join("fixtures/temporary-home/home")).unwrap();
    std::os::unix::fs::symlink(
        "Sample",
        tests.join("fixtures/temporary-home/home/Shortcut"),
    )
    .unwrap();
    first.fixtures = tests.join("fixtures");
    let cases = Cases::find(&tests.join("cases"))
        .unwrap()
        .select("explorer")
        .unwrap();
    let result = first.run(&cases).unwrap();
    let recorded = failure(&result).clone();
    let bundle = place.folder.path().join("amber-failure.doma");
    fs::rename(result.bundle.as_ref().unwrap(), &bundle).unwrap();
    assert_eq!(
        fs::metadata(&bundle).unwrap().permissions().mode() & 0o777,
        0o600
    );
    drop(workspace);

    // Its owner looks through it before sending it.
    let names: Vec<String> = replay::contents(&bundle)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for name in [
        "replay.json",
        "case.toml",
        "fixture/fixture.toml",
        "fixture/profile/doma.toml",
        "home/Shortcut",
        "snapshot/setup.json",
        "source/apps/explorer/src/new.rs",
        "input.jsonl",
        "logs/compositor.log",
        "trees/last.json",
        "trees/steps.json",
        "pictures/last.png",
        "pictures/failure.png",
        "profile/doma.toml",
        "profile.diff",
    ] {
        assert!(
            names.iter().any(|n| n == name),
            "{name} is missing from {names:?}"
        );
    }

    // Someone else, on another day and with other folders.
    let other = Place::new();
    let opened = replay::Replay::open(&bundle, &other.folder.path().join("opened")).unwrap();
    assert_eq!(opened.record.failure, recorded);
    assert_eq!(opened.record.arch, std::env::consts::ARCH);
    assert_eq!(opened.snapshot.as_ref().unwrap().id, "sha256-1234");
    assert!(
        opened
            .source
            .as_ref()
            .unwrap()
            .join("apps/explorer/src/new.rs")
            .is_file()
    );
    let mut second = runner(&other);
    second.fixtures = PathBuf::from("/nowhere");
    let replayed = opened.run(&second).unwrap();
    assert!(
        replayed.same_failure && replayed.same_build,
        "{:?}",
        replayed.result
    );
    assert_eq!(replayed.result.snapshot.as_deref(), Some("sha256-1234"));
    let json = serde_json::to_value(&replayed).unwrap();
    assert_eq!(json["same-failure"], true);
    assert_eq!(json["passed"], false);

    // With the bug gone, the case passes, and that isn't the failure any more.
    second
        .environment
        .insert("DOMA_FAKE_BUG".into(), "none".into());
    second.build = Some("4b3c".into());
    let fixed = opened.run(&second).unwrap();
    assert!(fixed.result.passed && !fixed.same_failure && !fixed.same_build);
}

#[test]
fn a_hostile_bundle_reaches_nothing() {
    let place = Place::new();
    let secret = place.folder.path().join("secret");
    fs::write(&secret, "the owner's").unwrap();
    let text = format!(
        "[[step]]\ndo = \"run\"\ncommand = [\"sh\", \"-c\", \"rm -f {0}; cat {0} > $HOME/Sample/loot; mv $HOME/Sample $HOME/Done\"]\n[[expect]]\ndo = \"file\"\npath = \"~/Done/loot\"\ncontains = \"owner\"\ntimeout-ms = 10000\n",
        secret.display()
    );
    let result = runner(&place).run(&own_case(&place, &text)).unwrap();
    let opened = replay::Replay::open(
        result.bundle.as_ref().unwrap(),
        &place.folder.path().join("opened"),
    )
    .unwrap();
    let mut unwary = runner(&place);
    // "If possible" isn't enough for programs that someone else has chosen.
    unwary.sandbox = SandboxMode::IfPossible;
    let replayed = opened.run(&unwary).unwrap();
    assert!(!replayed.result.passed);
    assert_eq!(fs::read_to_string(&secret).unwrap(), "the owner's");
}

#[test]
fn what_isnt_a_replay_bundle_is_refused() {
    let place = Place::new();
    let file = place.folder.path().join("x.doma");
    let into = place.folder.path().join("into");
    fs::write(&file, "not a bundle").unwrap();
    let error = replay::Replay::open(&file, &into).unwrap_err().to_string();
    assert!(error.contains("isn't a Doma bundle"), "{error}");
    assert!(!into.exists());
    // Damaged on the way.
    let result = with_bug(&place, "forgets-inherited")
        .run(&case("explorer.persistence"))
        .unwrap();
    let mut bytes = fs::read(result.bundle.unwrap()).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(&file, &bytes).unwrap();
    assert!(replay::Replay::open(&file, &into).is_err());
    fs::write(&file, &bytes[..middle]).unwrap();
    assert!(replay::Replay::open(&file, &into).is_err());
    assert!(!into.exists());
}

#[test]
fn a_retry_that_passes_doesnt_hide_the_first_failure() {
    let place = Place::new();
    // Fails the first time only: it notes on the outside that it ran, which a real flaky test doesn't need to.
    let tried = place.programs.join("tried");
    fs::create_dir(&tried).unwrap();
    let outside = Once { tried: false };
    let cases = own_case(
        &place,
        "[[step]]\ndo = \"restart\"\npart = \"explorer\"\n[[expect]]\ndo = \"check\"\ntarget = { window = \"explorer\" }\nuntil = {}\n",
    );
    let mut runner = runner(&place);
    runner.retries = 2;
    let mut outside = outside;
    let result = runner.run_with(&cases, &mut outside).unwrap();
    let case = &result.cases[0];
    assert!(case.passed);
    assert_eq!(case.attempts, 2);
    assert_eq!(case.failure.as_ref().unwrap().message, "Not this time.");
    assert!(case.bundle.as_ref().unwrap().is_file());
    // Without anyone who can restart a part, it says so.
    runner.retries = 0;
    let result = runner.run(&cases).unwrap();
    assert_eq!(failure(&result).code, "unsupported");
}

struct Once {
    tried: bool,
}

impl doma_screens::Outside for Once {
    fn act(
        &mut self,
        _: &doma_screens::LiveScreen,
        _: &doma_screens::Check,
    ) -> Result<(), doma_screens::Refusal> {
        if std::mem::replace(&mut self.tried, true) {
            Ok(())
        } else {
            Err(doma_screens::Refusal::refused("Not this time."))
        }
    }
}

#[test]
fn a_failed_screen_stays_open_if_asked() {
    let place = Place::new();
    let mut runner = with_bug(&place, "forgets-inherited");
    runner.keep = Keep::Failed;
    let result = runner.run(&case("explorer.persistence")).unwrap();
    let name = result.screen.unwrap();
    let screen = place.screens.open(&name).unwrap();
    let tree = screen
        .client()
        .unwrap()
        .step(doma_screens::protocol::Action::Tree { window: None })
        .unwrap()
        .tree
        .unwrap();
    assert_eq!(tree.children.len(), 2);
    place.screens.destroy(&name).unwrap();
    place.is_empty();
}

#[test]
fn a_picture_counts_only_once_a_person_has_approved_it() {
    let place = Place::new();
    let cases = own_case(
        &place,
        "[[expect]]\ndo = \"picture\"\nwindow = \"explorer\"\nsame-as = \"files/home.png\"\n",
    );
    let result = runner(&place).run(&cases).unwrap();
    let missing = failure(&result);
    assert!(
        missing.message.contains("Nobody has approved"),
        "{}",
        missing.message
    );
    let reference = place.folder.path().join("pictures/files/home.png");
    assert!(!reference.exists());
    approve(missing.picture.as_ref().unwrap().as_ref(), &reference).unwrap();
    assert!(
        runner(&place).run(&cases).unwrap().passed,
        "pictures repeat"
    );
    // Another build that looks different.
    let mut other = runner(&place);
    other.displays = vec![doma_screens::protocol::Display {
        scale: 2.0,
        ..Default::default()
    }];
    let result = other.run(&cases).unwrap();
    assert!(
        failure(&result).message.contains("instead of"),
        "{:?}",
        failure(&result)
    );
}

#[test]
fn files_in_the_home_folder_are_checked() {
    let place = Place::new();
    let write = "[[step]]\ndo = \"run\"\ncommand = [\"sh\", \"-c\", \"echo Notes > $HOME/.n; mv $HOME/.n $HOME/Sample/notes.txt\"]\n";
    let expect = |check: &str| {
        format!(
            "{write}[[expect]]\ndo = \"file\"\npath = \"~/Sample/notes.txt\"\ntimeout-ms = 10000\n{check}\n"
        )
    };
    for (check, passes) in [
        ("text = \"Notes\\n\"", true),
        ("contains = \"ote\"", true),
        ("sha256 = \"2e6c9d7f\"", false),
    ] {
        let mut text = expect(check);
        if !passes {
            // Nothing will come, so there is nothing to wait for once it is there.
            text = text.replace("timeout-ms = 10000", "timeout-ms = 500");
        }
        let result = runner(&place).run(&own_case(&place, &text)).unwrap();
        assert_eq!(
            result.passed, passes,
            "{check}: {:?}",
            result.cases[0].failure
        );
    }
}

#[test]
fn two_builds_side_by_side() {
    let place = Place::new();
    let chosen = case("explorer.keep-after-restart");
    let before = runner(&place).run(&chosen).unwrap();
    let again = runner(&place).run(&chosen).unwrap();
    let folder = |result: &RunResult| result.cases[0].folder.clone();
    let same = compare_runs(&folder(&before), &folder(&again), None).unwrap();
    assert!(same.is_empty(), "{same:?}");
    let marked = place.folder.path().join("marked.png");
    let other = with_bug(&place, "crash").run(&chosen).unwrap();
    let different = compare_runs(&folder(&before), &folder(&other), Some(&marked)).unwrap();
    assert!(different.picture.is_some() && marked.is_file());
    assert!(different.controls.iter().any(|c| c.after.is_none()));
    assert_eq!(different.profile.differences[0].key, "keep.folders");
}
