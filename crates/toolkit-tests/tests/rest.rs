//! What an app costs, what it keeps, and how it goes.

mod stage;

use std::time::{Duration, Instant};

use stage::Stage;

/// Lets time pass without asking anybody anything.
fn quiet(time: Duration) {
    let end = Instant::now() + time;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        std::thread::park_timeout(left);
    }
}

/// How often the threads of a program went to sleep. The kernel counts, so asking doesn't wake it.
fn sleeps(pid: u32) -> u64 {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .expect("the program runs")
        .flatten()
        .filter_map(|task| std::fs::read_to_string(task.path().join("status")).ok())
        .filter_map(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))?
                .trim()
                .parse::<u64>()
                .ok()
        })
        .sum()
}

#[test]
fn nothing_happens_at_rest() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.add");
    app.point_at("sample.list");
    app.sync();
    // The state is written two seconds after the last change, and then nothing is left to do.
    quiet(Duration::from_millis(2600));
    let (sleeping, frames) = (sleeps(app.pid()), stage.frames());
    quiet(Duration::from_secs(3));
    assert_eq!(sleeps(app.pid()), sleeping, "the app woke up by itself");
    assert_eq!(stage.frames(), frames, "something was drawn");
}

#[test]
fn a_hover_draws_the_button_and_nothing_else() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.point_at("sample.chosen");
    let before = app.counts();
    app.point_at("sample.add");
    let after = app.counts();
    let bounds = app.node("sample.add").bounds;
    let most = (bounds.width + 6.0) * (bounds.height + 6.0);
    let drawn = after.damaged_pixels - before.damaged_pixels;
    assert!(
        drawn > 0 && drawn as f64 <= most,
        "{drawn} of at most {most}"
    );
    assert_eq!(after.views, before.views, "the app wasn't asked");
}

#[test]
fn slow_work_does_not_hold_up_the_window() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.work");
    assert!(app.node("sample.work").disabled);
    app.click("sample.add");
    assert_eq!(app.node("sample.clicks").name, "1");
    assert!(app.node("sample.work").disabled, "it is still working");
    app.idle();
    assert!(!app.node("sample.work").disabled);
}

#[test]
fn an_app_comes_back_as_it_was() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.add");
    app.click("sample.add");
    app.click("sample.add");
    app.ask(|request| doma_desktop::ToProgram::Invoke {
        request,
        window: "main".into(),
        id: "sample.list".into(),
        action: "scroll-into-view".into(),
        value: Some("Row 500".into()),
    })
    .unwrap();
    app.sync();
    assert!(app.stop(), "it ends without a complaint");
    let file = stage.state_folder().join("apps/sample.json");
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("sample.list"), "{saved}");

    let again = stage.start();
    assert_eq!(again.node("sample.clicks").name, "3");
    assert!(again.has("sample.row.500"), "the list is where it was");
}

#[test]
fn an_app_ends_when_the_desktop_does() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.add");
    stage.desktop.hang_up("sample");
    assert!(app.ended());
    assert!(stage.state_folder().join("apps/sample.json").exists());
}

#[test]
fn opening_and_closing_leaves_nothing_behind() {
    fn open_files(pid: u32) -> usize {
        std::fs::read_dir(format!("/proc/{pid}/fd"))
            .unwrap()
            .count()
    }
    let stage = Stage::new("1000x700");
    let app = stage.start();
    let round = || {
        app.press(&[56, 49]);
        app.click("sample.menu.file");
        app.press(&[1]);
        app.press(&[56, 49]);
    };
    // The first ones fill caches.
    (0..3).for_each(|_| round());
    let before = open_files(app.pid());
    (0..30).for_each(|_| round());
    assert_eq!(open_files(app.pid()), before);
}
