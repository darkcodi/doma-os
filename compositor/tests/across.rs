//! Windows, menus and files on their way from one display to another, over the real wire. Where a window goes is tested in
//! `wm.rs`, without a compositor around it.

mod common;

use common::{
    app::{Place, Seen},
    *,
};
use doma_compositor::{
    frame::Frames,
    options::parse_display,
    seat::{Input, LEFT},
    wm::Side,
};
use doma_look::LookPlace;
use doma_screens::protocol::Display;

/// A laptop, and a larger display to the right of it whose upper edge is lower.
const PANEL: &str = "1200x900*1.5+0+0";
const DOCK: &str = "1000x800+800+200";

fn desk() -> Session {
    Session::with(&[PANEL, DOCK], |_| {})
}

fn with_frames() -> Session {
    let session = desk();
    session.call(|state| {
        let frames = Frames::new(&LookPlace::find()).expect("the fonts are there");
        state.set_decor(Box::new(frames));
    });
    session
}

fn send(session: &Session, arrow: u32) {
    session.inputs([key_down(keys::SUPER), key_down(keys::SHIFT)]);
    session.tap(arrow);
    session.inputs([key_up(keys::SHIFT), key_up(keys::SUPER)]);
}

#[test]
fn super_shift_and_an_arrow_move_the_window_to_the_display_on_that_side() {
    let session = desk();
    let mut app = session.app();
    app.window("One", (400, 300), RED);
    session.put("One", 100, 60);
    send(&session, keys::LEFT_ARROW);
    send(&session, keys::UP_ARROW);
    assert_eq!(
        session.place("One"),
        (100, 60, 400, 300),
        "nothing is there"
    );
    send(&session, keys::RIGHT_ARROW);
    app.until("it has half of the width again", |app| {
        app.size("One") == (500, 400)
    });
    app.roundtrip();
    assert_eq!(session.place("One"), (800 + 125, 200 + 80, 500, 400));
    send(&session, keys::RIGHT_ARROW);
    assert_eq!(session.place("One").0, 925);
    send(&session, keys::LEFT_ARROW);
    app.until("it has its size back", |app| app.size("One") == (400, 300));
    app.roundtrip();
    assert_eq!(session.place("One"), (100, 60, 400, 300));

    let one = session.window("One");
    session.call(move |state| state.maximize_window(one));
    app.until("it is maximized", |app| app.size("One") == (800, 600));
    send(&session, keys::RIGHT_ARROW);
    app.until("it fills the other one", |app| {
        app.size("One") == (1000, 800)
    });
    app.roundtrip();
    assert_eq!(session.place("One"), (800, 200, 1000, 800));
}

#[test]
fn the_menu_of_a_window_leads_to_the_other_display_if_there_is_one() {
    let session = with_frames();
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 100, 60);
    let names = |session: &Session| {
        let one = session.window("One");
        session.call(move |state| {
            state.open_window_menu(one, (110.0, 50.0).into());
            let menu = state.seat.window_menu().expect("the menu");
            let lines = menu.controls("one", doma_compositor::wm::Point::default());
            let names: Vec<_> = lines.into_iter().map(|line| line.name).collect();
            names
        })
    };
    let entry = "Move to the other display".to_owned();
    assert_eq!(names(&session)[3], entry);
    session.tap(24); // O
    app.roundtrip();
    assert!(session.place("One").0 > 800);
    session.call(|state| {
        let panel = parse_display(PANEL).unwrap();
        let name = "HEADLESS-1".into();
        state.set_displays(vec![Display { name, ..panel }]).unwrap();
    });
    assert!(!names(&session).contains(&entry));
}

/// One movement of the mouse, however far.
fn by(x: f64, y: f64) -> Input {
    Input::Motion {
        delta: (x, y).into(),
        unaccelerated: (x, y).into(),
        time: time(),
    }
}

#[test]
fn a_quick_movement_goes_to_the_next_display_only_where_it_begins() {
    let session = desk();
    let at = || {
        let at = session.call(|state| state.seat.pointer_location());
        (at.x.round() as i32, at.y.round() as i32)
    };
    for (from, (x, y), wanted, why) in [
        (
            (700.0, 100.0),
            (400.0, 0.0),
            (800, 100),
            "nothing is beside it up there",
        ),
        (
            (700.0, 100.0),
            (400.0, 150.0),
            (1100, 250),
            "on the other one",
        ),
        (
            (700.0, 400.0),
            (9000.0, 0.0),
            (1800, 400),
            "to its far edge",
        ),
        (
            (900.0, 700.0),
            (-300.0, 0.0),
            (800, 700),
            "below the first one",
        ),
        ((900.0, 300.0), (-300.0, -200.0), (600, 100), "back"),
        (
            (700.0, 500.0),
            (50.0, 900.0),
            (750, 600),
            "down to the edge",
        ),
    ] {
        session.input(motion(from.0, from.1));
        session.input(by(x, y));
        assert_eq!(at(), wanted, "{why}");
    }
}

