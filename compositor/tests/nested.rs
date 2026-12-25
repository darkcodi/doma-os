//! Doma in a window of another desktop. The other desktop is a headless Doma, never the owner's.

mod common;

use std::time::{Duration, Instant};

use common::{
    app::{App, Seen},
    *,
};
use doma_compositor::{
    notice::Notice,
    options::{Listen, Mode, Options, Renderer},
    seat::LEFT,
};

/// A desktop, and another one in its windows.
struct Two {
    // The inner one ends first.
    inner: Session,
    outer: Session,
}

impl Two {
    fn start(displays: &[&str]) -> Two {
        Two::with(displays, |_| {})
    }

    fn with(displays: &[&str], change: impl FnOnce(&mut Options)) -> Two {
        let outer = Session::start("1000x700");
        let socket = outer.socket();
        let inner = Session::with(displays, |options| {
            options.mode = Mode::Nested;
            options.renderer = Renderer::Pixman;
            options.outer = Some(socket);
            change(options);
        });
        for number in 1..=displays.len() {
            wait("the window opens", || {
                find(&outer, &format!("Doma (HEADLESS-{number})")).is_some()
            });
        }
        let two = Two { inner, outer };
        two.outer.rest();
        two
    }

    fn app(&self) -> App {
        self.inner.app()
    }

    /// Where the inner desktop's display is on the outer one.
    fn place(&self) -> (i32, i32, i32, i32) {
        self.outer.place("Doma (HEADLESS-1)")
    }

    /// Moves the outer pointer to a place on the inner desktop.
    fn point(&self, x: f64, y: f64) {
        let (left, top, ..) = self.place();
        self.outer
            .input(motion(f64::from(left) + x, f64::from(top) + y));
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "waited in vain until {what}");
        std::thread::park_timeout(Duration::from_millis(5));
    }
}

fn find(session: &Session, title: &str) -> Option<(i32, i32, i32, i32)> {
    let title = title.to_owned();
    session.call(move |state| {
        let windows = state.windows.wm.windows();
        let mut found = windows.filter(|info| *info.title == *title);
        found.next().map(|info| {
            let content = info.content;
            (content.x, content.y, content.width, content.height)
        })
    })
}

#[test]
fn a_window_shows_what_the_desktop_inside_shows() {
    let two = Two::start(&["400x300"]);
    let (left, top, width, height) = two.place();
    assert_eq!((width, height), (400, 300));
    let mut app = two.app();
    app.window("One", (100, 80), RED);
    two.inner.put("One", 50, 60);
    let spot = |x: i32, y: i32| ((left + x) as u32, (top + y) as u32);
    let shows = |x, y, color| {
        let (x, y) = spot(x, y);
        two.outer.picture("HEADLESS-1").pixel(x, y) == Some(color)
    };
    wait("the window arrives", || shows(100, 100, RED));
    assert!(shows(48, 100, BLACK) && shows(151, 100, BLACK));
    // The same pixels, not only the same places.
    let inner = two.inner.picture("HEADLESS-1");
    let outer = two.outer.picture("HEADLESS-1");
    for y in (0..300).step_by(7) {
        for x in (0..400).step_by(7) {
            let (there_x, there_y) = spot(x, y);
            assert_eq!(
                inner.pixel(x as u32, y as u32),
                outer.pixel(there_x, there_y),
                "{x}, {y}"
            );
        }
    }
    // A change arrives, too, and leaves nothing behind.
    two.inner.put("One", 200, 60);
    wait("the window moves", || shows(250, 100, RED));
    assert!(shows(100, 100, BLACK));
}

#[test]
fn clicks_keys_and_scrolling_reach_the_app_inside() {
    let two = Two::start(&["400x300*2"]);
    let mut app = two.app();
    app.window("One", (100, 80), RED);
    two.inner.put("One", 20, 30);
    // 100 pixels are 50 logical ones on a display with the scale 2.
    two.point(100.0, 100.0);
    app.until("the pointer comes in", |app| {
        app.saw(&Seen::PointerEnter {
            on: "One".into(),
            at: (30.0, 20.0),
        })
    });
    two.outer.inputs([press(LEFT), release(LEFT)]);
    app.until("the click arrives", |app| {
        app.saw(&Seen::Button(LEFT, true)) && app.saw(&Seen::Button(LEFT, false))
    });
    two.outer.tap(keys::A);
    app.until("the key arrives", |app| {
        app.saw(&Seen::Key(keys::A, true)) && app.saw(&Seen::Key(keys::A, false))
    });
    // The pointer goes away with the outer one, and comes back.
    let shown = |session: &Session| session.call(|state| state.cursor.visible);
    assert!(shown(&two.inner));
    two.outer.input(motion(999.0, 699.0));
    wait("the pointer leaves", || !shown(&two.inner));
    two.point(110.0, 100.0);
    wait("the pointer is back", || shown(&two.inner));
}

