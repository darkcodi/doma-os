//! How large the pointer is, on displays with different scales, and the rings that show where it is after `Ctrl` twice.

mod common;

use std::time::{Duration, Instant};

use common::{app::Seen, *};
use doma_compositor::{picture::Picture, seat::LEFT, state::State};

const CTRL: u32 = 29;
const RIGHT_CTRL: u32 = 97;
const A: u32 = 30;
/// One display beside the other. The second one begins at 600.
const TWO: [&str; 2] = ["600x400", "900x600*1.5"];
const DARK: [u8; 4] = [0, 0, 0, 255];

fn with_rings(displays: &[&str]) -> Session {
    let session = Session::with(displays, |_| {});
    session.call(|state| state.rings.on = true);
    session
}

/// Does all of this at once, so that the rings can't be over before somebody looks. Then `look`.
fn at_once<T: Send + 'static>(
    session: &Session,
    inputs: Vec<doma_compositor::seat::Input>,
    look: impl FnOnce(&mut State) -> T + Send + 'static,
) -> T {
    session.call(move |state| {
        for input in inputs {
            state.input(input);
        }
        look(state)
    })
}

fn twice() -> Vec<doma_compositor::seat::Input> {
    let (left, right) = (CTRL, RIGHT_CTRL);
    vec![key_down(left), key_up(left), key_down(right), key_up(right)]
}

fn shown(state: &mut State) -> bool {
    state.rings.are_shown()
}

fn look(state: &mut State, display: &str) -> Picture {
    let view = state.view_of_display(display, true).expect("the display");
    state.picture(&view).expect("a picture")
}

fn wait_until_they_are_gone(session: &Session) {
    let deadline = Instant::now() + PATIENCE;
    while session.call(shown) {
        assert!(Instant::now() < deadline, "the rings never end");
        session.quiet(Duration::from_millis(20));
    }
}

#[test]
fn rings_close_in_on_the_pointer_across_two_displays_and_then_everything_rests() {
    let session = with_rings(&TWO);
    session.input(motion(590.0, 200.0));
    session.rest();
    let before = session.panel("HEADLESS-1").pixels;
    let (first, second) = at_once(&session, twice(), |state| {
        (look(state, "HEADLESS-1"), look(state, "HEADLESS-2"))
    });
    // The first of them is 104 away, and has a dark line on both sides.
    assert_eq!(first.pixel(590 - 104, 200), Some(WHITE));
    assert_eq!(first.pixel(590 - 106, 200), Some(DARK));
    let there = (104 - 10) * 3 / 2;
    assert_eq!(second.pixel(there, 300), Some(WHITE));
    assert_eq!(second.pixel(there + 20, 300), Some(DESK));

    wait_until_they_are_gone(&session);
    session.rest();
    assert!(
        session.panel("HEADLESS-1").pixels == before,
        "a ring is left"
    );
    let frames = session.stats().frames;
    session.quiet(Duration::from_millis(500));
    assert_eq!(session.stats().frames, frames, "something goes on");
}

#[test]
fn they_are_above_a_window_that_fills_the_display_and_the_app_gets_its_ctrl() {
    let session = with_rings(&["600x400"]);
    let mut app = session.app();
    app.window("Film", (600, 400), RED);
    let id = session.window("Film");
    session.call(move |state| {
        state.windows.wm.set_fullscreen(id, true, None);
        state.windows_changed();
    });
    session.input(motion(300.0, 200.0));
    app.roundtrip();
    app.take();
    let picture = at_once(&session, twice(), |state| look(state, "HEADLESS-1"));
    assert_eq!(picture.pixel(300 - 104, 200), Some(WHITE));
    assert_eq!(picture.pixel(300 - 90, 200), Some(RED));
    app.roundtrip();
    for (key, pressed) in [
        (CTRL, true),
        (CTRL, false),
        (RIGHT_CTRL, true),
        (RIGHT_CTRL, false),
    ] {
        assert!(app.saw(&Seen::Key(key, pressed)), "{key} {pressed}");
    }
}

#[test]
fn what_is_not_ctrl_twice_shows_nothing() {
    let session = with_rings(&["600x400"]);
    // Nobody has a pointer yet.
    assert!(!at_once(&session, twice(), shown));
    session.input(motion(300.0, 200.0));
    let once = || vec![key_down(CTRL), key_up(CTRL)];
    let with = |between: Vec<_>| [once(), between, once()].concat();
    let copies = vec![key_down(CTRL), key_down(A), key_up(A), key_up(CTRL)];
    let holds = [vec![key_down(A)], twice(), vec![key_up(A)]].concat();
    for (what, inputs) in [
        ("once", once()),
        ("a click", with(vec![press(LEFT), release(LEFT)])),
        ("a letter", with(vec![key_down(A), key_up(A)])),
        ("Ctrl+A twice", [copies.clone(), copies].concat()),
        ("beside a key that is held", holds),
    ] {
        // Whatever was before is over.
        let inputs = [vec![press(LEFT), release(LEFT)], inputs].concat();
        assert!(!at_once(&session, inputs, shown), "{what}");
    }
    session.input(press(LEFT));
    session.input(release(LEFT));
    session.call(|state| state.rings.on = false);
    assert!(!at_once(&session, twice(), shown), "off");
    session.call(|state| {
        state.rings.on = true;
        state.cover();
    });
    assert!(!at_once(&session, twice(), shown), "while it is locked");
}

/// Where a picture with the pointer differs from one without it: left, top, right and bottom.
fn pointer_in(session: &Session, display: &'static str) -> (u32, u32, u32, u32) {
    let with = session.call(move |state| look(state, display));
    let without = session.picture(display);
    let differs = |(x, y): &(u32, u32)| with.pixel(*x, *y) != without.pixel(*x, *y);
    let all = (0..with.height).flat_map(|y| (0..with.width).map(move |x| (x, y)));
    all.filter(differs).fold(
        (u32::MAX, u32::MAX, 0, 0),
        |(left, top, right, bottom), (x, y)| {
            (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1))
        },
    )
}

#[test]
fn a_new_size_shows_at_once_on_displays_with_different_scales() {
    let session = Session::with(&TWO, |_| {});
    for (size, one, other) in [(24, 1, 1.5), (48, 2, 3.0), (72, 3, 5.0)] {
        session.call(move |state| state.cursor.set_size(size));
        session.input(motion(100.0, 100.0));
        session.rest();
        // The arrow is drawn with 11 x 19 pixels, and its tip is where the pointer is.
        let wanted = (100, 100, 100 + 11 * one, 100 + 19 * one);
        assert_eq!(pointer_in(&session, "HEADLESS-1"), wanted, "{size}");
        session.input(motion(700.0, 100.0));
        let (left, top, right, bottom) = pointer_in(&session, "HEADLESS-2");
        assert_eq!((left, top), (150, 150), "{size}");
        let large = |pixels: f64| (pixels * other).ceil() as u32;
        assert!(right.abs_diff(150 + large(11.0)) <= 1, "{size}: {right}");
        assert!(bottom.abs_diff(150 + large(19.0)) <= 1, "{size}: {bottom}");
    }
}