/// Its middle is on one display, and the button that it belongs to on the other one.
#[test]
fn a_menu_is_sharp_on_the_display_that_it_is_on() {
    let session = desk();
    let mut app = session.app();
    app.window("One", (400, 200), RED);
    app.watch_scale("One");
    // Most of it is on the panel.
    session.put("One", 500, 300);
    app.until("it draws for the panel", |app| {
        app.saw(&Seen::Scale("One".into(), 1.5))
    });
    let place = Place {
        anchor: (340, 10, 30, 20),
        size: (120, 90),
        reactive: false,
    };
    app.popup("Menu", "One", place, BLUE, None);
    app.watch_scale("Menu");
    app.roundtrip();
    session.rest();
    app.roundtrip();
    let scales = |app: &app::App, name: &str| {
        app.last(|seen| match seen {
            Seen::Scale(on, scale) if on == name => Some(*scale),
            _ => None,
        })
    };
    assert_eq!(scales(&app, "Menu"), Some(1.0));
    assert_eq!(scales(&app, "One"), Some(1.5));
}

#[test]
fn a_display_that_goes_leaves_a_dragged_window_with_the_pointer() {
    let session = with_frames();
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 1000, 400);
    app.roundtrip();
    let hold = (1100.0, 390.0);
    session.inputs([motion(hold.0, hold.1), press(LEFT), motion(1150.0, 420.0)]);
    let (x, y, ..) = session.place("One");
    assert_eq!((x, y), (1050, 430));
    session.call(|state| {
        let panel = parse_display(PANEL).unwrap();
        let name = "HEADLESS-1".into();
        state.set_displays(vec![Display { name, ..panel }]).unwrap();
    });
    app.roundtrip();
    session.input(motion(500.0, 300.0));
    assert_eq!(session.place("One"), (400, 310, 300, 200));
    session.input(release(LEFT));
    session.input(motion(300.0, 300.0));
    assert_eq!(session.place("One").0, 400, "it was let go");
}

#[test]
fn a_file_is_dragged_to_an_app_on_the_other_display() {
    let session = desk();
    let (mut from, mut to) = (session.app(), session.app());
    from.window("From", (200, 200), RED);
    to.window("To", (200, 200), GREEN);
    session.put("From", 550, 300);
    session.put("To", 1000, 300);
    session.inputs([motion(560.0, 310.0), press(LEFT)]);
    from.until("the press arrives", |app| {
        app.saw(&Seen::Button(LEFT, true))
    });
    from.drag("From", "a file", Some(((30, 30), WHITE)));
    session.input(motion(790.0, 400.0));
    session.rest();
    // It hangs over the edge and is on both.
    let pixel = |name: &str, x, y| session.picture(name).pixel(x, y);
    assert_eq!(pixel("HEADLESS-1", 1192, 630), Some(WHITE));
    assert_eq!(pixel("HEADLESS-2", 10, 220), Some(WHITE));
    session.input(motion(1050.0, 400.0));
    to.until("it hovers over the other app", |app| {
        app.saw(&Seen::DragEnter("To".into()))
    });
    to.roundtrip();
    session.input(release(LEFT));
    to.until("it is dropped", |app| app.saw(&Seen::Dropped));
    assert_eq!(to.read_drop(&mut from), "a file");
}

/// While somebody holds it, it stays with the pointer, and nothing can take it away.
#[test]
fn a_window_that_is_held_goes_nowhere_by_itself() {
    let session = with_frames();
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 100, 60);
    session.inputs([motion(200.0, 50.0), press(LEFT), motion(760.0, 260.0)]);
    let there = session.place("One");
    let one = session.window("One");
    session.call(move |state| state.send_window(one, Side::Right));
    assert_eq!(session.place("One"), there);
    session.input(release(LEFT));
    // Resized across the edge, the opposite edge stays where it is.
    let (x, y, width, height) = session.place("One");
    let edge = (f64::from(x + width + 1), f64::from(y + 100));
    session.inputs([motion(edge.0, edge.1), press(LEFT)]);
    session.input(motion(edge.0 + 400.0, edge.1));
    app.until("the app follows", |app| app.size("One").0 == width + 400);
    session.input(release(LEFT));
    app.roundtrip();
    assert_eq!(session.place("One"), (x, y, width + 400, height));
}
