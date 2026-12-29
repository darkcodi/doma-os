//! Whether apps still answer: what a click or a key asks, and what happens to those that are stuck.

mod common;

use std::time::Duration;

use common::{
    app::{App, Seen},
    *,
};
use doma_compositor::{notice::Notice, seat::LEFT};

/// The patience that these tests have. An app here answers only while its test reads.
const SHORT: Duration = Duration::from_millis(300);

fn session() -> Session {
    let session = Session::start("800x600");
    session.call(|state| state.answers.patience = SHORT);
    session
}

fn is_silent(session: &Session, title: &str) -> bool {
    let id = session.window(title);
    session.call(move |state| state.windows.wm.info(id).is_some_and(|info| info.silent))
}

fn until_changed(session: &Session, title: &str) {
    let id = session.window(title);
    session.until("the window is different", |notice| {
        *notice == Notice::WindowChanged(id)
    });
}

#[test]
fn an_app_that_reads_its_keys_answers() {
    let session = session();
    let mut app = session.app();
    app.window("Editor", (200, 200), GREEN);
    app.roundtrip();
    for _ in 0..5 {
        session.tap(keys::A);
        app.until("the key arrives", |app| app.saw(&Seen::Key(keys::A, false)));
        app.take();
        app.roundtrip();
    }
    // It wasn't late, and no deadline is left over.
    session.quiet(2 * SHORT);
    assert!(!is_silent(&session, "Editor"));
    let before = session.stats().wakeups;
    session.quiet(3 * SHORT);
    let more = session.stats().wakeups - before;
    assert!(
        more <= 2,
        "nothing goes on at rest, but it woke up {more} times"
    );
}

#[test]
fn a_stuck_app_says_so_in_its_title_until_it_answers() {
    let session = session();
    let mut stuck = session.app();
    stuck.window("Stuck", (200, 200), GREEN);
    stuck.window("Second", (200, 200), RED);
    let mut well = session.app();
    well.window("Well", (200, 200), BLUE);
    session.put("Stuck", 50, 50);
    session.put("Second", 300, 50);
    session.put("Well", 550, 50);
    stuck.roundtrip();
    well.roundtrip();

    // Nobody has used it so far, so nobody knows.
    session.quiet(2 * SHORT);
    assert!(!is_silent(&session, "Stuck"));

    session.click(100.0, 100.0);
    until_changed(&session, "Stuck");
    session.quiet(2 * SHORT);
    assert!(is_silent(&session, "Stuck"));
    assert!(is_silent(&session, "Second"), "it is the same app");
    assert!(!is_silent(&session, "Well"));
    let title = |title: &str| {
        let id = session.window(title);
        session.call(move |state| state.dress(id).unwrap().title.to_string())
    };
    assert_eq!(title("Stuck"), "Stuck (Not responding)");
    assert_eq!(title("Well"), "Well");

    // Closing it leads nowhere, so somebody is asked.
    let id = session.window("Second");
    session.call(move |state| state.close_window(id));
    session.until("somebody has to end it", |notice| {
        *notice == Notice::WantsEnd(id)
    });

    // It has read everything after all.
    stuck.roundtrip();
    stuck.roundtrip();
    until_changed(&session, "Stuck");
    assert!(!is_silent(&session, "Stuck") && !is_silent(&session, "Second"));
}

#[test]
fn a_window_that_doesnt_close_leads_to_the_question_once_its_app_is_late() {
    let session = session();
    let mut app = session.app();
    app.window("Stuck", (200, 200), GREEN);
    app.roundtrip();
    let id = session.window("Stuck");
    session.call(move |state| state.close_window(id));
    session.until("somebody has to end it", |notice| {
        *notice == Notice::WantsEnd(id)
    });

    // An app that answers and stays open has its reasons, such as a question of its own.
    let mut asks = session.app();
    asks.window("Asks", (200, 200), RED);
    let id = session.window("Asks");
    session.call(move |state| state.close_window(id));
    asks.roundtrip();
    asks.roundtrip();
    session.quiet(3 * SHORT);
    assert!(!is_silent(&session, "Asks"));
}

