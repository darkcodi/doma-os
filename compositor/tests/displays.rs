//! Displays that come, go and change, and that nothing grows over time.

mod common;

use common::{app::Seen, *};
use doma_compositor::{notice::Notice, options::parse_display};
use doma_screens::protocol::Display;

fn display(name: &str, text: &str) -> Display {
    Display {
        name: name.into(),
        ..parse_display(text).unwrap()
    }
}

fn set(session: &Session, displays: Vec<Display>) -> Result<(), String> {
    session.call(move |state| {
        state
            .set_displays(displays)
            .map_err(|error| error.to_string())
    })
}

#[test]
fn a_window_moves_when_its_display_goes_and_returns_with_it() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    let mut app = session.app();
    app.window("One", (200, 150), RED);
    session.put("One", 1000, 100);
    app.until("it is on the second display", |app| {
        app.saw(&Seen::Enter("One".into(), "HEADLESS-2".into()))
    });
    set(&session, vec![display("HEADLESS-1", "800x600")]).unwrap();
    session.until("the displays have changed", |notice| {
        *notice == Notice::DisplaysChanged
    });
    let (x, y, ..) = session.place("One");
    assert!((0..800).contains(&x) && (0..600).contains(&y), "{x}, {y}");
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(x as u32 + 5, y as u32 + 5), Some(RED));

    set(
        &session,
        vec![
            display("HEADLESS-1", "800x600"),
            display("HEADLESS-2", "640x480+800+0"),
        ],
    )
    .unwrap();
    assert_eq!(session.place("One"), (1000, 100, 200, 150));
    app.roundtrip();
    app.paint("One", GREEN);
    session.rest();
    assert_eq!(session.panel("HEADLESS-2").pixel(205, 105), Some(GREEN));
}

#[test]
fn without_any_display_everything_goes_on() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (200, 150), RED);
    session.put("One", 300, 200);
    set(&session, Vec::new()).unwrap();
    session.inputs([motion(10.0, 10.0), press(0x110), release(0x110)]);
    app.paint("One", BLUE);
    app.window("Two", (100, 100), GREEN);
    session.rest();
    set(&session, vec![display("New", "1000x700")]).unwrap();
    session.rest();
    let picture = session.picture("New");
    assert_eq!((picture.width, picture.height), (1000, 700));
    let blue = |pixel: &&[u8; 4]| **pixel == BLUE;
    assert!(
        picture
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(blue)
            .count()
            > 10_000
    );
}

#[test]
fn an_impossible_layout_changes_nothing() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    let before = session.call(|state| state.displays.described());
    let good = || display("HEADLESS-1", "1024x768");
    for (bad, reason) in [
        (
            Display {
                scale: 0.0,
                ..good()
            },
            "scale",
        ),
        (
            Display {
                scale: f64::NAN,
                ..good()
            },
            "scale",
        ),
        (
            Display {
                rotation: 45,
                ..good()
            },
            "rotation",
        ),
        (Display { width: 0, ..good() }, "size is empty"),
        (
            Display {
                width: u32::MAX,
                ..good()
            },
            "larger than",
        ),
        (
            Display {
                refresh: 0,
                ..good()
            },
            "refresh",
        ),
        (
            Display {
                x: i32::MIN,
                ..good()
            },
            "too far",
        ),
        (good(), "two displays"),
    ] {
        let error = set(&session, vec![good(), bad]).unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert_eq!(session.call(|state| state.displays.described()), before);
    }
}

#[test]
fn an_app_can_ask_for_a_display_that_has_just_gone() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    // It has the list of displays, and one of them goes before it has asked for anything.
    let mut app = session.app();
    set(&session, vec![display("HEADLESS-1", "800x600")]).unwrap();
    app.outputs();
    app.window("One", (100, 100), RED);
}

#[test]
fn displays_can_change_again_and_again() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (200, 150), RED);
    for round in 0..40 {
        let text = ["640x480", "1200x900*1.5", "800x600/90", "500x500*2/270"][round % 4];
        let mut displays = vec![display("HEADLESS-1", text)];
        if round % 3 == 0 {
            displays.push(display("Second", "640x480+3000+0"));
        }
        set(&session, displays).unwrap();
        app.roundtrip();
        session.input(motion(round as f64 * 100.0, 50.0));
    }
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert!(picture.pixels.as_chunks::<4>().0.contains(&RED));
}

/// Open files, threads and mapped memory of this process, which has the compositor in it.
fn usage() -> (usize, usize) {
    let count = |path| std::fs::read_dir(path).unwrap().count();
    (count("/proc/self/fd"), count("/proc/self/task"))
}

#[test]
fn nothing_is_left_of_a_thousand_windows() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("Stays", (100, 100), GREEN);
    let rounds = |app: &mut app::App, count| {
        for _ in 0..count {
            app.window("Comes and goes", (120, 90), RED);
            let place = app::Place {
                anchor: (0, 0, 10, 10),
                size: (30, 30),
                reactive: false,
            };
            app.popup("Menu", "Comes and goes", place, BLUE, None);
            app.close("Menu");
            app.close("Comes and goes");
        }
    };
    rounds(&mut app, 20);
    session.rest();
    let before = usage();
    rounds(&mut app, 1000);
    session.rest();
    let after = usage();
    // Other tests run in the same process and open a few of their own.
    assert!(after.0 < before.0 + 200, "{before:?} became {after:?}");
    let windows = session.call(|state| state.windows.wm.windows().count());
    assert_eq!(windows, 1);
}
