//! A display layout that nobody confirms goes back by itself. Acceptance test 17.

mod common;

use std::time::Duration;

use common::*;
use doma_compositor::{notice::Notice, options::parse_display, state::State};
use doma_screens::protocol::Display;

fn names(session: &Session) -> Vec<String> {
    let displays = session.call(|state| state.displays.described());
    displays.into_iter().map(|display| display.name).collect()
}

fn try_for(session: &Session, displays: Vec<Display>, time: Duration) {
    session
        .call(move |state| state.try_displays(displays, time))
        .expect("a layout on trial");
}

fn wide() -> Vec<Display> {
    let mut display = parse_display("2000x1000*2").unwrap();
    display.name = "HEADLESS-1".into();
    vec![display]
}

/// Waits until the trial is over, whatever its end.
fn over(session: &Session) {
    session.until("the displays change", |notice| {
        *notice == Notice::DisplaysChanged
    });
    while session.call(|state| state.displays_on_trial().is_some()) {
        session.until("the displays change", |notice| {
            *notice == Notice::DisplaysChanged
        });
    }
}

#[test]
fn a_layout_without_any_display_goes_back_untouched() {
    let session = Session::with(&["800x600", "400x300"], |_| {});
    let before = session.call(|state| state.displays.described());
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let place = session.place("One");
    try_for(&session, vec![], Duration::from_secs(1));
    assert_eq!(names(&session), [""; 0]);
    // Whoever asked is gone, and nobody touches anything.
    over(&session);
    assert_eq!(session.call(|state| state.displays.described()), before);
    assert_eq!(session.place("One"), place);
    let late = session.call(State::keep_displays).unwrap_err().to_string();
    assert_eq!(late, "The time was up, so the previous layout is back.");
}

#[test]
fn a_layout_that_is_confirmed_stays() {
    let session = Session::start("800x600");
    try_for(&session, wide(), Duration::from_secs(1));
    let left = session.call(|state| state.displays_on_trial()).unwrap();
    assert!(left <= Duration::from_secs(1));
    session.call(State::keep_displays).unwrap();
    assert_eq!(session.call(|state| state.displays_on_trial()), None);
    // Longer than the trial would have taken.
    session.quiet(Duration::from_millis(1200));
    assert_eq!(session.call(|state| state.displays.described()), wide());
    let nothing = session.call(State::keep_displays).unwrap_err().to_string();
    assert_eq!(nothing, "There is no new display layout to confirm.");
}

#[test]
fn several_trials_go_back_to_where_the_first_one_began() {
    let session = Session::start("800x600");
    let before = session.call(|state| state.displays.described());
    try_for(&session, wide(), Duration::from_secs(60));
    try_for(&session, vec![], Duration::from_secs(60));
    session.call(State::drop_displays).unwrap();
    assert_eq!(session.call(|state| state.displays.described()), before);
}

#[test]
fn an_impossible_layout_changes_nothing_and_ends_no_trial() {
    let session = Session::start("800x600");
    try_for(&session, wide(), Duration::from_secs(60));
    let mut broken = wide();
    broken[0].scale = 99.0;
    let error = session
        .call(move |state| state.try_displays(broken, Duration::from_secs(60)))
        .unwrap_err()
        .to_string();
    assert!(error.contains("between 0.5 and 8"), "{error}");
    assert_eq!(session.call(|state| state.displays.described()), wide());
    assert!(session.call(|state| state.displays_on_trial()).is_some());
}

#[test]
fn a_layout_that_was_confirmed_before_ends_the_trial() {
    let session = Session::start("800x600");
    try_for(&session, vec![], Duration::from_secs(60));
    session.call(|state| state.set_displays(wide())).unwrap();
    assert_eq!(session.call(|state| state.displays_on_trial()), None);
    assert_eq!(session.call(|state| state.displays.described()), wide());
}

#[test]
fn the_profile_changes_what_it_names_and_leaves_the_rest() {
    let session = Session::with(&["800x600", "400x300"], |_| {});
    let mut displays = wide();
    displays.push(Display {
        name: "At the office".into(),
        ..Display::default()
    });
    session
        .call(move |state| state.prefer_displays(displays, vec![], None))
        .unwrap();
    assert_eq!(names(&session), ["HEADLESS-1", "HEADLESS-2"]);
    assert_eq!(
        session.call(|state| state.displays.described())[0],
        wide()[0]
    );
    session
        .call(|state| state.prefer_displays(vec![], vec!["HEADLESS-1".into()], None))
        .unwrap();
    assert_eq!(names(&session), ["HEADLESS-2"]);
    // A profile can't take the last display away. Then all of them are on, as if nobody had said anything.
    session
        .call(|state| state.prefer_displays(vec![], vec!["HEADLESS-2".into()], None))
        .unwrap();
    assert_eq!(names(&session), ["HEADLESS-1", "HEADLESS-2"]);
}

#[test]
fn what_is_plugged_in_can_be_listed() {
    let session = Session::with(&["1920x1080@120", "800x600"], |_| {});
    let screens = session.call(|state| state.screens());
    assert_eq!(screens.len(), 2);
    assert_eq!(screens[0].name, "HEADLESS-1");
    let first = screens[0].modes[0];
    assert_eq!(
        (first.width, first.height, first.refresh),
        (1920, 1080, 120_000)
    );
    let sizes: Vec<_> = screens[0].modes.iter().map(|mode| mode.width).collect();
    assert_eq!(sizes.iter().filter(|width| **width == 1920).count(), 1);
}

#[test]
fn a_finger_lands_on_what_the_panel_shows_there() {
    use doma_compositor::input::translate::Area;

    for rotation in [0, 90, 180, 270] {
        let session = Session::start(&format!("400x300/{rotation}"));
        let mut app = session.app();
        app.window("One", (60, 40), RED);
        session.put("One", 20, 30);
        app.roundtrip();
        session.rest();
        let panel = session.panel("HEADLESS-1");
        let (mut hits, mut wrong) = (0, 0);
        for x in (5..400).step_by(10) {
            for y in (5..300).step_by(10) {
                let red = panel.pixel(x, y) == Some(RED);
                let part = (f64::from(x) / 400.0, f64::from(y) / 300.0);
                let inside = session.call(move |state| {
                    let output = state.displays.outputs().next().unwrap();
                    let area = Area {
                        place: doma_compositor::displays::geometry(output),
                        turned: output.current_transform(),
                    };
                    let at = area.find(part);
                    (20.0..80.0).contains(&at.x) && (30.0..70.0).contains(&at.y)
                });
                hits += u32::from(red);
                wrong += u32::from(red != inside);
            }
        }
        assert!(hits > 10, "{rotation}: the window isn't on the panel");
        assert_eq!(wrong, 0, "{rotation}: fingers miss what they touch");
    }
}
