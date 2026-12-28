//! At rest there is no frame, no timer and no wakeup. A small change costs little, and no program can make a display draw
//! more often than it refreshes.

mod common;

use std::time::Duration;

use common::{
    app::{Place, Seen},
    *,
};
use doma_compositor::notice::Notice;

/// Long enough that anything which repeats would show up many times.
const WHILE: Duration = Duration::from_secs(2);

/// Nothing is drawn and the thread doesn't wake up once, as the kernel counts it.
fn assert_rest(session: &Session) {
    session.rest();
    let frames = session.stats().frames;
    // The thread goes back to sleep after the question. Only then it counts.
    let mut before = session.sleeps();
    loop {
        session.quiet(Duration::from_millis(50));
        let now = session.sleeps();
        if now == before {
            break;
        }
        before = now;
    }
    session.quiet(WHILE);
    assert_eq!(session.sleeps(), before, "the compositor woke up at rest");
    assert_eq!(
        session.stats().frames,
        frames,
        "something was drawn at rest"
    );
}

#[test]
fn an_empty_desktop_rests() {
    assert_rest(&Session::with(&["800x600", "640x480*2"], |_| {}));
}

/// Two that show the same, with the same pixels and with others.
#[test]
fn displays_that_show_the_same_rest_and_draw_no_more_than_the_first() {
    for second in ["800x600", "1024x768"] {
        let session = Session::with(&["800x600", second], |_| {});
        session
            .call(|state| state.project(doma_profile::Projection::Duplicate))
            .unwrap();
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        assert_rest(&session);
        let before = session.stats().frames;
        app.paint("One", GREEN);
        session.rest();
        assert_eq!(session.stats().frames - before, 2, "one for each display");
        assert_rest(&session);
    }
}

#[test]
fn the_rings_around_the_pointer_leave_no_timer_behind() {
    const CTRL: u32 = 29;
    let session = Session::with(&["800x600", "640x480*2"], |_| {});
    session.input(motion(400.0, 300.0));
    // While they are only possible, too.
    session.call(|state| state.rings.on = true);
    assert_rest(&session);
    let shown = session.call(|state| {
        for _ in 0..2 {
            state.input(key_down(CTRL));
            state.input(key_up(CTRL));
        }
        state.rings.are_shown()
    });
    assert!(shown);
    while session.call(|state| state.rings.are_shown()) {
        session.quiet(Duration::from_millis(20));
    }
    assert_rest(&session);
}

#[test]
fn windows_menus_and_the_pointer_rest() {
    let session = Session::start("1000x700");
    let mut app = session.app();
    for (name, color) in [("One", RED), ("Two", GREEN), ("Three", BLUE)] {
        app.window(name, (300, 200), color);
    }
    let place = app::Place {
        anchor: (10, 10, 50, 20),
        size: (80, 120),
        reactive: false,
    };
    app.popup("Menu", "Three", place, WHITE, None);
    session.input(motion(500.0, 300.0));
    app.roundtrip();
    assert_rest(&session);
}

#[test]
fn an_outline_and_a_half_rest() {
    let session = Session::with(&["960x720*1.5"], |_| {});
    session.call(|state| {
        let look = doma_look::LookPlace::find();
        let frames = doma_compositor::frame::Frames::new(&look).expect("the fonts are there");
        state.set_decor(Box::new(frames));
    });
    let mut app = session.app();
    app.window("One", (200, 120), RED);
    session.put("One", 250, 200);
    app.roundtrip();
    let left = doma_compositor::seat::LEFT;
    session.inputs([motion(300.0, 190.0), press(left), motion(0.0, 300.0)]);
    app.roundtrip();
    assert!(session.call(|state| state.windows.wm.outline().is_some()));
    assert_rest(&session);
    session.input(release(left));
    app.roundtrip();
    app.roundtrip();
    assert!(session.place("One").3 > 400);
    assert_rest(&session);
}

#[test]
fn a_hidden_window_waits_for_its_frame_and_nobody_wakes_up() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("Shown", (200, 200), RED);
    app.window("Hidden", (200, 200), GREEN);
    let hidden = session.window("Hidden");
    session.call(move |state| state.minimize_window(hidden));
    app.take();
    app.ask_for_frame("Hidden");
    app.roundtrip();
    assert_rest(&session);
    assert!(!app.saw(&Seen::Frame("Hidden".into())));

    // It hears as soon as it can be seen again.
    session.call(move |state| state.activate_window(hidden));
    app.until("the window may draw again", |app| {
        app.saw(&Seen::Frame("Hidden".into()))
    });
}

#[test]
fn a_window_that_is_covered_completely_hears_nothing() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("Below", (200, 200), RED);
    app.window("Above", (300, 300), GREEN);
    session.put("Below", 100, 100);
    session.put("Above", 50, 50);
    // An opaque window hides what is behind it. This one says so.
    let surface = app.surface("Above").clone();
    app.opaque(&surface, (300, 300));
    session.rest();
    app.take();
    app.ask_for_frame("Below");
    app.ask_for_frame("Above");
    app.until("the window in front may draw", |app| {
        app.saw(&Seen::Frame("Above".into()))
    });
    assert!(app.hears_nothing_for(Duration::from_millis(200)));
    session.put("Above", 400, 50);
    app.until("the one behind may draw, too", |app| {
        app.saw(&Seen::Frame("Below".into()))
    });
}

