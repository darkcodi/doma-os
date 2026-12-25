//! Pictures are the same from run to run, and what was drawn bit by bit looks like what is drawn at once.

mod common;

use common::{
    app::{Place, Seen},
    *,
};
use doma_compositor::{
    decor::{Decor, Dress, Fill, Paint},
    options::parse_display,
    picture::{Picture, PictureError},
    wm::{Frame, Insets, Rect, StackId},
};
use smithay::utils::Rectangle;

/// Windows, a popup, something on top of a window and a pointer that has moved.
fn busy(display: &str) -> (Session, common::app::App) {
    let session = Session::start(display);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    app.window("Two", (250, 180), GREEN);
    session.put("One", 40, 30);
    session.put("Two", 180, 120);
    let place = Place {
        anchor: (10, 10, 40, 20),
        size: (90, 70),
        reactive: false,
    };
    app.popup("Menu", "Two", place, WHITE, None);
    app.subsurface("Badge", "One", (5, 5), (20, 20), BLUE);
    session.input(motion(200.0, 150.0));
    app.roundtrip();
    session.rest();
    (session, app)
}

fn differences(one: &Picture, other: &Picture) -> usize {
    assert_eq!((one.width, one.height), (other.width, other.height));
    one.pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(other.pixels.as_chunks::<4>().0)
        .filter(|(one, other)| one != other)
        .count()
}

#[test]
fn a_picture_shows_what_is_there() {
    let (session, _app) = busy("600x400");
    let picture = session.picture("HEADLESS-1");
    assert_eq!((picture.width, picture.height), (600, 400));
    assert_eq!(picture.pixel(0, 0), Some(BLACK), "the desktop");
    assert_eq!(picture.pixel(300, 40), Some(RED), "the window behind");
    assert_eq!(picture.pixel(50, 40), Some(BLUE), "what lies on it");
    assert_eq!(picture.pixel(420, 290), Some(GREEN), "the window in front");
    assert_eq!(picture.pixel(200, 160), Some(WHITE), "its menu");
}

#[test]
fn two_pictures_in_a_row_and_two_runs_are_identical() {
    for display in ["600x400", "900x600*1.5", "600x400/90"] {
        let (first, _app) = busy(display);
        let one = first.picture("HEADLESS-1");
        let two = first.picture("HEADLESS-1");
        assert_eq!(one.pixels, two.pixels, "{display}: twice in a row");
        let (second, _other) = busy(display);
        let three = second.picture("HEADLESS-1");
        assert_eq!(one.pixels, three.pixels, "{display}: in another run");

        let files = ["one.png", "three.png"].map(|name| first.folder().join(name));
        one.save(&files[0]).unwrap();
        three.save(&files[1]).unwrap();
        assert_eq!(
            std::fs::read(&files[0]).unwrap(),
            std::fs::read(&files[1]).unwrap()
        );
    }
}

/// The panel is never drawn from nothing. After every step it has to look like a picture that is.
#[test]
fn drawing_only_what_changed_leaves_nothing_behind() {
    for display in ["640x480", "960x720*1.5", "800x600*1.25"] {
        let (session, mut app) = busy(display);
        let check = |step: &str| {
            session.rest();
            let panel = session.panel("HEADLESS-1");
            let fresh = session.call(|state| {
                let view = state.view_of_display("HEADLESS-1", true).unwrap();
                state.picture(&view).unwrap()
            });
            assert_eq!(differences(&panel, &fresh), 0, "{display}: {step}");
        };
        check("at first");
        for (x, y) in [(41, 30), (57, 61), (0, 0), (333, 200), (-50, -20)] {
            session.put("One", x, y);
            check(&format!("a window at {x}, {y}"));
        }
        for (x, y) in [(10.0, 10.0), (11.3, 10.7), (300.0, 250.0), (639.0, 0.0)] {
            session.input(motion(x, y));
            check(&format!("the pointer at {x}, {y}"));
        }
        app.close("Menu");
        check("without the menu");
        app.paint_part("Two", (20, 20, 33, 17), BLUE);
        check("a part of a window");
        let one = session.window("One");
        session.call(move |state| state.activate_window(one));
        check("the other window in front");
        session.call(move |state| state.minimize_window(one));
        check("one window less");
        app.close("Two");
        check("no window");
    }
}

