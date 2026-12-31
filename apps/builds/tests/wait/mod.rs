//! The first start of the local build server, which downloads its tools first. The profile service holds the wait then, and
//! here the test does.

use super::{Window, change, open, open_hands, pair, private, screenshot};
use doma_build_server::{BuildMode, Reason, Settings, StartCancelled, State, Wait};
use doma_builds::Hands;
use std::fs::{self, File};
use std::path::PathBuf;

const NOTHING: &str = "No build server is set up.";
const READY: &str = "Getting the build server ready";

fn beside(state: &State, name: &str) -> PathBuf {
    state.settings_path().with_file_name(name)
}

/// Nobody but the test goes on here.
fn hands() -> Hands {
    Hands {
        set: |_, _| Ok(()),
        stop_waiting: |state| Ok(fs::remove_file(beside(state, "wait.json"))?),
    }
}

/// How far the unit is.
fn tells(state: &State, wait: Wait) {
    let temp = beside(state, "wait.tmp");
    fs::write(&temp, serde_json::to_vec(&wait).unwrap()).unwrap();
    fs::rename(temp, beside(state, "wait.json")).unwrap();
}

fn title(app: &mut Window, words: &str) {
    app.wait_until(words, |app| app.node("builds.where").name == words);
}

fn remote() -> Settings {
    Settings {
        enabled: true,
        mode: BuildMode::Remote,
        ..Settings::default()
    }
}

fn is_watched(state: &State) -> bool {
    let file = File::open(beside(state, "window.lock")).unwrap();
    file.try_lock().is_err()
}

#[test]
fn general_shows_the_wait_also_in_a_window_that_is_opened_later() {
    for (paired, until) in [
        (false, "Cargo runs normally on this computer."),
        (true, "your Rust projects are still built on studio."),
    ] {
        let (_dir, state) = private();
        if paired {
            pair(&state);
            change(&state, &remote()).unwrap();
        }
        let mut app = open_hands(&state, &["--settings"], hands());
        app.click("builds.set-up");
        app.click("builds.wizard.local");
        let waiting = state.begin_wait(Wait::Tools(None)).unwrap();
        app.click("builds.wizard.next");
        app.wait();
        assert_eq!(app.active_window(), "builds.settings");
        title(&mut app, READY);
        // Nobody knows yet how much there is.
        assert_eq!(app.node("builds.arriving").value, None);
        assert!(app.node("builds.until").name.contains(until));
        assert!(!app.has("builds.properties.1") && !app.has("builds.incoming"));
        assert!(!app.has("builds.set-up") && !app.has("builds.off"));
        screenshot(&mut app, if paired { "wait-remote" } else { "wait" });
        assert!(is_watched(&state));
        app.click("builds.done");
        assert!(app.has_quit());
        drop(app);
        assert!(!is_watched(&state));

        tells(&state, Wait::Tools(Some(40)));
        let mut app = open_hands(&state, &["--settings"], hands());
        title(&mut app, READY);
        assert_eq!(app.node("builds.arriving").value.as_deref(), Some("40 %"));
        tells(&state, Wait::Tools(Some(41)));
        app.wait_until("41 %", |app| {
            app.node("builds.arriving").value.as_deref() == Some("41 %")
        });
        // Without an amount, the words stay.
        tells(&state, Wait::Unmeasured);
        app.wait_until("no bar", |app| !app.has("builds.arriving"));
        assert!(app.node("builds.until").name.contains("close this window"));
        waiting.starts().unwrap();
        title(&mut app, "The build server is starting");
        assert!(!app.has("builds.arriving"));
        assert!(app.node("builds.until").name.contains(until));
        change(&state, &Settings::default().local()).unwrap();
        title(
            &mut app,
            "Your Rust projects use the build server on this computer.",
        );
        drop(waiting);
        assert!(app.has("builds.properties.3") && app.has("builds.incoming"));
    }
}

#[test]
fn stop_shows_what_was_there_before_and_a_crash_leaves_no_wait() {
    let (_dir, state) = private();
    pair(&state);
    change(&state, &remote()).unwrap();
    let before = "Your Rust projects are built on studio.";
    let waiting = state.begin_wait(Wait::Tools(Some(40))).unwrap();
    let mut app = open_hands(&state, &["--settings"], hands());
    title(&mut app, READY);
    app.click("builds.stop-wait");
    app.wait();
    assert_eq!(app.node("builds.where").name, before);
    assert!(app.has("builds.off") && !app.has("builds.failed"));
    assert!(!waiting.is_wanted());
    drop(waiting);

    // The kernel lets go of the lock, and nobody takes the file away.
    let lock = File::create(beside(&state, "wait.lock")).unwrap();
    lock.lock().unwrap();
    tells(&state, Wait::Tools(Some(40)));
    title(&mut app, READY);
    drop(lock);
    title(&mut app, before);
    assert!(!app.has("builds.failed"));
}

#[test]
fn a_failure_says_why_and_offers_another_try() {
    let (_dir, state) = private();
    let mut app = open_hands(&state, &["--settings"], hands());
    let waiting = state.begin_wait(Wait::Tools(Some(40))).unwrap();
    title(&mut app, READY);
    waiting.failed(Some(Reason::Offline)).unwrap();
    title(&mut app, NOTHING);
    let why = app.node("builds.failed").name;
    assert!(why.contains("because the download broke off. Check your internet"));
    screenshot(&mut app, "wait-failed");
    // The same in a window that is opened later.
    drop(app);
    let mut app = open_hands(&state, &["--settings"], hands());
    title(&mut app, NOTHING);
    assert!(app.has("builds.failed"));
    let waiting = state.begin_wait(Wait::Tools(None)).unwrap();
    title(&mut app, READY);
    waiting.failed(Some(Reason::DiskFull)).unwrap();
    app.wait_until("another reason", |app| {
        app.has("builds.failed") && app.node("builds.failed").name.contains("disk is full")
    });
    drop(app);

    // Another try asks for the local build server again.
    let mut app = open(&state, &["--settings"]);
    title(&mut app, NOTHING);
    app.click("builds.again");
    app.wait();
    let settings = state.settings().unwrap();
    assert_eq!(settings.mode_in_use(), BuildMode::Local);
}

/// A server that has its tools takes a moment, too. The call comes back only then.
#[test]
fn a_start_in_seconds_can_be_stopped_as_well() {
    let (_dir, state) = private();
    let hold = File::create(beside(&state, "hold")).unwrap();
    hold.lock().unwrap();
    let starts = Hands {
        set: |state, _| {
            let _waiting = state.begin_wait(Wait::Server)?;
            File::open(beside(state, "hold"))?.lock_shared()?;
            Err(StartCancelled.into())
        },
        ..hands()
    };
    let mut app = open_hands(&state, &["--settings"], starts);
    app.click("builds.set-up");
    app.click("builds.wizard.local");
    app.click("builds.wizard.next");
    title(&mut app, "The build server is starting");
    assert!(!app.has("builds.wait"));
    assert!(!app.node("builds.done").disabled);
    screenshot(&mut app, "wait-starting");
    app.click("builds.stop-wait");
    hold.unlock().unwrap();
    app.wait();
    title(&mut app, NOTHING);
    assert_eq!(app.active_window(), "builds.settings");
    assert!(!app.has("builds.failed"));
}
