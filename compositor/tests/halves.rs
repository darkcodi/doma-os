//! Windows on half of a display, over the real wire: with the keys, by dragging, and the outline that shows where a window goes.
//! The rules themselves are tested in `wm.rs`, without a compositor around them.

mod common;

use common::{app::Seen, *};
use doma_compositor::{frame::Frames, seat::LEFT, wm::Rect};
use doma_look::LookPlace;
use wayland_protocols::xdg::shell::client::xdg_toplevel::State;

fn with_frames(displays: &[&str]) -> Session {
    let session = Session::with(displays, |_| {});
    session.call(|state| {
        let frames = Frames::new(&LookPlace::find()).expect("the fonts are there");
        state.set_decor(Box::new(frames));
    });
    session
}

fn with_super(session: &Session, arrow: u32) {
    session.input(key_down(keys::SUPER));
    session.tap(arrow);
    session.input(key_up(keys::SUPER));
}

/// A window with its frame.
fn outer(session: &Session, title: &str) -> Rect {
    let id = session.window(title);
    session.call(move |state| {
        let drawn = state.windows.wm.drawn();
        drawn.iter().find(|drawn| drawn.window == id).unwrap().outer
    })
}

fn title(session: &Session, title: &str) -> (f64, f64) {
    let id = session.window(title);
    let bar = session.call(move |state| state.windows.info(id).unwrap().title_bar);
    (
        f64::from(bar.x + bar.width / 2),
        f64::from(bar.y + bar.height / 2),
    )
}

fn states(app: &app::App, name: &str) -> Vec<State> {
    app.last(|seen| match seen {
        Seen::Window { on, states, .. } if on == name => Some(states.clone()),
        _ => None,
    })
    .expect("the window was told something")
}

const TILED: [State; 4] = [
    State::TiledLeft,
    State::TiledRight,
    State::TiledTop,
    State::TiledBottom,
];

#[test]
fn super_and_an_arrow_put_the_window_onto_a_half_and_its_app_is_told() {
    let session = with_frames(&["1200x900*1.5"]);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 100, 60);
    let before = session.place("One");
    let mut press = |arrow, wanted: Option<Rect>, what: &str| {
        with_super(&session, arrow);
        app.roundtrip();
        app.roundtrip();
        let told = states(&app, "One");
        let half = wanted.is_some_and(|rect| rect.width == 400);
        assert!(TILED.iter().all(|state| told.contains(state) == half));
        assert_eq!(told.contains(&State::Maximized), what == "maximized");
        match wanted {
            Some(wanted) => assert_eq!(outer(&session, "One"), wanted, "{what}"),
            None => assert_eq!(session.place("One"), before, "{what}"),
        }
        let (_, _, width, height) = session.place("One");
        assert_eq!(app.size("One"), (width, height), "{what}: what it draws");
    };
    let (left, right) = (Rect::new(0, 0, 400, 600), Rect::new(400, 0, 400, 600));
    let whole = Rect::new(0, 0, 800, 600);
    press(keys::LEFT_ARROW, Some(left), "left");
    press(keys::LEFT_ARROW, Some(left), "nothing is there");
    press(keys::RIGHT_ARROW, None, "back");
    press(keys::RIGHT_ARROW, Some(right), "right");
    press(keys::UP_ARROW, Some(whole), "maximized");
    press(keys::DOWN_ARROW, None, "back in its place");
    press(keys::LEFT_ARROW, Some(left), "left again");
    press(keys::DOWN_ARROW, None, "back");
    with_super(&session, keys::DOWN_ARROW);
    let one = session.window("One");
    let info = session.call(move |state| state.windows.info(one).unwrap());
    assert!(info.minimized);
}

