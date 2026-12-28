//! What shows on several displays: only the first one, the same on all, one large desktop, or only the others.

mod common;

use std::time::Duration;

use common::{app::Seen, *};
use doma_compositor::{notice::Notice, options::parse_display, state::State};
use doma_profile::Projection::{self, *};
use doma_screens::protocol::Display;
use smithay::output::Output;

const FIRST: &str = "HEADLESS-1";
const SECOND: &str = "HEADLESS-2";

fn project(session: &Session, show: Projection) {
    session.call(move |state| state.project(show)).unwrap();
}

/// The parts of the desktop, and those that show a copy.
fn on(session: &Session) -> (Vec<String>, Vec<String>) {
    session.call(|state| {
        let parts = state.displays.outputs().map(|output| output.name());
        let copies = state.displays.copies().map(|output| output.name());
        (parts.collect(), copies.collect())
    })
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).into()).collect()
}

fn plug(session: &Session, displays: &[(&str, &str)]) {
    let displays: Vec<Display> = displays
        .iter()
        .map(|(name, text)| Display {
            name: (*name).into(),
            ..parse_display(text).unwrap()
        })
        .collect();
    session
        .call(move |state| state.set_displays(displays))
        .unwrap();
}

/// A desktop on which much has happened, bit by bit.
fn work(session: &Session) -> app::App {
    let mut app = session.app();
    app.window("One", (120, 80), RED);
    app.window("Two", (90, 60), BLUE);
    for step in 0..6 {
        session.put("One", 10 + 7 * step, 40 + 5 * step);
        session.input(motion(30.0 * f64::from(step), 20.0 * f64::from(step)));
        session.rest();
    }
    session.put("Two", 200, 90);
    app.paint_part("One", (5, 5, 11, 13), GREEN);
    app.roundtrip();
    session.rest();
    app
}

#[test]
fn a_display_with_the_same_pixels_shows_the_same() {
    let session = Session::with(&["600x450*1.5", "600x450"], |_| {});
    let mut app = session.app();
    assert_eq!(app.outputs().len(), 2);
    project(&session, Duplicate);
    assert_eq!(on(&session), (names(&[FIRST]), names(&[SECOND])));
    let mut app = work(&session);
    assert_eq!(
        session.panel(FIRST),
        session.panel(SECOND),
        "with the pointer"
    );
    // Programs know one display, and whoever shares the screen gets one picture.
    assert_eq!(app.outputs().len(), 1);
    let shared = session.call(|state| state.view_of_display(SECOND, false).is_err());
    assert!(shared, "there is a second desktop");
    app.paint("One", BLUE);
    let drew = session.until("a picture", |notice| matches!(notice, Notice::Drew { .. }));
    assert!(matches!(drew, Notice::Drew { display, .. } if display == FIRST));
    session.rest();
    assert_eq!(session.panel(FIRST), session.panel(SECOND));
}

#[test]
fn a_larger_display_has_each_pixel_twice() {
    let session = Session::with(&["400x300", "800x600"], |_| {});
    project(&session, Duplicate);
    let _app = work(&session);
    let (small, large) = (session.panel(FIRST), session.panel(SECOND));
    assert_eq!((large.width, large.height), (800, 600));
    for y in 0..600 {
        for x in 0..800 {
            assert_eq!(large.pixel(x, y), small.pixel(x / 2, y / 2), "{x}, {y}");
        }
    }
}