#[test]
fn a_menu_that_reaches_onto_another_display_goes_with_its_window() {
    let session = Session::with(&["400x300", "400x300"], |_| {});
    let mut app = session.app();
    app.window("One", (200, 150), RED);
    session.put("One", 390, 50);
    let place = Place {
        anchor: (0, 0, 5, 5),
        size: (100, 80),
        reactive: false,
    };
    app.popup("Menu", "One", place, BLUE, None);
    // The window goes to the other display, and its menu still reaches back.
    session.put("One", 401, 50);
    session.rest();
    let blue = |session: &Session| {
        let picture = session.panel("HEADLESS-1");
        picture
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| **pixel == BLUE)
            .count()
    };
    assert!(blue(&session) > 0, "the menu isn't on the other display");
    let one = session.window("One");
    session.call(move |state| state.minimize_window(one));
    session.rest();
    assert_eq!(blue(&session), 0);
}

#[test]
fn a_window_has_its_picture_also_where_others_cover_it() {
    let (session, _app) = busy("600x400");
    let one = session.window("One");
    let picture = session.picture_of(one);
    assert_eq!((picture.width, picture.height), (300, 200));
    assert_eq!(picture.pixel(299, 199), Some(RED), "covered on the screen");
    assert_eq!(picture.pixel(10, 10), Some(BLUE));

    // A popup reaches out of its window, and next to it there is nothing.
    let place = Place {
        anchor: (0, 170, 40, 10),
        size: (30, 60),
        reactive: false,
    };
    let mut app = session.app();
    app.window("Three", (200, 180), GREEN);
    session.put("Three", 10, 10);
    app.popup("Tip", "Three", place, WHITE, None);
    let picture = session.picture_of(session.window("Three"));
    assert_eq!((picture.width, picture.height), (200, 240));
    assert_eq!(picture.pixel(5, 200), Some(WHITE));
    assert_eq!(picture.pixel(100, 200), Some([0, 0, 0, 0]));
}

#[test]
fn a_region_and_the_pointer() {
    let (session, _app) = busy("600x400");
    let take = |cursor| {
        session.call(move |state| {
            let area = Rectangle::new((190, 140).into(), (50, 40).into());
            let view = state.view_of_area(area, cursor);
            state.picture(&view).unwrap()
        })
    };
    let (without, with) = (take(false), take(true));
    assert_eq!((without.width, without.height), (50, 40));
    assert_eq!(without.pixel(12, 14), Some(WHITE));
    assert_eq!(with.pixel(12, 14), Some(BLACK), "inside the arrow");
}

#[test]
fn impossible_pictures_are_refused_with_a_reason() {
    let (session, mut app) = busy("600x400");
    let one = session.window("One");
    app.close("One");
    session.call(move |state| {
        assert!(matches!(
            state.view_of_window(one),
            Err(PictureError::NoWindow(_))
        ));
        let error = state.view_of_display("Projector", false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "There is no display called \"Projector\"."
        );
        for size in [(0, 10), (10, 0), (100_000, 10)] {
            let area = Rectangle::new((0, 0).into(), size.into());
            let view = state.view_of_area(area, false);
            assert!(matches!(state.picture(&view), Err(PictureError::Size(..))));
        }
    });
}

/// `clockwise` turns the picture on the panel, so that the corner at the top left ends up at the top right.
#[test]
fn displays_turn_clockwise() {
    for (display, corner) in [
        ("400x300", (5, 5)),
        ("400x300/90", (394, 5)),
        ("400x300/180", (394, 294)),
        ("400x300/270", (5, 294)),
    ] {
        let session = Session::start(display);
        let mut app = session.app();
        app.window("Corner", (50, 50), RED);
        session.put("Corner", 0, 0);
        app.roundtrip();
        session.rest();
        let panel = session.panel("HEADLESS-1");
        assert_eq!((panel.width, panel.height), (400, 300));
        assert_eq!(panel.pixel(corner.0, corner.1), Some(RED), "{display}");
        assert_eq!(panel.pixel(200, 150), Some(BLACK));
        // A picture of the desktop is the right way up.
        let picture = session.picture("HEADLESS-1");
        assert_eq!(picture.pixel(5, 5), Some(RED), "{display}");
    }
}