/// Whoever looks at a frozen window moves the pointer over it, and all of that waits for the app.
#[test]
fn a_stuck_app_stays_connected_however_much_the_pointer_moves() {
    let session = session();
    let mut app = session.app();
    app.window("Stuck", (400, 400), GREEN);
    session.put("Stuck", 50, 50);
    app.roundtrip();
    session.click(100.0, 100.0);
    for round in 0..200 {
        session.inputs((0..200).map(|step| {
            let at = f64::from((step + round) % 300);
            motion(60.0 + at, 60.0 + at)
        }));
        session.inputs([
            press(LEFT),
            release(LEFT),
            key_down(keys::A),
            key_up(keys::A),
        ]);
    }
    session.rest();
    app.roundtrip();
    app.paint("Stuck", BLUE);
    app.roundtrip();
    assert!(!session.call(|state| state.windows.wm.windows().next().is_none()));
}

#[test]
fn a_busy_app_hears_where_the_button_went_down_and_up() {
    let session = session();
    let mut app = session.app();
    app.window("Busy", (400, 400), GREEN);
    session.put("Busy", 50, 50);
    app.roundtrip();
    app.take();

    // The app doesn't read yet. Most moves can wait, but a button carries no position of its own.
    session.inputs((0..500).map(|n| motion(60.0 + f64::from(n % 100), 60.0)));
    session.inputs([
        motion(300.0, 310.0),
        press(LEFT),
        motion(320.0, 330.0),
        release(LEFT),
    ]);
    app.roundtrip();

    let mut at = None;
    let mut clicks = Vec::new();
    let mut moves = 0;
    for event in app.take() {
        match event {
            Seen::PointerMove(x, y) => {
                moves += 1;
                at = Some((x, y));
            }
            Seen::Button(LEFT, down) => clicks.push((down, at)),
            _ => {}
        }
    }
    assert!(moves < 500, "moves are still limited");
    assert_eq!(
        clicks,
        [(true, Some((250.0, 260.0))), (false, Some((270.0, 280.0)))]
    );
}

#[test]
fn a_release_keeps_its_position_even_when_no_more_presses_fit() {
    let session = session();
    let mut app = session.app();
    app.window("Busy", (400, 400), GREEN);
    session.put("Busy", 50, 50);
    app.roundtrip();
    app.take();

    session.input(motion(70.0, 80.0));
    session.input(press(LEFT));
    // The press got through. Keep the app from reading until even key presses stop fitting.
    for _ in 0..500 {
        session.tap(keys::A);
    }
    session.input(motion(340.0, 360.0));
    session.input(release(LEFT));
    app.roundtrip();

    assert!(app.count(|seen| *seen == Seen::Key(keys::A, true)) < 500);
    assert!(app.saw(&Seen::Button(LEFT, true)));
    let events = app.take();
    let release = events
        .iter()
        .position(|seen| *seen == Seen::Button(LEFT, false))
        .unwrap();
    assert!(events[..release].contains(&Seen::PointerMove(290.0, 310.0)));
}

/// A program can type faster than any person, and an app that reads all of it misses nothing.
#[test]
fn an_app_that_reads_gets_every_key_however_many_there_are() {
    let session = session();
    let mut app = session.app();
    app.window("Editor", (200, 200), GREEN);
    app.roundtrip();
    app.take();
    let pressed = |app: &App| app.count(|seen| *seen == Seen::Key(keys::A, true));
    for round in 1..=60 {
        session.inputs((0..100).flat_map(|_| [key_down(keys::A), key_up(keys::A)]));
        app.until("all keys arrive", |app| pressed(app) >= round * 100);
    }
    assert_eq!(pressed(&app), 6000);
}