#[test]
fn in_full_screen_the_arrows_leave_the_half_alone() {
    let session = with_frames(&["800x600"]);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let one = session.window("One");
    let info = || session.call(move |state| state.windows.info(one).unwrap());
    let fill = |on| {
        session.call(move |state| {
            state.windows.wm.set_fullscreen(one, on, None);
            state.windows_changed();
        });
    };
    with_super(&session, keys::LEFT_ARROW);
    fill(true);
    for arrow in [keys::RIGHT_ARROW, keys::LEFT_ARROW, keys::UP_ARROW] {
        with_super(&session, arrow);
        assert!(info().fullscreen && !info().minimized);
    }
    // As with any other window in full screen.
    with_super(&session, keys::DOWN_ARROW);
    assert!(info().minimized);
    session.call(move |state| state.activate_window(one));
    fill(false);
    app.roundtrip();
    app.roundtrip();
    assert_eq!(outer(&session, "One"), Rect::new(0, 0, 400, 600));
}

#[test]
fn the_menu_of_a_window_on_a_half_can_take_it_back() {
    let session = with_frames(&["800x600"]);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let before = session.place("One");
    with_super(&session, keys::RIGHT_ARROW);
    app.roundtrip();
    app.roundtrip();
    assert_ne!(session.place("One"), before);
    session.input(key_down(keys::ALT));
    session.tap(keys::SPACE);
    session.input(key_up(keys::ALT));
    session.tap(19); // R
    app.roundtrip();
    app.roundtrip();
    assert_eq!(session.place("One"), before);
}

/// Black and white dots, one beside the other, and nothing else.
fn is_dotted(picture: &doma_compositor::picture::Picture, area: Rect) -> bool {
    let mut dark = 0;
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            match picture.pixel(x as u32, y as u32) {
                Some(BLACK) => dark += 1,
                Some(WHITE) => {}
                _ => return false,
            }
        }
    }
    let all = area.width * area.height;
    (dark * 2 - all).abs() <= all / 20
}

#[test]
fn the_outline_is_as_wide_as_an_edge_and_leaves_nothing_behind() {
    // The size in pixels, the scale, how wide the line is, and one dot of it.
    for (display, (width, height), line, dot) in [
        ("640x480", (640, 480), 4, 1),
        ("800x600*1.25", (800, 600), 5, 1),
        ("960x720*1.5", (960, 720), 6, 2),
    ] {
        let session = with_frames(&[display]);
        let mut app = session.app();
        app.window("One", (200, 120), RED);
        session.put("One", 250, 200);
        app.roundtrip();
        let check = |step: &str| {
            session.rest();
            let panel = session.panel("HEADLESS-1");
            let fresh = session.call(|state| {
                let view = state.view_of_display("HEADLESS-1", true).unwrap();
                state.picture(&view).unwrap()
            });
            assert!(panel.pixels == fresh.pixels, "{display}: {step}");
        };
        let ground = session.picture("HEADLESS-1");
        let (x, y) = title(&session, "One");
        session.inputs([motion(x, y), press(LEFT), motion(x - 30.0, y + 40.0)]);
        check("on the way");
        session.input(motion(0.0, 300.0));
        check("at the left edge");
        let picture = session.picture("HEADLESS-1");
        let half = width / 2;
        for area in [
            Rect::new(0, 0, half, line),
            Rect::new(0, height - line, half, line),
            Rect::new(0, line, line, height - 2 * line),
            Rect::new(half - line, line, line, height - 2 * line),
        ] {
            assert!(is_dotted(&picture, area), "{display}: {area:?}");
        }
        let at = |x: i32, y: i32| picture.pixel(x as u32, y as u32);
        assert_eq!((at(0, 0), at(dot, dot)), (Some(WHITE), Some(WHITE)));
        assert_eq!((at(dot, 0), at(0, dot)), (Some(BLACK), Some(BLACK)));
        for (x, y) in [(line, line), (half - line - 1, 40), (half, 40)] {
            let before = ground.pixel(x as u32, y as u32);
            assert_eq!(at(x, y), before, "{display}: {x}, {y} is beside it");
        }
        let logical = f64::from(width) / f64::from(line) * 4.0;
        session.input(motion(logical / 2.0, 0.0));
        check("at the upper edge");
        let picture = session.picture("HEADLESS-1");
        assert!(is_dotted(&picture, Rect::new(0, 0, width, line)));
        session.input(motion(logical - 0.01, 300.0));
        check("at the right edge");
        let picture = session.picture("HEADLESS-1");
        let area = Rect::new(half, 0, width - half, line);
        assert!(is_dotted(&picture, area), "{display}: {area:?}");
        assert!(!is_dotted(&picture, Rect::new(0, 0, half, line)));
        session.input(motion(logical / 2.0, 250.0));
        check("away from it");
        session.input(motion(0.0, 300.0));
        session.tap(keys::ESC);
        session.input(release(LEFT));
        check("after Esc");
        assert_eq!(session.place("One"), (250, 200, 200, 120));
        // Elsewhere on the title, or it would be a double-click.
        let x = x + 30.0;
        session.inputs([motion(x, y), press(LEFT), motion(logical - 0.01, 300.0)]);
        session.input(release(LEFT));
        app.roundtrip();
        app.roundtrip();
        check("on the right half");
        let (half, high) = ((logical / 2.0) as i32, (height * 4 / line));
        assert_eq!(outer(&session, "One"), Rect::new(half, 0, half, high));
    }
}

