//! Things that other programs drag into a window of the toolkit.

#[allow(dead_code)]
#[path = "../../../compositor/tests/common/app.rs"]
mod app;
mod stage;

use app::{App, Seen};
use doma_compositor::seat::{Input, LEFT};
use smithay::{backend::input::InputTime, utils::Point};
use stage::{PATIENCE, Stage};
use std::{os::fd::AsFd, time::Instant};

/// For the program: waits until something can be read, or the time is up.
fn readable(what: impl AsFd, until: Instant) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let left = until.saturating_duration_since(Instant::now());
    let left = Timespec::try_from(left).expect("a short time");
    poll(&mut [PollFd::new(&what, PollFlags::IN)], Some(&left)).is_ok_and(|ready| ready > 0)
}

#[test]
fn a_program_that_knows_nothing_of_doma_drops_something_on_a_list() {
    let stage = Stage::new("1000x700");
    let ours = stage.start();
    let mut theirs = App::connect(&stage.socket());
    theirs.window("Theirs", (200, 200), [40, 90, 40, 255]);
    stage.put("Sample", 40, 60);
    stage.put("Theirs", 600, 60);
    let time = InputTime::now;
    let motion = |x: f64, y: f64| {
        stage.input(Input::MotionTo {
            at: Point::from((x, y)),
            time: time(),
        });
    };
    let button = |pressed: bool| {
        stage.input(Input::Button {
            button: LEFT,
            pressed,
            time: time(),
        });
    };
    let mut drag = |to: (f64, f64), text: &str| {
        theirs.take();
        motion(650.0, 100.0);
        button(true);
        theirs.until("the press arrives", |app| {
            app.saw(&Seen::Button(LEFT, true))
        });
        theirs.drag("Theirs", text, None);
        motion(to.0, to.1);
        ours.sync();
        theirs.roundtrip();
        button(false);
        theirs.until("it knows how that ended", |app| {
            app.saw(&Seen::DragDone) || app.saw(&Seen::DragCancelled)
        });
        ours.sync();
        theirs.saw(&Seen::DragDone)
    };
    let list = ours.node("sample.list").bounds;
    let inside = (40.0 + list.x + 60.0, 60.0 + list.y + 60.0);
    assert!(drag(inside, "from elsewhere"));
    stage.wait_for("the list has it", || {
        ours.node("sample.chosen").name == "from elsewhere"
    });
    // The menu bar takes nothing, and afterwards the list still does.
    assert!(!drag((60.0, 66.0), "nobody wants this"));
    assert_eq!(ours.node("sample.chosen").name, "from elsewhere");
    assert!(drag(inside, "again"));
    stage.wait_for("the list has it", || {
        ours.node("sample.chosen").name == "again"
    });
}

#[test]
fn what_is_dragged_hangs_on_the_pointer() {
    let stage = Stage::new("1000x700");
    let ours = stage.start();
    let mut theirs = App::connect(&stage.socket());
    theirs.window("Theirs", (300, 300), [255; 4]);
    stage.put("Sample", 40, 60);
    stage.put("Theirs", 600, 60);
    let input = |input: Input| stage.input(input);
    let motion = |x: f64, y: f64| {
        input(Input::MotionTo {
            at: Point::from((x, y)),
            time: InputTime::now(),
        });
        ours.sync();
    };
    let button = |pressed: bool| {
        input(Input::Button {
            button: LEFT,
            pressed,
            time: InputTime::now(),
        });
        ours.sync();
    };
    let row = ours.node("sample.row.2").bounds;
    let (x, y) = (40.0 + row.x + 50.0, 60.0 + row.y + 9.0);
    // In the white window, around where it will be.
    let inked = || {
        let picture = stage.display();
        let around = (690..830).flat_map(|x| (190..240).map(move |y| (x, y)));
        around
            .filter(|(x, y)| picture.pixel(*x, *y) != Some([255; 4]))
            .count()
    };
    let before = inked();
    motion(x, y);
    button(true);
    motion(x + 4.0, y);
    motion(x + 12.0, y);
    motion(700.0, 200.0);
    stage.wait_for("an icon and a name are there", || inked() > before + 100);
    if let Ok(folder) = std::env::var("PICTURES") {
        let file = std::path::Path::new(&folder).join("pointer.png");
        stage.display().save(&file).unwrap();
    }
    button(false);
    stage.wait_for("nothing is left of it", || inked() == before);
    assert_eq!(ours.node("sample.chosen").name, "");
}
