//! What an app costs, what it keeps, and how it goes.

mod stage;

use std::time::{Duration, Instant};

use doma_compositor::seat::{Gesture, Input};
use smithay::{
    backend::input::{Axis, AxisSource, InputTime},
    input::pointer::AxisFrame,
};
use stage::{Program, Stage};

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
fn a_hover_draws_the_title_of_the_menu_and_nothing_else() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.point_at("sample.chosen");
    let before = app.counts();
    app.point_at("sample.menu.file");
    let after = app.counts();
    let bounds = app.node("sample.menu.file").bounds;
    let most = (bounds.width + 6.0) * (bounds.height + 6.0);
    let drawn = after.damaged_pixels - before.damaged_pixels;
    assert!(
        drawn > 0 && drawn as f64 <= most,
        "{drawn} of at most {most}"
    );
    assert_eq!(after.views, before.views, "the app wasn't asked");
}

/// Two fingers push the list by 60 pixels in 60 ms and are lifted, in the way a touchpad says it.
fn push_the_list(app: &Program) {
    app.point_at("sample.list");
    let say = |time: u32, what: fn(AxisFrame) -> AxisFrame| {
        let frame = AxisFrame::new(InputTime::from_millis(time)).source(AxisSource::Finger);
        app.stage.input(Input::Scroll(what(frame)));
    };
    for turn in 0..6 {
        say(1000 + turn * 10, |frame| frame.value(Axis::Vertical, 10.0));
    }
    say(1060, |frame| frame.stop(Axis::Vertical));
}

/// The first row of the list that shows.
fn first_row(app: &Program) -> usize {
    let list = app.node("sample.list");
    let mut rows = list.children.iter().filter(|row| row.bounds.height > 0.0);
    let id = rows.find_map(|row| row.id.strip_prefix("sample.row."));
    id.and_then(|at| at.parse().ok()).expect("a row")
}

/// Each picture shows what glides a little further, and when it stands, the app sleeps again.
#[test]
fn what_glides_is_drawn_with_the_display_and_then_nothing_wakes_up() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    // The state is written two seconds after the last change. This lets it happen before anything is counted.
    let before = app.counts();
    push_the_list(&app);
    // The fingers went over 3 rows, and what they pushed goes on for more than 10.
    stage.wait_for("the list has gone on by itself", || first_row(&app) >= 12);
    quiet(Duration::from_secs(4));
    let there = first_row(&app);
    assert!(there < 20, "row {there}");
    let after = app.counts();
    let (frames, wakeups) = (after.frames - before.frames, after.wakeups - before.wakeups);
    assert!((10..=150).contains(&frames), "{frames} pictures");
    // For each picture one, and in the slow end one more for the pixel that is due. The questions above count, too.
    assert!(wakeups < 4 * frames + 60, "{wakeups} for {frames} pictures");

    let (sleeping, drawn) = (sleeps(app.pid()), stage.frames());
    quiet(Duration::from_secs(1));
    assert_eq!(sleeps(app.pid()), sleeping, "the app woke up by itself");
    assert_eq!(stage.frames(), drawn, "something was drawn");
}

#[test]
fn fingers_on_the_touchpad_hold_what_glides() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    push_the_list(&app);
    let (fingers, time) = (2, InputTime::from_millis(1070));
    stage.input(Input::Gesture(Gesture::HoldBegin { fingers, time }));
    app.sync();
    let there = first_row(&app);
    quiet(Duration::from_millis(500));
    assert_eq!(first_row(&app), there);
    assert!(there < 12, "row {there}");
}

/// Events come as fast as somebody types or turns the wheel, and pictures only as often as the display shows them.
#[test]
fn a_burst_of_events_is_not_a_burst_of_pictures() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.row.0");
    let before = app.counts();
    for _ in 0..200 {
        stage.press(&[108]);
    }
    app.sync();
    let after = app.counts();
    let rows = app.node("sample.list").children;
    let selected: Vec<_> = rows.iter().filter(|row| row.selected).collect();
    assert_eq!(
        selected.len(),
        1,
        "{:?}",
        rows.iter().map(|row| &row.id).collect::<Vec<_>>()
    );
    assert_eq!(selected[0].id, "sample.row.200");
    let frames = after.frames - before.frames;
    assert!(frames <= 100, "{frames} pictures for 200 keys");
}

