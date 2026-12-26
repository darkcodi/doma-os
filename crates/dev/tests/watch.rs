//! Running the case after every edit (tests 10 and 13), and finding the way from a control to its source.

mod common;

use common::*;
use doma_dev::{
    Cancel, Control, Engine, Inside, NewCase, Result, Runner, Shown, State, Task, WatchEvent, Work,
};
use std::fs;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// A screen that shows what the test wants, when the test wants it.
#[derive(Default)]
struct Screen {
    asked: Mutex<Vec<Work>>,
    /// Edits that may finish now.
    may_finish: Mutex<Vec<u64>>,
    changed: Condvar,
}

impl Screen {
    fn let_finish(&self, edit: u64) {
        self.may_finish.lock().unwrap().push(edit);
        self.changed.notify_all();
    }

    fn asked(&self, edit: u64) -> Work {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .find(|work| work.edit == edit)
            .cloned()
            .unwrap()
    }
}

impl Runner for Screen {
    /// Stubborn: goes on after it was cancelled.
    fn run(&self, work: &Work, _: &Inside) -> Result<Shown> {
        self.asked.lock().unwrap().push(work.clone());
        let allowed = self.may_finish.lock().unwrap();
        let wait = self
            .changed
            .wait_timeout_while(allowed, Duration::from_secs(60), |edits| {
                !edits.contains(&work.edit)
            });
        assert!(!wait.unwrap().1.timed_out());
        Ok(Shown {
            passed: true,
            frame: Some(work.edit * 100),
            ..Shown::default()
        })
    }
}

/// Watches while `test` runs, and stops afterwards.
fn watching(engine: &Engine, task: &Task, runner: Option<&dyn Runner>, test: impl FnOnce(&Events)) {
    let cancel = Cancel::new();
    let (sender, receiver): (Sender<WatchEvent>, _) = channel();
    std::thread::scope(|scope| {
        let stop = &cancel;
        let watch = scope.spawn(move || {
            engine.watch(
                task,
                runner,
                &mut |event| sender.send(event.clone()).unwrap(),
                stop,
            )
        });
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&Events(receiver))));
        cancel.cancel();
        watch.join().unwrap().unwrap();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    });
}

struct Events(Receiver<WatchEvent>);

impl Events {
    fn next(&self) -> WatchEvent {
        self.0
            .recv_timeout(Duration::from_secs(60))
            .expect("something should have happened")
    }

    fn until(&self, edit: u64, state: State) -> WatchEvent {
        loop {
            let event = self.next();
            if event.edit == edit && event.state == state {
                return event;
            }
            assert!(event.edit <= edit, "{event:?}");
        }
    }
}

/// Test 10.
#[test]
fn late_results_are_thrown_away() {
    let project = Project::new();
    let task = project.start("late", Some("explorer.persistence"));
    let schema = task.worktree.join("crates/schema/src/lib.rs");
    let screen = Screen::default();
    screen.let_finish(1);
    watching(&project.engine, &task, Some(&screen), |events| {
        assert_eq!(
            events.until(1, State::Passed).frame.unwrap().number,
            Some(100)
        );

        write(
            &schema,
            "pub fn state() -> &'static str {\n    \"first\"\n}\n",
        );
        events.until(2, State::Running);
        write(
            &schema,
            "pub fn state() -> &'static str {\n    \"second\"\n}\n",
        );
        let cancelled = events.until(2, State::Cancelled);
        assert!(cancelled.frame.unwrap().stale);
        events.until(3, State::Running);
        // The newer one is done first, the older one last.
        screen.let_finish(3);
        let passed = events.until(3, State::Passed);
        let frame = passed.frame.clone().unwrap();
        assert!(passed.passed());
        assert_eq!(
            (frame.number, frame.edit, frame.stale),
            (Some(300), 3, false)
        );
        assert_eq!(
            (Some(&frame.build), Some(&frame.run)),
            (passed.build.as_ref(), passed.run.as_ref())
        );
        assert_ne!(screen.asked(2).build, frame.build);
        screen.let_finish(2);

        // It doesn't compile: the frame from before is still there, and can't pass for this edit.
        write(&schema, "pub fn state() -> &'static str {\n");
        let failed = events.until(4, State::Failed);
        assert_eq!(failed.failure.as_ref().unwrap().code, "build-failed");
        assert_eq!(
            failed.failure.as_ref().unwrap().at.as_deref(),
            Some("crates/schema/src/lib.rs:1:34")
        );
        let stale = events.next();
        assert_eq!((stale.edit, stale.state), (4, State::Stale));
        let frame = stale.frame.clone().unwrap();
        assert!(frame.stale && frame.number == Some(300) && !stale.passed());
        assert_eq!(project.engine.watched(&task).unwrap(), Some(stale));
    });
    assert_eq!(project.engine.watched(&task).unwrap(), None);
    let log = fs::read_to_string(project.engine.watch_log(&task)).unwrap();
    // Nobody ever heard of the late result.
    assert!(!log.contains("\"number\":200"), "{log}");
}