#[test]
fn a_held_key_is_let_go_when_the_window_loses_the_keyboard() {
    let two = Two::start(&["300x200"]);
    let mut other = two.outer.app();
    let mut app = two.app();
    app.window("One", (100, 80), RED);
    two.inner.put("One", 20, 30);
    two.point(50.0, 60.0);
    two.outer.inputs([press(LEFT), release(LEFT)]);
    two.outer.input(key_down(keys::A));
    app.until("the key arrives", |app| app.saw(&Seen::Key(keys::A, true)));
    // A new window outside gets the keyboard.
    other.window("Outside", (50, 50), GREEN);
    app.until("the key is let go", |app| {
        app.saw(&Seen::Key(keys::A, false))
    });
    two.outer.input(key_up(keys::A));
}

#[test]
fn super_belongs_to_the_desktop_inside_until_ctrl_and_alt_give_it_back() {
    let two = Two::start(&["300x200"]);
    let super_was_tapped = |session: &Session| {
        // Everything up to a mark that comes after the keys.
        session.call(|state| state.tell(Notice::PlacesChanged));
        let mut tapped = false;
        session.until("the mark comes", |notice| {
            tapped |= *notice == Notice::SuperTapped;
            *notice == Notice::PlacesChanged
        });
        tapped
    };
    two.point(50.0, 50.0);
    two.outer.inputs([press(LEFT), release(LEFT)]);
    two.outer.tap(keys::SUPER);
    two.inner
        .until("Super arrives", |notice| *notice == Notice::SuperTapped);
    assert!(!super_was_tapped(&two.outer), "both got it");

    let both = [keys::CTRL, keys::ALT];
    two.outer.inputs(both.map(key_down));
    two.outer.inputs(both.map(key_up));
    wait("the outer desktop has its keys back", || {
        two.outer.tap(keys::SUPER);
        super_was_tapped(&two.outer)
    });
    // A click takes them again.
    two.outer.inputs([press(LEFT), release(LEFT)]);
    wait("the desktop inside has the keys again", || {
        two.outer.tap(keys::SUPER);
        !super_was_tapped(&two.outer)
    });
}

#[test]
fn another_size_of_the_window_is_another_mode_of_the_display() {
    let two = Two::start(&["400x300"]);
    let id = two.outer.window("Doma (HEADLESS-1)");
    two.outer.call(move |state| {
        use doma_compositor::wm::Size;
        state.windows.wm.resize_to(id, Size::new(500, 350));
        state.windows_changed();
    });
    let size = |session: &Session| {
        let displays = session.call(|state| state.displays.described());
        (displays[0].width, displays[0].height)
    };
    wait("the display follows", || size(&two.inner) == (500, 350));
    wait("the picture is as large", || {
        let (.., width, height) = two.place();
        (width, height) == (500, 350)
    });
    // The other way round.
    two.inner
        .call(|state| {
            let mut displays = state.displays.described();
            (displays[0].width, displays[0].height) = (320, 240);
            state.set_displays(displays)
        })
        .unwrap();
    wait("the window follows", || {
        let (.., width, height) = two.place();
        (width, height) == (320, 240)
    });
    assert_eq!(size(&two.inner), (320, 240));
}

#[test]
fn every_display_has_a_window_and_the_last_one_ends_the_session() {
    let two = Two::start(&["300x200", "200x150"]);
    let displays = two.inner.call(|state| state.displays.described());
    assert_eq!(displays.len(), 2);
    assert_eq!(displays[1].x, 300);
    let close = |title: &str| {
        let id = two.outer.window(title);
        two.outer.call(move |state| state.close_window(id));
    };
    close("Doma (HEADLESS-1)");
    two.inner.until("the display is unplugged", |notice| {
        *notice == Notice::DisplaysChanged
    });
    wait("one display is left", || {
        two.inner.call(|state| state.displays.described()).len() == 1
    });
    close("Doma (HEADLESS-2)");
    two.inner
        .until("the session ends", |notice| *notice == Notice::Stopping);
}