#[test]
fn a_display_of_another_shape_has_black_beside_the_picture() {
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    let session = Session::with(&["800x600", "1000x450"], |_| {});
    project(&session, Duplicate);
    let _app = work(&session);
    // The picture is 600 pixels wide, with 200 on both sides.
    let bit_by_bit = session.panel(SECOND);
    for y in [0, 200, 449] {
        assert_eq!(bit_by_bit.pixel(199, y), Some(BLACK));
        assert_eq!(bit_by_bit.pixel(800, y), Some(BLACK));
        assert_ne!(bit_by_bit.pixel(202, y), Some(BLACK));
    }
    let (x, y, width, height) = session.place("Two");
    let there = |at: i32| at * 3 / 4;
    let middle = (
        (200 + there(x + width / 2)) as u32,
        there(y + height / 2) as u32,
    );
    assert_eq!(bit_by_bit.pixel(middle.0, middle.1), Some(BLUE));
    // As if all of it had been drawn at once.
    project(&session, OnlyFirst);
    project(&session, Duplicate);
    session.rest();
    assert_eq!(session.panel(SECOND), bit_by_bit);
}

#[test]
fn all_of_them_are_covered_before_the_session_is_locked() {
    let session = Session::with(&["400x300", "800x600"], |_| {});
    project(&session, Duplicate);
    let _app = work(&session);
    session.call(State::cover);
    session.rest();
    assert!(session.call(|state| state.is_cover_shown()));
    for name in [FIRST, SECOND] {
        let panel = session.panel(name);
        let seen = |color: [u8; 4]| panel.pixels.as_chunks::<4>().0.contains(&color);
        assert!(!seen(RED) && !seen(BLUE) && !seen(GREEN), "{name}");
    }
}

#[test]
fn windows_follow_what_shows_and_come_back() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    let mut app = session.app();
    app.window("One", (200, 150), RED);
    session.put("One", 1000, 100);
    let home = session.place("One");
    let is_seen_on = |name: &str| {
        session.rest();
        let panel = session.panel(name);
        panel.pixels.as_chunks::<4>().0.contains(&RED)
    };
    for (show, parts, copies) in [
        (OnlyFirst, vec![FIRST], vec![]),
        (Duplicate, vec![FIRST], vec![SECOND]),
        (OnlySecond, vec![SECOND], vec![]),
        (Duplicate, vec![FIRST], vec![SECOND]),
        (Extend, vec![FIRST, SECOND], vec![]),
    ] {
        project(&session, show);
        assert_eq!(on(&session), (names(&parts), names(&copies)), "{show:?}");
        assert_eq!(session.call(State::projection), Some(show));
        for name in copies.iter().chain([parts.last().unwrap()]) {
            assert!(is_seen_on(name), "{show:?} on {name}");
        }
    }
    assert_eq!(session.place("One"), home);
}

#[test]
fn nobody_is_left_in_the_dark_and_the_same_displays_show_the_same_again() {
    let both = [(FIRST, "800x600"), (SECOND, "640x480+800+0")];
    let session = Session::with(&["800x600", "640x480"], |_| {});
    project(&session, OnlySecond);
    plug(&session, &both[..1]);
    assert_eq!(on(&session).0, names(&[FIRST]));
    let alone = session.call(|state| state.project(Duplicate)).unwrap_err();
    assert_eq!(
        alone.to_string(),
        "There is only one display, so there is nothing to choose."
    );
    plug(&session, &both);
    assert_eq!(on(&session).0, names(&[SECOND]));
    // Others have their own.
    plug(&session, &[both[0], ("At work", "1000x700")]);
    assert_eq!(on(&session).0, names(&[FIRST, "At work"]));
}

#[test]
fn a_layout_on_trial_goes_back_to_two_that_show_the_same() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    project(&session, Duplicate);
    let before = on(&session);
    let try_out = |displays: Vec<Display>| {
        let time = Duration::from_secs(60);
        session.call(move |state| state.try_displays(displays, time).unwrap());
    };
    let first = |text: &str| Display {
        name: FIRST.into(),
        ..parse_display(text).unwrap()
    };
    // The first one becomes larger, and the other one goes on to show it.
    try_out(vec![first("1000x700")]);
    assert_eq!(on(&session), before);
    session.call(State::keep_displays).unwrap();
    let second = Display {
        name: SECOND.into(),
        ..parse_display("640x480+1000+0").unwrap()
    };
    try_out(vec![first("1000x700"), second]);
    assert_eq!(on(&session).0, names(&[FIRST, SECOND]));
    session.call(State::drop_displays).unwrap();
    assert_eq!(on(&session), before);
    // Nobody can say yes to a trial that somebody has chosen something else in.
    try_out(vec![]);
    project(&session, Extend);
    assert_eq!(session.call(|state| state.displays_on_trial()), None);
    assert_eq!(on(&session).0, names(&[FIRST, SECOND]));
}