/// Test 13, for the frame.
#[test]
fn a_color_shows_up_without_a_build() {
    let project = Project::new();
    // A check tests the crate with the colors. A watch still builds nothing for them.
    let map = project.owner().join("tests/map.toml");
    let text = fs::read_to_string(&map).unwrap();
    write(
        &map,
        &text.replace(
            "reload = true\n",
            "reload = true\npackages = [\"schema\"]\n",
        ),
    );
    project.git(&["commit", "--quiet", "--all", "-m", "Test colors, too"]);
    let task = project.start("color", Some("explorer.persistence"));
    let screen = Screen::default();
    (1..=4).for_each(|edit| screen.let_finish(edit));
    watching(&project.engine, &task, Some(&screen), |events| {
        events.until(1, State::Passed);
        assert_eq!(screen.asked(1).programs, ["explorer"]);
        write(
            &task.worktree.join("crates/schema/look/colors.toml"),
            "accent = \"#ff0000\"\n",
        );
        let states = [events.next(), events.next()].map(|event| (event.edit, event.state));
        assert_eq!(states, [(2, State::Running), (2, State::Passed)]);
        let work = screen.asked(2);
        assert!(work.reload && work.programs.is_empty());
        // Code builds what uses it. The crate that the case doesn't use isn't built.
        write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
        events.until(3, State::Building);
        events.until(3, State::Passed);
        assert_eq!(screen.asked(3).programs, ["explorer"]);
        // Saving the same text again is no edit, and neither is a file that Git ignores.
        write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
        write(&task.worktree.join("target/x"), "");
        write(
            &task.worktree.join("crates/alone/src/lib.rs"),
            "pub fn one() {}\n",
        );
        assert_eq!(events.until(4, State::Passed).edit, 4);
        assert!(screen.asked(4).programs.is_empty());
    });
}

#[test]
fn the_command_on_the_map_runs_the_case() {
    let project = Project::new();
    let task = project.start("command", Some("explorer.persistence"));
    watching(&project.engine, &task, None, |events| {
        let failed = events.until(1, State::Failed);
        assert_eq!(failed.failure.unwrap().actual.as_deref(), Some("temporary"));
        // Only one at a time.
        let second = project
            .engine
            .watch(&task, None, &mut |_| {}, &Cancel::new());
        assert_eq!(second.unwrap_err().code(), "busy");
        write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
        let passed = events.until(2, State::Passed);
        assert_eq!(passed.frame.unwrap().number, Some(1));
    });
    // The build belongs to the worktree of the task, which is as the editor left it.
    assert!(!task.worktree.join("target").exists());
}

/// The usual command would compile every program that has the colors in it.
#[test]
fn a_color_uses_the_programs_that_are_there() {
    let project = Project::new();
    let map = project.owner().join("tests/map.toml");
    let text = fs::read_to_string(&map).unwrap();
    let reload = r#"reload = ["sh", "-c", "echo '{\"passed\":true,\"frame\":7}' # {case}"]"#;
    write(
        &map,
        &text.replace("[uses]", &format!("{reload}\n\n[uses]")),
    );
    project.git(&["commit", "--quiet", "--all", "-m", "Load colors again"]);
    let task = project.start("reload", Some("explorer.persistence"));
    watching(&project.engine, &task, None, |events| {
        events.until(1, State::Failed);
        write(
            &task.worktree.join("crates/schema/look/colors.toml"),
            "accent = \"#ff0000\"\n",
        );
        let frame = events.until(2, State::Passed).frame.unwrap();
        assert_eq!((frame.number, frame.edit), (Some(7), 2));
        // Code needs the other one.
        write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
        let frame = events.until(3, State::Passed).frame.unwrap();
        assert_eq!((frame.number, frame.edit), (Some(1), 3));
    });
}