#[test]
fn displays_come_and_go_as_windows() {
    let two = Two::start(&["300x200"]);
    two.inner
        .call(|state| {
            let mut displays = state.displays.described();
            let mut second = displays[0].clone();
            second.name = "Second".into();
            second.x = 300;
            displays.push(second);
            state.set_displays(displays)
        })
        .unwrap();
    wait("the second window opens", || {
        find(&two.outer, "Doma (Second)").is_some()
    });
    two.inner
        .call(|state| {
            let displays = state.displays.described();
            state.set_displays(displays[1..].to_vec())
        })
        .unwrap();
    wait("the first window closes", || {
        find(&two.outer, "Doma (HEADLESS-1)").is_none()
    });
    assert!(find(&two.outer, "Doma (Second)").is_some());
}

#[test]
fn at_rest_neither_desktop_does_anything() {
    let two = Two::start(&["400x300"]);
    let mut app = two.app();
    app.window("One", (100, 80), RED);
    two.inner.rest();
    two.outer.rest();
    // The last answers have to be on their way.
    app.roundtrip();
    let settled = |session: &Session| {
        let mut before = session.sleeps();
        loop {
            session.quiet(Duration::from_millis(200));
            let now = session.sleeps();
            if now == before {
                return now;
            }
            before = now;
        }
    };
    let before = (settled(&two.inner), settled(&two.outer));
    let frames = (two.inner.sleeps(), two.outer.sleeps());
    assert_eq!(before, frames);
    two.inner.quiet(Duration::from_secs(2));
    assert_eq!((two.inner.sleeps(), two.outer.sleeps()), before);
}

#[test]
fn a_small_change_stays_small_on_its_way_out() {
    let two = Two::start(&["400x300"]);
    two.inner.rest();
    two.outer.rest();
    two.point(100.0, 100.0);
    two.inner.rest();
    two.outer.rest();
    let before = two.outer.stats().damaged_pixels;
    two.point(101.0, 100.0);
    two.inner.rest();
    two.outer.rest();
    let drawn = two.outer.stats().damaged_pixels - before;
    assert!(drawn > 0 && drawn < 400 * 300 / 8, "{drawn} pixels");
}

#[test]
fn many_pictures_in_a_row_all_arrive() {
    let two = Two::start(&["200x200"]);
    let mut app = two.app();
    app.window("One", (40, 40), RED);
    for step in 0..40 {
        two.inner.put("One", step * 4, step * 4);
        two.inner.rest();
    }
    let (left, top, ..) = two.place();
    let picture = || two.outer.picture("HEADLESS-1");
    let at = |x: i32, y: i32| picture().pixel((left + x) as u32, (top + y) as u32);
    wait("the last one is there", || at(170, 170) == Some(RED));
    // Nothing is left of the others.
    for step in 0..38 {
        assert_eq!(at(step * 4, step * 4), Some(BLACK), "{step}");
    }
}

#[test]
fn a_locked_desktop_inside_shows_nothing_outside() {
    let two = Two::with(&["300x200"], |options| options.locked = true);
    let mut app = two.app();
    app.prepare_window("Secret", (300, 200), RED);
    app.show_window("Secret");
    app.roundtrip();
    two.inner.call(|state| state.redraw_all());
    two.inner.rest();
    let (left, top, ..) = two.place();
    let picture = two.outer.picture("HEADLESS-1");
    let color = picture.pixel((left + 150) as u32, (top + 100) as u32);
    assert_eq!(color, Some(BLACK));
}

#[test]
fn without_a_desktop_around_it_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let error = doma_compositor::run::Compositor::new(Options {
        mode: Mode::Nested,
        outer: Some(folder.path().join("nothing")),
        wayland: Listen::Off,
        ..Options::default()
    })
    .err()
    .expect("there is nothing to open a window on")
    .to_string();
    assert!(error.contains("no desktop to open a window on"), "{error}");
}

#[test]
fn it_stops_when_the_desktop_around_it_goes() {
    let two = Two::start(&["300x200"]);
    let Two { inner, outer } = two;
    outer.stop();
    inner.until("it stops, too", |notice| *notice == Notice::Stopping);
}