#[test]
fn both_halves_at_a_shared_edge_accept_a_drag_that_skips_over_the_edge() {
    for (start, over, wanted) in [
        (200, 806.5, Rect::new(400, 0, 400, 600)),
        (1000, 793.5, Rect::new(800, 100, 400, 600)),
    ] {
        let session = with_frames(&["800x600+0+0", "1200x900*1.5+800+100"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", start, 200);
        let (x, y) = title(&session, "One");
        session.inputs([motion(x, y), press(LEFT), motion(over, 300.0)]);
        let outline = || session.call(|state| state.windows.wm.outline());
        assert_eq!(outline(), Some(wanted));
        // Another event on the far side mustn't change the half under our hands.
        session.input(motion(over, 310.0));
        assert_eq!(outline(), Some(wanted));
        session.input(release(LEFT));
        app.roundtrip();
        app.roundtrip();
        assert_eq!(outer(&session, "One"), wanted);
    }
}

#[test]
fn a_window_can_go_straight_across_a_shared_edge_or_back_to_it() {
    let session = with_frames(&["800x600+0+0", "1200x900*1.5+800+100"]);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 300, 200);
    let (x, y) = title(&session, "One");
    session.inputs([motion(x, y), press(LEFT)]);
    let outline = |x: f64, y: f64| {
        session.input(motion(x, y));
        session.call(|state| state.windows.wm.outline())
    };
    let left = Rect::new(400, 0, 400, 600);
    assert_eq!(outline(796.0, 300.0), Some(left));
    assert_eq!(outline(800.0, 300.0), Some(left));
    assert_eq!(outline(950.0, 300.0), None);
    assert_eq!(outline(804.0, 300.0), Some(Rect::new(800, 100, 400, 600)));
    assert_eq!(outline(799.99, 50.0), Some(left), "nothing is beside it");
    let right = Rect::new(1200, 100, 400, 600);
    assert_eq!(outline(1599.99, 300.0), Some(right));
    session.input(release(LEFT));
    app.roundtrip();
    app.roundtrip();
    assert_eq!(outer(&session, "One"), right);
    // The same with the keys: over to the nearer half, and with Shift a half stays the same one.
    with_super(&session, keys::LEFT_ARROW);
    with_super(&session, keys::LEFT_ARROW);
    with_super(&session, keys::LEFT_ARROW);
    app.roundtrip();
    app.roundtrip();
    assert_eq!(outer(&session, "One"), left);
    session.input(key_down(keys::SHIFT));
    with_super(&session, keys::RIGHT_ARROW);
    session.input(key_up(keys::SHIFT));
    app.roundtrip();
    app.roundtrip();
    assert_eq!(outer(&session, "One"), right);
}