/// A made-up frame: a tab that is only as wide as it wants to be, and a border.
struct Painted {
    tab: Fill,
    border: Fill,
}

impl Decor for Painted {
    fn usual(&self) -> (Frame, Rect) {
        (Frame::default(), Rect::new(-4, -24, 80, 20))
    }

    fn layout(&mut self, dress: &Dress) -> Frame {
        Frame {
            border: Insets::new(4, 4, 4, 4),
            tabs: vec![(dress.stack.front, Rect::new(-4, -24, 80, 20))],
            ..Frame::default()
        }
    }

    fn paint(&mut self, dress: &Dress, _: f64) -> Vec<Paint> {
        let size = dress.stack.size;
        let tab = Rectangle::new((-4, -24).into(), (80, 20).into());
        let around = Rectangle::new((-4, -4).into(), (size.width + 8, size.height + 8).into());
        let color = if dress.stack.active {
            [0.0, 1.0, 0.0, 1.0]
        } else {
            [0.0, 0.0, 1.0, 1.0]
        };
        self.tab.set(tab, color);
        self.border.set(around, [1.0, 1.0, 1.0, 1.0]);
        vec![
            Paint::Fill(self.tab.clone()),
            Paint::Fill(self.border.clone()),
        ]
    }

    fn controls(&self, _: &Dress) -> Vec<doma_screens::protocol::Node> {
        Vec::new()
    }

    fn forget(&mut self, _: StackId) {}
}

#[test]
fn a_frame_from_another_module_is_drawn_around_the_window() {
    let session = Session::start("600x400*1.5");
    session.call(|state| {
        state.set_decor(Box::new(Painted {
            tab: Fill::new(Rectangle::default(), [0.0; 4]),
            border: Fill::new(Rectangle::default(), [0.0; 4]),
        }));
    });
    let mut app = session.app();
    app.window("Framed", (120, 80), RED);
    session.put("Framed", 40, 40);
    app.roundtrip();
    session.rest();
    let picture = session.picture_of(session.window("Framed"));
    // 128 × 108 logical pixels at 1.5.
    assert_eq!((picture.width, picture.height), (192, 162));
    let green = Some([0, 255, 0, 255]);
    assert_eq!(picture.pixel(10, 10), green, "the tab");
    assert_eq!(picture.pixel(150, 10), Some([0, 0, 0, 0]), "next to it");
    assert_eq!(picture.pixel(2, 100), Some(WHITE), "the border");
    assert_eq!(picture.pixel(6, 36), Some(RED), "the content meets it");
    assert_eq!(picture.pixel(5, 36), Some(WHITE));

    let tab = session.call(|state| {
        let window = state.windows.wm.windows().next().unwrap();
        window.tab
    });
    assert_eq!(tab, Rect::new(36, 16, 80, 20));
}

#[test]
fn a_new_size_scale_and_place_take_effect_at_once() {
    let (session, mut app) = busy("600x400");
    let set = |text: &'static str| {
        session
            .call(move |state| {
                let mut display = parse_display(text).unwrap();
                display.name = "HEADLESS-1".into();
                state.set_displays(vec![display])
            })
            .unwrap();
        session.rest();
        session.picture("HEADLESS-1")
    };
    let bigger = set("1200x800*2");
    assert_eq!((bigger.width, bigger.height), (1200, 800));
    assert_eq!(
        bigger.pixel(100, 80),
        Some(BLUE),
        "everything is twice as large"
    );
    app.until("the app hears of the new scale", |app| {
        app.saw(&Seen::BufferScale("One".into(), 2))
    });
    let back = set("600x400");
    assert_eq!((back.width, back.height), (600, 400));
    let panel = session.panel("HEADLESS-1");
    assert_eq!(panel.pixel(50, 40), Some(BLUE));
}