/// 20 MiB at rest, without what is shared with others and without the pictures: docs/PERFORMANCE.md.
#[test]
fn an_app_at_rest_keeps_little_memory_for_itself() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.menu.file");
    app.press(&[1]);
    app.idle();
    let own = private_memory(app.pid());
    assert!(own < 20 * 1024, "{own} KiB");
}

/// What only this program has in memory, in KiB, without its program file and the pictures it shows.
fn private_memory(pid: u32) -> u64 {
    let maps = std::fs::read_to_string(format!("/proc/{pid}/smaps")).expect("the program runs");
    let mut own = 0;
    let mut counts = false;
    for line in maps.lines() {
        let mut words = line.split_whitespace();
        let first = words.next().unwrap_or_default();
        if !first.ends_with(':') {
            let shared_picture = line.contains("memfd:") || line.contains("/dev/shm");
            counts = !shared_picture;
        } else if counts && first == "Private_Dirty:" {
            own += words
                .next()
                .and_then(|kb| kb.parse::<u64>().ok())
                .unwrap_or(0);
        }
    }
    own
}

/// The kernel clears new memory, page by page. With new memory for every size, resizing a window on a large display took
/// ten times as long as drawing it.
#[test]
fn a_window_that_is_resized_keeps_its_memory() {
    /// How many pages the program got so far.
    fn pages(pid: u32) -> u64 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("the program runs");
        let after_name = stat.rsplit_once(')').expect("a name in brackets").1;
        let faults = after_name.split_whitespace().nth(7);
        faults.and_then(|text| text.parse().ok()).expect("a number")
    }
    let stage = Stage::new("1000x700");
    let app = stage.start();
    let size = |at: i32| (500 + at * 10, 400 + at * 5);
    let resize = |(width, height): (i32, i32)| {
        stage.resize("Sample", width, height);
        stage.wait_for("the window has its size", || {
            app.sync();
            let picture = stage.picture_of("Sample");
            (picture.width as i32, picture.height as i32) == (width, height)
        });
    };
    resize(size(0));
    resize(size(1));
    let before = pages(app.pid());
    for at in 2..30 {
        resize(size(at));
    }
    let taken = pages(app.pid()) - before;
    // Each picture of the smallest size alone is 195 pages.
    let all = 28 * 195;
    assert!(taken < all / 2, "{taken} pages");
    assert!(app.repaint("main").largest_difference <= 2);

    // And it doesn't keep what only the large window needed.
    let in_pictures = || {
        let maps = std::fs::read_to_string(format!("/proc/{}/smaps", app.pid())).expect("it runs");
        let mut counts = false;
        let mut sum = 0;
        for line in maps.lines() {
            let first = line.split_whitespace().next().unwrap_or_default();
            if !first.ends_with(':') {
                counts = line.contains("memfd:");
            } else if counts && first == "Rss:" {
                let kib = line.split_whitespace().nth(1);
                sum += kib.and_then(|kib| kib.parse::<u64>().ok()).unwrap_or(0);
            }
        }
        sum
    };
    let large = in_pictures();
    resize((300, 200));
    resize((301, 200));
    app.click("sample.add");
    app.click("sample.add");
    let small = in_pictures();
    assert!(small < large / 2, "{small} of {large} KiB");
    assert!(app.repaint("main").largest_difference <= 2);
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
    stage.desktop().hang_up("sample");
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

/// 100 ms until a window has content, when an app is opened again: docs/PERFORMANCE.md. Times decide on real hardware, so
/// this isn't part of a usual run:
///
/// ```sh
/// cargo build --release -p doma-toolkit-tests
/// DOMA_SAMPLE=target/release/doma-toolkit-tests cargo test -p doma-toolkit-tests --test rest -- --ignored --nocapture
/// ```
#[test]
#[ignore = "only a release build on a quiet computer says something"]
fn an_app_opens_at_once() {
    let stage = Stage::new("1000x700");
    let mut times: Vec<Duration> = (0..9)
        .map(|_| {
            let start = Instant::now();
            let app = stage.spawn("sample", "main", &[]);
            stage.until("the window has content", |state| {
                state.windows.wm.windows().any(|info| info.visible)
            });
            let time = start.elapsed();
            drop(app);
            stage.until("it is gone", |state| {
                state.windows.wm.windows().count() == 0
            });
            time
        })
        .collect();
    times.sort();
    println!("{times:?}");
    assert!(times[4] < Duration::from_millis(100), "{times:?}");
}