#[test]
fn what_makes_a_display_dark_goes_back_without_a_yes() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    let try_out = |show, time| {
        session.call(move |state| {
            state
                .try_projection(show, Duration::from_millis(time))
                .unwrap()
        });
    };
    let was = || session.call(|state| state.projection_before_trial());
    project(&session, Duplicate);
    let before = on(&session);
    try_out(OnlySecond, 60_000);
    assert_eq!(on(&session).0, names(&[SECOND]));
    // A second one goes back to what was there before the first.
    try_out(OnlyFirst, 60_000);
    assert_eq!((on(&session).0, was()), (names(&[FIRST]), Some(Duplicate)));
    session.call(State::drop_displays).unwrap();
    assert_eq!((on(&session), was()), (before.clone(), None));
    // Nobody says anything. A second is the shortest that it waits.
    try_out(OnlySecond, 0);
    session.until("the displays go back", |notice| {
        *notice == Notice::DisplaysChanged
            && session.call(|state| state.displays_on_trial().is_none())
    });
    assert_eq!(on(&session), before);
    assert_eq!(session.call(State::projection), Some(Duplicate));
    try_out(OnlySecond, 60_000);
    session.call(State::keep_displays).unwrap();
    assert_eq!((on(&session).0, was()), (names(&[SECOND]), None));
    assert_eq!(session.call(State::projection), Some(OnlySecond));
}

/// Until an app hears that its picture was shown, it draws no other one. It looks as if it hangs.
#[test]
fn an_app_goes_on_drawing_after_its_display_went_dark() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    let mut app = session.app();
    app.window("One", (200, 150), RED);
    session.put("One", 100, 100);
    session.rest();
    // Whoever has heard of a display may hold on to it after it is gone.
    let _held: Vec<Output> = session.call(|state| state.displays.outputs().cloned().collect());
    for show in [OnlySecond, Extend, OnlySecond] {
        project(&session, show);
        session.rest();
        let told = |app: &app::App| app.count(|seen| matches!(seen, Seen::Frame(_)));
        let before = told(&app);
        app.paint("One", if show == Extend { RED } else { BLUE });
        app.ask_for_frame("One");
        app.until("it may draw the next picture", |app| told(app) > before);
    }
}

/// The profile gets what somebody has said yes to a moment later. By then, they may be trying the next one.
#[test]
fn a_profile_that_says_nothing_new_leaves_a_trial_alone() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    let prefer = |show| {
        let together = [(format!("{FIRST} + {SECOND}"), show)];
        session.call(move |state| {
            let done = state.prefer_displays(vec![], vec![], Some(together.into()));
            (done.unwrap(), state.projection_before_trial()).1
        })
    };
    let try_first = || {
        let minute = Duration::from_secs(60);
        session.call(move |state| state.try_projection(OnlyFirst, minute).unwrap());
    };
    project(&session, OnlySecond);
    try_first();
    assert_eq!(prefer(OnlySecond), Some(OnlySecond));
    assert_eq!(on(&session).0, names(&[FIRST]));
    session.call(State::drop_displays).unwrap();
    assert_eq!(on(&session).0, names(&[SECOND]));
    // What is new counts at once, and there is nothing more to say yes to.
    try_first();
    assert_eq!(prefer(Extend), None);
    assert_eq!(on(&session).0, names(&[FIRST, SECOND]));
}