/// `doma test` says where the case left its files, and not which frame it saw.
#[test]
fn the_last_picture_of_a_case_is_its_frame() {
    let project = Project::new();
    let task = project.start("picture", Some("explorer.persistence"));
    write(
        &task.worktree.join("tests/run-case.sh"),
        r#"case=$DOMA_STATE/runs/run-1/explorer.persistence
mkdir -p $case/pictures $DOMA_STATE/snapshots/one/source
chmod -R a-w $DOMA_STATE/snapshots/one
echo picture > $case/pictures/last.png
echo '{"passed":true,"cases":[{"case":"explorer.persistence","passed":true,"folder":"'$case'"}]}'
"#,
    );
    watching(&project.engine, &task, None, |events| {
        let frame = events.until(1, State::Passed).frame.unwrap();
        assert_eq!((frame.number, frame.edit, frame.stale), (None, 1, false));
        let picture = frame.picture.unwrap();
        // Each edit would leave the whole source behind.
        let snapshots = picture.split("/runs/").next().unwrap().to_owned() + "/snapshots";
        assert_eq!(fs::read_dir(snapshots).unwrap().count(), 0);
        assert_eq!(fs::read_to_string(&picture).unwrap(), "picture\n");

        write(&task.worktree.join("crates/schema/src/lib.rs"), "pub fn");
        let stale = events.until(2, State::Stale).frame.unwrap();
        assert!(stale.stale && stale.picture == Some(picture));
    });
}

#[test]
fn somebody_else_can_stop_a_watch() {
    let project = Project::new();
    let task = project.start("stop", None);
    let (sender, receiver) = channel();
    std::thread::scope(|scope| {
        let watch = scope.spawn(|| {
            project.engine.watch(
                &task,
                None,
                &mut |event| sender.send(event.state).unwrap(),
                &Cancel::new(),
            )
        });
        while receiver.recv_timeout(Duration::from_secs(60)).unwrap() != State::Passed {}
        project.engine.stop_watch("stop").unwrap();
        watch.join().unwrap().unwrap();
    });
}

#[test]
fn from_a_control_to_its_source() {
    let project = Project::new();
    let task = project.start("inspect", None);
    write(
        &task.worktree.join("tests/cases/explorer/open.toml"),
        "title = \"Open\"\n[[step]]\ndo = \"click\"\ntarget = { id = \"explorer.list\" }\n",
    );
    // Without a running app, the source is searched. The new case is found although nobody has committed it.
    let found = project
        .engine
        .inspect(&task, "explorer.persistence", None)
        .unwrap();
    assert_eq!(found.source.as_deref(), Some("apps/explorer/src/main.rs:3"));
    assert_eq!(found.package.as_deref(), Some("explorer"));
    assert_eq!(found.cases, ["explorer.persistence", "explorer.open"]);
    // With one, the control says it itself, and its key as well.
    let tree = Control {
        children: vec![Control {
            id: "explorer.persistence".into(),
            role: "label".into(),
            value: Some("inherited".into()),
            source: Some("crates/schema/src/lib.rs:2".into()),
            key: Some("keep.folders".into()),
            ..Control::default()
        }],
        ..Control::default()
    };
    let found = project
        .engine
        .inspect(&task, "explorer.persistence", Some(&tree))
        .unwrap();
    let json = serde_json::to_value(&found).unwrap();
    assert_eq!(
        (json["crate"].as_str(), json["key"].as_str()),
        (Some("schema"), Some("keep.folders"))
    );
    assert_eq!(json["source"], "crates/schema/src/lib.rs:2");
    assert_eq!(
        project
            .engine
            .inspect(&task, "nobody.knows", None)
            .unwrap_err()
            .code(),
        "not-found"
    );
}

#[test]
fn what_somebody_did_becomes_a_case() {
    let project = Project::new();
    let task = project.start("record", None);
    let case = NewCase {
        name: "explorer.keep".into(),
        title: "Keep Sample".into(),
        fixture: "temporary-home".into(),
        steps: vec![serde_json::json!({"do": "click", "target": {"id": "explorer.persistence"}})],
        expect: Vec::new(),
    };
    let path = project.engine.record_case(&task, &case).unwrap();
    assert_eq!(path, task.worktree.join("tests/cases/explorer/keep.toml"));
    let found = project
        .engine
        .inspect(&task, "explorer.persistence", None)
        .unwrap();
    assert_eq!(found.cases, ["explorer.persistence", "explorer.keep"]);
    // Never over an existing one, never outside, and never with somebody's real files.
    for (name, fixture) in [
        ("explorer.keep", "temporary-home"),
        ("../x.y", "temporary-home"),
        ("explorer.new", "my-home"),
    ] {
        let case = NewCase {
            name: name.into(),
            fixture: fixture.into(),
            ..case.clone()
        };
        assert!(project.engine.record_case(&task, &case).is_err(), "{name}");
    }
}