#[test]
fn asking_for_frames_without_drawing_is_held_to_the_refresh() {
    let session = Session::start("800x600@50");
    let mut app = session.app();
    app.window("Busy", (200, 200), RED);
    session.rest();
    app.take();
    let before = session.stats();
    let start = std::time::Instant::now();
    const ROUNDS: usize = 30;
    for round in 1..=ROUNDS {
        app.ask_for_frame("Busy");
        app.until("it is its turn", |app| {
            app.count(|seen| matches!(seen, Seen::Frame(_))) == round
        });
    }
    let time = start.elapsed();
    let after = session.stats();
    assert_eq!(after.frames, before.frames, "nothing had changed");
    // The first answer comes at once and keeps the rhythm of the last picture. Every other one takes a refresh of 20 ms.
    let least = Duration::from_millis(20) * (ROUNDS as u32 - 2);
    assert!(time >= least, "{ROUNDS} turns took only {time:?}");
    let wakeups = after.wakeups - before.wakeups;
    assert!(wakeups <= 3 * ROUNDS as u64, "{wakeups} wakeups");
}

#[test]
fn a_flood_of_pictures_is_held_to_the_refresh() {
    let session = Session::start("800x600@20");
    let mut app = session.app();
    app.window("Flood", (100, 100), RED);
    session.rest();
    let before = session.stats().frames;
    let start = std::time::Instant::now();
    for round in 0..200u8 {
        app.paint("Flood", [round, 0, 0, 255]);
    }
    session.rest();
    let refreshes = start.elapsed().as_millis() as u64 / 50 + 2;
    let frames = session.stats().frames - before;
    assert!(frames >= 1);
    assert!(
        frames <= refreshes,
        "{frames} pictures in {refreshes} refreshes"
    );
    // The last one counts.
    let (x, y, ..) = session.place("Flood");
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(x as u32, y as u32), Some([199, 0, 0, 255]));
}

#[test]
fn a_small_change_costs_little() {
    let session = Session::start("1920x1080");
    let mut app = session.app();
    app.window("Clock", (800, 600), RED);
    app.roundtrip();
    session.rest();
    let before = session.stats();
    app.paint_part("Clock", (100, 100, 10, 10), WHITE);
    session.rest();
    let after = session.stats();
    assert_eq!(after.frames, before.frames + 1);
    let pixels = after.damaged_pixels - before.damaged_pixels;
    assert!((100..=400).contains(&pixels), "{pixels} pixels for 100");
}

/// How many pixels are drawn again because of this.
fn drawn_for(session: &Session, change: impl FnOnce()) -> u64 {
    session.rest();
    let before = session.stats().damaged_pixels;
    change();
    session.rest();
    session.stats().damaged_pixels - before
}

/// Everything behind it is drawn already.
#[test]
fn what_comes_in_front_costs_its_own_size() {
    let session = Session::start("1920x1080");
    let mut app = session.app();
    app.window("Behind", (1700, 900), RED);
    session.put("Behind", 100, 100);
    app.window("Front", (400, 300), GREEN);
    session.put("Front", 300, 300);
    let pointer = drawn_for(&session, || session.input(motion(1000.0, 800.0)));
    assert!((1..=20_000).contains(&pointer), "{pointer} for the pointer");

    let menu = Place {
        anchor: (20, 10, 60, 20),
        size: (100, 200),
        reactive: false,
    };
    let opened = drawn_for(&session, || app.popup("Menu", "Front", menu, WHITE, None));
    assert!((20_000..=30_000).contains(&opened), "{opened} for a menu");
    let closed = drawn_for(&session, || {
        app.close("Menu");
        app.roundtrip();
    });
    assert!(
        (20_000..=30_000).contains(&closed),
        "{closed} for closing it"
    );
    let hidden = drawn_for(&session, || session.input(motion(1000.0, 1079.0)));
    assert!(hidden <= 20_000, "{hidden} for the pointer at the edge");
}

#[test]
fn only_the_display_that_changed_draws() {
    let session = Session::with(&["800x600", "800x600"], |_| {});
    let mut app = session.app();
    app.window("Left", (200, 200), RED);
    app.window("Right", (200, 200), GREEN);
    session.put("Left", 100, 100);
    session.put("Right", 900, 100);
    app.roundtrip();
    session.rest();
    while session.notices.try_recv().is_ok() {}
    app.paint("Right", BLUE);
    session.rest();
    let drew: Vec<String> = session
        .notices
        .try_iter()
        .filter_map(|notice| match notice {
            Notice::Drew { display, .. } => Some(display),
            _ => None,
        })
        .collect();
    assert_eq!(drew, ["HEADLESS-2"]);
}
