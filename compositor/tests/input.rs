//! Keys, clicks, fingers and drags over the real wire, and who gets them.

mod common;

use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

use common::{
    app::{App, Seen},
    *,
};
use doma_compositor::{
    decor::{Decor, Dress, Paint},
    notice::Notice,
    options::Keyboard,
    seat::{Input, LEFT, MIDDLE, RIGHT},
    wm::{Frame, Frames, Insets, Size, WindowId},
};
use smithay::{
    backend::input::{Axis, AxisSource},
    input::pointer::AxisFrame,
};
use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;

fn keys_seen(app: &App) -> Vec<(u32, bool)> {
    app.notes
        .seen
        .iter()
        .filter_map(|seen| match seen {
            Seen::Key(key, pressed) => Some((*key, *pressed)),
            _ => None,
        })
        .collect()
}

fn buttons_seen(app: &App) -> Vec<(u32, bool)> {
    app.notes
        .seen
        .iter()
        .filter_map(|seen| match seen {
            Seen::Button(button, pressed) => Some((*button, *pressed)),
            _ => None,
        })
        .collect()
}

/// The shortcuts and taps among the notices so far.
fn commands(notices: &Receiver<Notice>) -> Vec<Notice> {
    notices
        .try_iter()
        .filter(|notice| matches!(notice, Notice::Shortcut(_) | Notice::SuperTapped))
        .collect()
}

fn two_windows(session: &Session) -> App {
    let mut app = session.app();
    app.window("Left", (200, 200), RED);
    app.window("Right", (200, 200), GREEN);
    session.put("Left", 50, 50);
    session.put("Right", 400, 50);
    app.roundtrip();
    app.take();
    app
}

#[test]
fn typing_goes_to_the_active_window() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session.tap(keys::A);
    app.until("the key arrives", |app| keys_seen(app).len() == 2);
    assert_eq!(keys_seen(&app), [(keys::A, true), (keys::A, false)]);
}

#[test]
fn a_click_activates_a_window_and_arrives_in_it() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session.click(60.0, 70.0);
    app.until("the click arrives", |app| buttons_seen(app).len() == 2);
    assert!(app.saw(&Seen::PointerEnter {
        on: "Left".into(),
        at: (10.0, 20.0)
    }));
    assert!(app.saw(&Seen::KeyboardEnter("Left".into())));
    let left = session.window("Left");
    assert_eq!(session.call(|state| state.windows.wm.active()), Some(left));

    session.click(300.0, 400.0);
    app.until("no window has the keyboard", |app| {
        app.saw(&Seen::KeyboardLeave("Left".into()))
    });
    assert_eq!(session.call(|state| state.windows.wm.active()), None);
}

#[test]
fn a_button_that_is_held_keeps_the_pointer_in_its_window() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session.inputs([motion(60.0, 60.0), press(LEFT), motion(450.0, 70.0)]);
    app.until("it follows outside", |app| {
        app.saw(&Seen::PointerMove(400.0, 20.0))
    });
    assert!(!app.saw(&Seen::PointerLeave("Left".into())));
    session.input(release(LEFT));
    app.until("it goes over to the other one", |app| {
        app.saw(&Seen::PointerEnter {
            on: "Right".into(),
            at: (50.0, 20.0),
        })
    });
}

#[test]
fn scrolling_goes_to_what_is_under_the_pointer() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session.input(motion(60.0, 60.0));
    session.input(Input::Scroll(
        AxisFrame::new(time())
            .source(AxisSource::Wheel)
            .value(Axis::Vertical, 15.0)
            .v120(Axis::Vertical, 120),
    ));
    app.until("it scrolls", |app| app.saw(&Seen::Scroll(0.0, 15.0)));
    let right = session.window("Right");
    assert_eq!(session.call(|state| state.windows.wm.active()), Some(right));
}

#[test]
fn clicks_go_through_where_a_window_does_not_want_them() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("Below", (300, 300), RED);
    app.window("Above", (300, 300), GREEN);
    session.put("Below", 50, 50);
    session.put("Above", 50, 50);
    app.takes_input("Above", (0, 0, 100, 100));
    app.take();
    session.input(motion(60.0, 60.0));
    session.input(motion(250.0, 250.0));
    app.until("the one behind gets it", |app| {
        app.saw(&Seen::PointerEnter {
            on: "Below".into(),
            at: (200.0, 200.0),
        })
    });
    assert!(app.saw(&Seen::PointerLeave("Above".into())));
}

#[test]
fn the_pointer_notices_what_moves_under_it() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session.input(motion(300.0, 300.0));
    session.put("Left", 250, 250);
    app.until("the window came to the pointer", |app| {
        app.saw(&Seen::PointerEnter {
            on: "Left".into(),
            at: (50.0, 50.0),
        })
    });
    app.close("Left");
    session.put("Right", 290, 290);
    app.until("and then the other one", |app| {
        app.saw(&Seen::PointerEnter {
            on: "Right".into(),
            at: (10.0, 10.0),
        })
    });
}

#[test]
fn the_pointer_stays_on_the_displays() {
    let session = Session::with(&["800x600", "640x480"], |_| {});
    let at = |session: &Session| {
        let at = session.call(|state| state.seat.pointer_location());
        (at.x.round() as i32, at.y.round() as i32)
    };
    for ((x, y), wanted) in [
        ((-50.0, 20.0), (0, 20)),
        ((900.0, 100.0), (900, 100)),
        ((5000.0, 100.0), (1440, 100)),
        ((1000.0, 590.0), (1000, 480)),
        ((f64::NAN, 3.0), (1000, 480)),
        ((f64::INFINITY, 3.0), (1000, 480)),
    ] {
        session.input(motion(x, y));
        assert_eq!(at(&session), wanted, "{x}, {y}");
    }
    session.input(Input::Motion {
        delta: (-10.0, -20.0).into(),
        unaccelerated: (-5.0, -10.0).into(),
        time: time(),
    });
    assert_eq!(at(&session), (990, 460));
}

#[test]
fn super_alone_is_a_tap_and_with_anything_else_it_is_not() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session.tap(keys::SUPER);
    assert_eq!(commands(&session.notices), [Notice::SuperTapped]);

    session.inputs([
        key_down(keys::SUPER),
        key_down(keys::A),
        key_up(keys::A),
        key_up(keys::SUPER),
    ]);
    session.inputs([key_down(keys::SUPER), motion(60.0, 60.0), press(MIDDLE)]);
    session.inputs([release(MIDDLE), key_up(keys::SUPER)]);
    session.inputs([key_down(keys::SHIFT), key_down(keys::SUPER)]);
    session.inputs([key_up(keys::SUPER), key_up(keys::SHIFT)]);
    assert_eq!(commands(&session.notices), []);

    session.tap(keys::SUPER);
    assert_eq!(commands(&session.notices), [Notice::SuperTapped]);
    // Apps see it go down and come up, like any other key.
    app.until("the last release", |app| {
        keys_seen(app)
            .iter()
            .filter(|key| **key == (keys::SUPER, false))
            .count()
            == 5
    });
}

#[test]
fn shortcuts_from_outside_are_taken_and_the_app_sees_nothing_of_them() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    let problems = session.call(|state| {
        state.seat.shortcuts.set(
            [
                ("blender", "Super+B"),
                ("rename", "F2"),
                ("nothing", "Super+Nonsense"),
            ]
            .map(|(id, keys)| (id.to_owned(), keys.to_owned())),
        )
    });
    assert_eq!(problems.len(), 1);
    session.inputs([
        key_down(keys::SUPER),
        key_down(keys::B),
        key_up(keys::SUPER),
        key_up(keys::B),
    ]);
    session.tap(keys::F2);
    session.tap(keys::B);
    app.until("the plain key arrives", |app| {
        keys_seen(app).contains(&(keys::B, false))
    });
    assert_eq!(
        commands(&session.notices),
        [
            Notice::Shortcut("blender".into()),
            Notice::Shortcut("rename".into())
        ]
    );
    assert_eq!(
        keys_seen(&app),
        [
            (keys::SUPER, true),
            (keys::SUPER, false),
            (keys::B, true),
            (keys::B, false),
        ],
        "neither half of a shortcut"
    );
}

#[test]
fn a_key_for_the_volume_goes_on_while_it_is_held_and_behind_the_lock_screen() {
    let session = Session::start("800x600");
    session.call(|state| {
        let list = [("louder", "XF86AudioRaiseVolume"), ("off", "XF86AudioMute")];
        let list = list.map(|(id, keys)| (id.to_owned(), keys.to_owned()));
        assert!(state.seat.shortcuts.set(list).is_empty());
        state.cover();
    });
    let is = |notice: &Notice, id: &str| *notice == Notice::Shortcut(id.into());
    session.inputs([key_down(keys::MUTE), key_down(keys::VOLUME_UP)]);
    let mut off = 0;
    for _ in 0..4 {
        session.until("it is louder once more", |notice| {
            off += usize::from(is(notice, "off"));
            is(notice, "louder")
        });
    }
    assert_eq!(off, 1, "that would go back and forth");
    session.inputs([key_up(keys::VOLUME_UP), key_up(keys::MUTE)]);
    commands(&session.notices);
    // Three times as long as it takes between two of them.
    let later = session.notices.recv_timeout(Duration::from_millis(300));
    assert!(!later.is_ok_and(|notice| is(&notice, "louder")));

    // Each press waits by itself, however soon it comes after the last one.
    let begin = Instant::now();
    session.tap(keys::VOLUME_UP);
    session.inputs([key_down(keys::VOLUME_UP)]);
    let louder = |notice: &Notice| is(notice, "louder");
    session.until("the first press", louder);
    session.until("the second one", louder);
    session.until("it goes on", louder);
    session.until("and on", louder);
    assert!(begin.elapsed() >= Duration::from_millis(600));
    session.inputs([key_up(keys::VOLUME_UP)]);
}

#[test]
fn shortcuts_work_with_every_layout() {
    let session = Session::with(&["800x600"], |options| {
        options.keyboard = Keyboard {
            layout: "gr,fr".into(),
            ..Keyboard::default()
        };
    });
    session.call(|state| {
        let list = [("b", "Super+B"), ("one", "Super+1"), ("plus", "Ctrl+Plus")];
        let list = list.map(|(id, keys)| (id.to_owned(), keys.to_owned()));
        assert!(state.seat.shortcuts.set(list).is_empty());
    });
    let with = |held: &[u32], key: u32| {
        session.inputs(held.iter().map(|held| key_down(*held)));
        session.tap(key);
        session.inputs(held.iter().map(|held| key_up(*held)));
        commands(&session.notices)
    };
    // Greek: the key says β, and other layouts have b on it.
    assert_eq!(
        with(&[keys::SUPER], keys::B),
        [Notice::Shortcut("b".into())]
    );
    session.call(|state| state.next_layout());
    // French: the key types &, and 1 with Shift. + is Shift and the key next to Backspace.
    assert_eq!(with(&[keys::SUPER], 2), [Notice::Shortcut("one".into())]);
    assert_eq!(
        with(&[keys::CTRL, keys::SHIFT], 13),
        [Notice::Shortcut("plus".into())]
    );
}

#[test]
fn a_new_layout_reaches_every_app_and_a_wrong_one_changes_nothing() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session
        .call(|state| {
            state.set_keyboard(&Keyboard {
                layout: "de".into(),
                rate: 50,
                delay: 200,
                ..Keyboard::default()
            })
        })
        .unwrap();
    app.until("the German keymap", |app| {
        app.count(|seen| matches!(seen, Seen::Keymap(names) if names.contains("German"))) == 1
            && app.saw(&Seen::Repeat(50, 200))
    });
    let error = session
        .call(|state| {
            state.set_keyboard(&Keyboard {
                layout: "klingon-from-nowhere".into(),
                ..Keyboard::default()
            })
        })
        .unwrap_err();
    assert!(error.to_string().contains("klingon-from-nowhere"));
    app.take();
    assert!(app.hears_nothing_for(std::time::Duration::from_millis(50)));
}

#[test]
fn a_compositor_starts_even_with_a_layout_that_does_not_exist() {
    let session = Session::with(&["800x600"], |options| {
        options.keyboard.layout = "klingon-from-nowhere".into();
    });
    let mut app = session.app();
    app.window("One", (100, 100), RED);
    session.tap(keys::A);
    app.until("a key arrives", |app| keys_seen(app).len() == 2);
}

/// The title of the active window.
fn active(session: &Session) -> Option<String> {
    session.call(|state| {
        let id = state.windows.wm.active()?;
        Some(state.windows.wm.info(id)?.title.to_string())
    })
}

fn three_windows(session: &Session) -> App {
    let mut app = session.app();
    for title in ["One", "Two", "Three"] {
        app.window(title, (100, 100), RED);
    }
    app
}

#[test]
fn alt_tab_returns_the_keyboard_to_the_dialog_that_was_in_use() {
    let session = Session::start("800x600");
    let mut other = session.app();
    other.window("Other", (100, 100), BLUE);
    let mut app = session.app();
    app.window("Project", (400, 300), RED);
    session.put("Project", 100, 100);
    // XWayland presents even some modal dialogs as ordinary windows with a parent.
    app.prepare_window("Settings", (200, 100), GREEN);
    app.toplevel("Settings")
        .set_parent(Some(app.toplevel("Project")));
    app.show_window("Settings");
    let switch = || {
        session.input(key_down(keys::ALT));
        session.tap(keys::TAB);
        session.input(key_up(keys::ALT));
    };
    switch();
    assert_eq!(active(&session).as_deref(), Some("Other"));
    app.roundtrip();
    app.take();
    switch();
    session.tap(keys::A);
    app.until("the key arrives", |app| keys_seen(app).len() == 2);
    assert!(app.saw(&Seen::KeyboardEnter("Settings".into())));
    assert!(!app.saw(&Seen::KeyboardEnter("Project".into())));

    // An explicit click on the parent still works for a dialog that lets it be used.
    session.click(120.0, 120.0);
    assert_eq!(active(&session).as_deref(), Some("Project"));
    switch();
    switch();
    assert_eq!(active(&session).as_deref(), Some("Project"));
}

#[test]
fn alt_tab_goes_through_the_windows_until_alt_is_up() {
    let session = Session::start("800x600");
    let mut app = three_windows(&session);
    let is = |title: &str| {
        assert_eq!(active(&session).as_deref(), Some(title));
    };
    let switch = |modifier: u32, tabs: usize| {
        session.input(key_down(modifier));
        for _ in 0..tabs {
            session.tap(keys::TAB);
        }
    };
    switch(keys::ALT, 1);
    is("Three");
    app.until("the app loses the keyboard", |app| {
        app.saw(&Seen::KeyboardLeave("Three".into()))
    });
    session.input(key_up(keys::ALT));
    is("Two");
    // The one used before comes first, and around the end it goes on with the first.
    switch(keys::ALT, 5);
    session.input(key_up(keys::ALT));
    is("One");
    switch(keys::ALT, 1);
    session.input(key_down(keys::SHIFT));
    session.tap(keys::TAB);
    session.tap(keys::TAB);
    session.inputs([key_up(keys::SHIFT), key_up(keys::ALT)]);
    is("Three");
    switch(keys::SUPER, 1);
    session.input(key_up(keys::SUPER));
    is("One");
    // Nothing happens after all.
    switch(keys::ALT, 1);
    session.tap(keys::ESC);
    session.input(key_up(keys::ALT));
    is("One");
    // The chosen one closes meanwhile.
    switch(keys::ALT, 1);
    app.close("Three");
    app.roundtrip();
    session.input(key_up(keys::ALT));
    is("Two");
    // A minimized one comes back.
    session.call(|state| {
        let id = state.windows.wm.active().unwrap();
        state.minimize_window(id);
    });
    is("One");
    switch(keys::ALT, 1);
    session.input(key_up(keys::ALT));
    is("Two");
}

#[test]
fn keys_close_maximize_and_minimize_windows() {
    let session = Session::start("800x600");
    let mut app = three_windows(&session);
    let with = |modifier: u32, key: u32| {
        session.input(key_down(modifier));
        session.tap(key);
        session.input(key_up(modifier));
    };
    let info = |title: &str| {
        let id = session.window(title);
        session.call(move |state| state.windows.wm.info(id).unwrap())
    };
    with(keys::SUPER, keys::UP_ARROW);
    app.until("it is large", |app| app.size("Three") == (800, 600));
    with(keys::SUPER, keys::UP_ARROW);
    assert!(info("Three").maximized);
    with(keys::SUPER, keys::DOWN_ARROW);
    assert!(!info("Three").maximized && !info("Three").minimized);
    with(keys::SUPER, keys::DOWN_ARROW);
    assert!(info("Three").minimized);
    assert_eq!(active(&session).as_deref(), Some("Two"));

    with(keys::SUPER, keys::D);
    assert_eq!(active(&session), None);
    assert!(info("One").minimized && info("Two").minimized);
    with(keys::SUPER, keys::D);
    assert_eq!(active(&session).as_deref(), Some("Two"));
    assert!(info("Three").minimized, "it was before");

    with(keys::ALT, keys::F4);
    app.until("the app is asked to close it", |app| {
        app.saw(&Seen::CloseWindow("Two".into()))
    });
}

#[test]
fn super_and_a_drag_move_and_resize_a_window() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session.inputs([key_down(keys::SUPER), motion(100.0, 100.0), press(LEFT)]);
    session.input(motion(102.0, 101.0));
    assert_eq!(session.place("Left").0, 50, "a shaky hand");
    session.inputs([motion(160.0, 130.0), release(LEFT)]);
    assert_eq!(session.place("Left"), (110, 80, 200, 200));

    // By the corner at the bottom right, because it is the nearest one.
    session.inputs([motion(300.0, 270.0), press(RIGHT), motion(350.0, 290.0)]);
    app.until("the app follows", |app| app.size("Left") == (250, 220));
    session.inputs([release(RIGHT), key_up(keys::SUPER)]);
    app.roundtrip();
    assert_eq!(session.place("Left"), (110, 80, 250, 220));
    assert_eq!(buttons_seen(&app), [], "the app saw no button");
    // Now it does again.
    session.click(150.0, 100.0);
    app.until("a click arrives", |app| buttons_seen(app).len() == 2);
}

#[test]
fn an_app_can_have_its_window_moved_and_resized() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    session.inputs([motion(60.0, 60.0), press(LEFT)]);
    app.until("the press arrives", |app| !buttons_seen(app).is_empty());
    let seat = app.seat().clone();
    app.toplevel("Left")._move(&seat, app.notes.press);
    app.roundtrip();
    session.inputs([motion(90.0, 100.0), release(LEFT)]);
    assert_eq!(session.place("Left"), (80, 90, 200, 200));

    session.inputs([motion(81.0, 91.0), press(LEFT)]);
    app.until("the next press arrives", |app| {
        buttons_seen(app)
            .iter()
            .filter(|(_, pressed)| *pressed)
            .count()
            == 2
    });
    app.toplevel("Left")
        .resize(&seat, app.notes.press, ResizeEdge::TopLeft);
    app.roundtrip();
    session.input(motion(51.0, 71.0));
    app.until("the app follows", |app| app.size("Left") == (230, 220));
    session.input(release(LEFT));
    app.roundtrip();
    assert_eq!(
        session.place("Left"),
        (50, 70, 230, 220),
        "the other corner stays"
    );

    // Without a button that is held, it can't.
    app.toplevel("Left")._move(&seat, app.notes.press);
    app.roundtrip();
    session.input(motion(500.0, 500.0));
    assert_eq!(session.place("Left"), (50, 70, 230, 220));
}

#[test]
fn escape_puts_a_dragged_window_back() {
    let session = Session::start("800x600");
    let app = two_windows(&session);
    session.inputs([key_down(keys::SUPER), motion(100.0, 100.0), press(LEFT)]);
    session.input(motion(300.0, 300.0));
    assert_eq!(session.place("Left").0, 250);
    session.tap(keys::ESC);
    assert_eq!(session.place("Left"), (50, 50, 200, 200));
    session.inputs([motion(310.0, 300.0), release(LEFT), key_up(keys::SUPER)]);
    assert_eq!(session.place("Left"), (50, 50, 200, 200));
    drop(app);
}

/// A title bar of 20 inside a border of 5, without any pictures.
struct Bars;

impl Decor for Bars {
    fn frames(&self) -> Frames {
        let normal = Frame {
            border: Insets::new(5, 25, 5, 5),
            title: 20,
            margin: 2,
            corner: 20,
            smallest: Size::new(50, 20),
        };
        let border = Insets::new(0, 20, 0, 0);
        Frames {
            normal,
            maximized: Frame { border, ..normal },
        }
    }

    fn paint(&mut self, _: &Dress, _: f64) -> Vec<Paint> {
        Vec::new()
    }

    fn controls(&self, _: &Dress) -> Vec<doma_screens::protocol::Node> {
        Vec::new()
    }

    fn forget(&mut self, _: WindowId) {}
}

fn with_titles(session: &Session) -> App {
    session.call(|state| state.set_decor(Box::new(Bars)));
    two_windows(session)
}

#[test]
fn a_title_bar_activates_and_moves_its_window() {
    let session = Session::start("800x600");
    let app = with_titles(&session);
    session.click(60.0, 35.0);
    let left = session.window("Left");
    assert_eq!(session.call(|state| state.windows.wm.active()), Some(left));
    assert_eq!(buttons_seen(&app), []);
    session.inputs([motion(200.0, 35.0), press(LEFT), motion(210.0, 75.0)]);
    session.input(release(LEFT));
    assert_eq!(session.place("Left"), (60, 90, 200, 200));
}

#[test]
fn an_edge_resizes_and_a_maximized_window_comes_off_with_its_size() {
    let session = Session::start("800x600");
    let mut app = with_titles(&session);
    session.inputs([motion(253.0, 150.0), press(LEFT), motion(283.0, 180.0)]);
    app.until("the app follows", |app| app.size("Left") == (230, 200));
    session.input(release(LEFT));
    app.roundtrip();
    assert_eq!(session.place("Left"), (50, 50, 230, 200));

    app.toplevel("Left").set_maximized();
    app.until("it takes all the room", |app| {
        app.size("Left") == (800, 580)
    });
    app.roundtrip();
    session.inputs([motion(300.0, 10.0), press(LEFT), motion(400.0, 100.0)]);
    app.until("it has its own size again", |app| {
        app.size("Left") == (230, 200)
    });
    session.input(release(LEFT));
    app.roundtrip();
    // The pointer is as far along the title as before: at 300 of 800, so at 86 of 230.
    assert_eq!(session.place("Left"), (314, 110, 230, 200));
}

#[test]
fn a_finger_taps_scrolls_and_moves_windows() {
    let session = Session::start("800x600");
    let mut app = with_titles(&session);
    session.inputs([
        finger_down(0, 60.0, 70.0),
        finger_down(1, 90.0, 70.0),
        Input::FingerFrame,
        finger_move(0, 60.0, 90.0),
        finger_up(0),
        finger_up(1),
        Input::FingerFrame,
    ]);
    app.until("both fingers are up", |app| {
        app.saw(&Seen::FingerUp(0)) && app.saw(&Seen::FingerUp(1))
    });
    assert!(app.saw(&Seen::FingerDown {
        on: "Left".into(),
        finger: 0,
        at: (10.0, 20.0)
    }));
    assert!(app.saw(&Seen::FingerMove(0, 10.0, 40.0)));
    let left = session.window("Left");
    assert_eq!(session.call(|state| state.windows.wm.active()), Some(left));

    app.take();
    session.inputs([
        finger_down(0, 60.0, 35.0),
        finger_move(0, 160.0, 135.0),
        finger_up(0),
        Input::FingerFrame,
    ]);
    assert_eq!(session.place("Left"), (150, 150, 200, 200));
    app.roundtrip();
    assert_eq!(app.count(|seen| matches!(seen, Seen::FingerDown { .. })), 0);
}

#[test]
fn copy_and_paste_between_two_apps() {
    let session = Session::start("800x600");
    let mut from = session.app();
    let mut to = session.app();
    from.window("From", (200, 200), RED);
    session.tap(keys::A);
    from.until("a key", |app| app.saw(&Seen::Key(keys::A, true)));
    let serial = from.notes.key;
    from.copy("Hello from the first app", serial);
    from.select("The middle button pastes this", serial);
    to.window("To", (200, 200), GREEN);
    to.until("the clipboard is offered", |app| {
        app.saw(&Seen::Clipboard(Some(vec!["text/plain".into()])))
            && app.saw(&Seen::Primary(Some(vec!["text/plain".into()])))
    });
    from.notes.seen.clear();
    // Both sources of this small app send what it copied last.
    assert_eq!(to.paste(&mut from), "The middle button pastes this");
    from.notes.seen.clear();
    assert_eq!(to.paste_primary(&mut from), "The middle button pastes this");
}

#[test]
fn only_the_active_app_sees_the_clipboard() {
    let session = Session::start("800x600");
    let mut from = session.app();
    let mut spy = session.app();
    spy.window("Spy", (200, 200), GREEN);
    from.window("From", (200, 200), RED);
    session.tap(keys::A);
    from.until("a key", |app| app.saw(&Seen::Key(keys::A, true)));
    spy.take();
    let serial = from.notes.key;
    from.copy("secret", serial);
    spy.roundtrip();
    assert_eq!(
        spy.count(|seen| matches!(seen, Seen::Clipboard(Some(_)))),
        0
    );
    // It can't replace it either.
    spy.copy("nonsense", serial);
    from.roundtrip();
    let still = session.window("From");
    assert_eq!(session.call(|state| state.windows.wm.active()), Some(still));
    let mut to = session.app();
    to.window("To", (100, 100), BLUE);
    to.until("the clipboard is offered", |app| {
        app.saw(&Seen::Clipboard(Some(vec!["text/plain".into()])))
    });
    from.notes.seen.clear();
    assert_eq!(to.paste(&mut from), "secret");
}

#[test]
fn something_is_dragged_from_one_app_to_another() {
    let session = Session::start("800x600");
    let mut from = session.app();
    let mut to = session.app();
    from.window("From", (200, 200), RED);
    to.window("To", (200, 200), GREEN);
    session.put("From", 50, 50);
    session.put("To", 400, 50);
    session.inputs([motion(60.0, 60.0), press(LEFT)]);
    from.until("the press arrives", |app| {
        app.saw(&Seen::Button(LEFT, true))
    });
    from.drag("From", "a file", Some(((30, 30), WHITE)));
    session.input(motion(420.0, 80.0));
    to.until("it hovers over the other app", |app| {
        app.saw(&Seen::DragEnter("To".into()))
    });
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(
        picture.pixel(430, 90),
        Some(WHITE),
        "it hangs on the pointer"
    );
    to.roundtrip();
    session.input(release(LEFT));
    to.until("it is dropped", |app| app.saw(&Seen::Dropped));
    assert_eq!(to.read_drop(&mut from), "a file");
    from.until("the first app knows", |app| app.saw(&Seen::DragDone));
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(430, 90), Some(GREEN));

    // Nothing is left of the drag.
    to.take();
    session.click(420.0, 80.0);
    to.until("a click arrives", |app| buttons_seen(app).len() == 2);
}

#[test]
fn a_covered_window_comes_to_the_front_unless_something_is_dragged_out_of_it() {
    let session = Session::start("800x600");
    let mut from = session.app();
    let mut to = session.app();
    from.window("From", (300, 200), RED);
    to.window("To", (300, 200), GREEN);
    session.put("From", 50, 50);
    session.put("To", 200, 100);
    let shared = |session: &Session| {
        session.rest();
        session.picture("HEADLESS-1").pixel(250, 150)
    };
    let front = session.window("From");
    let active = |session: &Session| session.call(|state| state.windows.wm.active());

    // The press makes it active. What it does shows only when the button is up.
    session.inputs([motion(60.0, 60.0), press(LEFT)]);
    from.until("the press arrives", |app| {
        app.saw(&Seen::Button(LEFT, true)) && app.saw(&Seen::KeyboardEnter("From".into()))
    });
    // GTK 3 starts a drag with the last serial number, so that has to be the one of the press.
    let seen = from.take();
    let place = |wanted: Seen| seen.iter().position(|seen| *seen == wanted);
    assert!(place(Seen::KeyboardEnter("From".into())) < place(Seen::Button(LEFT, true)));
    assert_eq!(active(&session), Some(front));
    assert_eq!(shared(&session), Some(GREEN));
    session.input(release(LEFT));
    assert_eq!(shared(&session), Some(RED));

    let goal = session.window("To");
    session.call(move |state| state.activate_window(goal));
    from.take();
    session.input(press(LEFT));
    from.until("the press arrives", |app| {
        app.saw(&Seen::Button(LEFT, true))
    });
    from.drag("From", "a file", None);
    session.input(motion(250.0, 150.0));
    to.until("it hovers over the window in front", |app| {
        app.saw(&Seen::DragEnter("To".into()))
    });
    // The compositor has to know that the app takes it.
    to.roundtrip();
    session.input(release(LEFT));
    to.until("it is dropped", |app| app.saw(&Seen::Dropped));
    assert_eq!(shared(&session), Some(GREEN));
}

#[test]
fn an_app_has_its_own_pointer_only_while_it_is_there() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    let pointer = |session: &Session, x: i32, y: i32| {
        session.rest();
        session.panel("HEADLESS-1").pixel(x as u32, y as u32)
    };
    session.input(motion(100.0, 100.0));
    app.until("the pointer arrives", |app| {
        app.count(|seen| matches!(seen, Seen::PointerEnter { .. })) == 1
    });
    app.set_cursor((16, 16), (8, 8), WHITE);
    assert_eq!(pointer(&session, 93, 93), Some(WHITE));
    assert_eq!(pointer(&session, 91, 91), Some(RED));
    app.hide_cursor();
    assert_eq!(pointer(&session, 101, 103), Some(RED));
    session.input(motion(300.0, 400.0));
    assert_eq!(pointer(&session, 302, 407), Some(WHITE), "the arrow");
}

#[test]
fn a_covered_session_shows_and_hears_nothing() {
    let session = Session::with(&["800x600"], |options| {
        options.backdrop = [1.0, 1.0, 1.0];
    });
    let mut app = two_windows(&session);
    session.input(motion(60.0, 60.0));
    app.roundtrip();
    session.call(|state| {
        let keys = [("b".to_owned(), "Super+B".to_owned())];
        state.seat.shortcuts.set(keys);
        state.cover();
    });
    session.until("it is covered", |notice| *notice == Notice::Covered(true));
    app.until("the keyboard is gone", |app| {
        app.saw(&Seen::KeyboardLeave("Right".into())) && app.saw(&Seen::PointerLeave("Left".into()))
    });
    session.rest();
    assert!(session.call(|state| state.is_cover_shown()));
    let picture = session.picture("HEADLESS-1");
    assert!(
        picture
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == WHITE)
    );
    let left = session.window("Left");
    assert!(session.call(move |state| state.view_of_window(left).is_err()));

    app.take();
    session.click(60.0, 60.0);
    session.tap(keys::A);
    session.tap(keys::SUPER);
    session.input(key_down(keys::SUPER));
    session.tap(keys::B);
    session.input(key_up(keys::SUPER));
    session.inputs([finger_down(0, 60.0, 60.0), finger_up(0)]);
    app.ask_for_frame("Left");
    assert!(app.hears_nothing_for(std::time::Duration::from_millis(100)));
    assert_eq!(commands(&session.notices), []);

    // A window that opens meanwhile isn't seen either.
    app.window("Late", (100, 100), BLUE);
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert!(
        picture
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == WHITE)
    );

    session.call(|state| state.uncover());
    app.until("it goes on", |app| {
        app.saw(&Seen::KeyboardEnter("Late".into())) && app.saw(&Seen::Frame("Left".into()))
    });
}

#[test]
fn a_session_can_start_covered() {
    let session = Session::with(&["800x600"], |options| options.locked = true);
    let mut app = session.app();
    app.window("One", (800, 600), RED);
    session.rest();
    let picture = session.panel("HEADLESS-1");
    assert!(picture.pixels.as_chunks::<4>().0.iter().all(|p| *p == DESK));
    // A surface of the cover is the only thing there, and has the keyboard.
    app.window("Lock", (400, 300), GREEN);
    session.call(|state| {
        let lock = state.windows.wm.windows().find(|w| &*w.title == "Lock");
        let surface = state.windows.surface(lock.unwrap().id).unwrap();
        let output = state.displays.outputs().next().unwrap().clone();
        state.set_cover_surface(&output, surface);
    });
    app.until("the lock has the keyboard", |app| {
        app.saw(&Seen::KeyboardEnter("Lock".into()))
    });
    assert!(!app.saw(&Seen::KeyboardEnter("One".into())));
    session.rest();
    let picture = session.panel("HEADLESS-1");
    assert_eq!(picture.pixel(10, 10), Some(GREEN));
    assert_eq!(picture.pixel(500, 500), Some(DESK));
    // Its program dies. The session stays covered.
    drop(app);
    session.until("it is gone", |notice| {
        matches!(notice, Notice::ClientLeft { .. })
    });
    session.rest();
    let picture = session.panel("HEADLESS-1");
    assert!(picture.pixels.as_chunks::<4>().0.iter().all(|p| *p == DESK));
    assert!(session.call(|state| state.is_covered()));
}

/// The top row of a ThinkPad T460s, its other keys, and what other keyboards have: the kernel's code, and what xkb makes of it.
/// `SAFE` ones work behind the lock screen, and those that go `ON` do so while they are held.
const PICTURES: &[(u32, &str, u8)] = &[
    (113, "XF86AudioMute", SAFE),
    (114, "XF86AudioLowerVolume", SAFE | ON),
    (115, "XF86AudioRaiseVolume", SAFE | ON),
    // `KEY_F20`, which udev makes of `KEY_MICMUTE`, and that one itself.
    (190, "XF86AudioMicMute", SAFE),
    (248, "XF86AudioMicMute", SAFE),
    (224, "XF86MonBrightnessDown", SAFE | ON),
    (225, "XF86MonBrightnessUp", SAFE | ON),
    (227, "XF86Display", 0),
    (238, "XF86WLAN", SAFE),
    (171, "XF86Tools", 0),
    (217, "XF86Search", 0),
    (144, "XF86Explorer", 0),
    (99, "Print", 0),
    (163, "XF86AudioNext", SAFE),
    (164, "XF86AudioPlay", SAFE),
    (165, "XF86AudioPrev", SAFE),
    (166, "XF86AudioStop", SAFE),
    (208, "XF86AudioForward", SAFE | ON),
    (168, "XF86AudioRewind", SAFE | ON),
    (228, "XF86KbdLightOnOff", SAFE),
    (229, "XF86KbdBrightnessDown", SAFE | ON),
    (230, "XF86KbdBrightnessUp", SAFE | ON),
    (237, "XF86Bluetooth", SAFE),
    (247, "XF86RFKill", SAFE),
    (140, "XF86Calculator", 0),
    (150, "XF86WWW", 0),
    (142, "XF86Sleep", SAFE),
    (152, "XF86ScreenSaver", 0),
    (155, "XF86Mail", 0),
    (157, "XF86MyComputer", 0),
    (161, "XF86Eject", 0),
    (206, "XF86Close", 0),
    (226, "XF86AudioMedia", 0),
    (235, "XF86Documents", 0),
    // Beyond what older apps can be told.
    (374, "XF86Keyboard", 0),
    (397, "XF86Calendar", 0),
    (431, "XF86DisplayToggle", 0),
    (444, "XF86NotificationCenter", 0),
    (530, "XF86TouchpadToggle", SAFE),
    (531, "XF86TouchpadOn", SAFE),
    (532, "XF86TouchpadOff", SAFE),
    (579, "XF86ControlPanel", 0),
    (581, "XF86Screensaver", 0),
    (583, "XF86Assistant", 0),
    (592, "XF86BrightnessMin", SAFE),
    (593, "XF86BrightnessMax", SAFE),
    (634, "XF86SelectiveScreenshot", 0),
];
const SAFE: u8 = 1;
const ON: u8 = 2;

fn with_every_picture(session: &Session) {
    session.call(|state| {
        let mut names: Vec<_> = PICTURES.iter().map(|(_, name, _)| *name).collect();
        names.dedup();
        let list = names
            .into_iter()
            .map(|name| (name.to_owned(), name.to_owned()));
        assert_eq!(state.seat.shortcuts.set(list), [""; 0]);
    });
}

/// Menus and the box with all windows need somebody who draws them.
fn with_frames(session: &Session) {
    session.call(|state| {
        let frames = doma_compositor::frame::Frames::new(&doma_look::LookPlace::find())
            .expect("the fonts are there");
        state.set_decor(Box::new(frames));
    });
}

fn shortcut(name: &str) -> Vec<Notice> {
    vec![Notice::Shortcut(name.into())]
}

/// Nobody notices if the session manager writes one down that no key can say.
#[test]
fn every_picture_that_the_session_manager_knows_is_tried_here() {
    let table = include_str!("../../services/session-manager/src/setup.rs");
    let table = table.split("#[cfg(test)]").next().unwrap();
    let keys = table.split('"').filter(|part| part.starts_with("XF86"));
    let mut count = 0;
    // Another level of a key that is there, and a button that has a test of its own.
    let others = ["XF86AudioPause", "XF86PowerOff"];
    for name in keys.filter(|name| !others.contains(name)) {
        assert!(
            PICTURES.iter().any(|(_, tried, _)| *tried == name),
            "{name}"
        );
        count += 1;
    }
    assert!(count > 40, "{count}");
}

#[test]
fn a_key_with_a_picture_does_the_same_wherever_somebody_is() {
    let session = Session::start("800x600");
    with_frames(&session);
    let mut app = two_windows(&session);
    with_every_picture(&session);
    let each = |where_: &str, works: &dyn Fn(u8) -> bool| {
        commands(&session.notices);
        for (code, name, how) in PICTURES {
            session.tap(*code);
            let wanted = if works(*how) { shortcut(name) } else { vec![] };
            assert_eq!(commands(&session.notices), wanted, "{name} {where_}");
        }
    };
    each("in a window", &|_| true);
    app.roundtrip();
    let codes = |app: &App| {
        keys_seen(app)
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>()
    };
    assert_eq!(codes(&app), [0; 0], "no app hears of them");

    session.call(|state| {
        let id = state.windows.wm.active().unwrap();
        state.windows.wm.set_fullscreen(id, true, None);
        state.windows_changed();
    });
    each("in an app that fills the screen", &|_| true);

    // Whatever opens something closes the menu, so it has to be opened again for each.
    for (code, name, how) in PICTURES {
        let open = session.call(|state| {
            let id = state.windows.wm.active().unwrap();
            state.open_window_menu(id, (100.0, 100.0).into());
            state.seat.window_menu().is_some()
        });
        assert!(open);
        session.tap(*code);
        assert_eq!(
            commands(&session.notices),
            shortcut(name),
            "{name} in a menu"
        );
        let open = session.call(|state| state.seat.window_menu().is_some());
        // A picture of the screen has the menu in it.
        assert_eq!(
            open,
            how & SAFE != 0 || *name == "Print",
            "{name} and the menu"
        );
    }
    session.call(|state| state.close_window_menu());

    session.call(|state| state.cover());
    each("behind the lock screen", &|how| how & SAFE != 0);
}

#[test]
fn only_some_keys_go_on_while_they_are_held() {
    let session = Session::start("800x600");
    with_every_picture(&session);
    commands(&session.notices);
    for (code, _, _) in PICTURES.iter().filter(|(_, _, how)| how & ON == 0) {
        session.input(key_down(*code));
    }
    let once = PICTURES.iter().filter(|(_, _, how)| how & ON == 0).count();
    // The one that goes on shows that enough time has passed for the others.
    session.input(key_down(keys::VOLUME_UP));
    let mut heard = commands(&session.notices);
    for _ in 0..3 {
        heard.push(session.until("it goes on", |notice| {
            *notice == Notice::Shortcut("XF86AudioRaiseVolume".into())
        }));
    }
    assert_eq!(heard.len(), once + 1 + 3);
    for (code, _, _) in PICTURES {
        session.input(key_up(*code));
    }
    for (code, name, _) in PICTURES.iter().filter(|(_, _, how)| how & ON != 0) {
        session.input(key_down(*code));
        for _ in 0..2 {
            session.until(name, |notice| *notice == Notice::Shortcut((*name).into()));
        }
        session.input(key_up(*code));
    }
}

/// The key with the assistant's picture on new laptops: for the kernel it is `Shift+Super+F23`.
#[test]
fn a_key_that_is_several_keys_at_once_is_a_single_one() {
    let session = Session::start("800x600");
    with_every_picture(&session);
    commands(&session.notices);
    let f23 = 193;
    session.inputs([keys::SUPER, keys::SHIFT, f23].map(key_down));
    session.inputs([f23, keys::SHIFT, keys::SUPER].map(key_up));
    assert_eq!(commands(&session.notices), shortcut("XF86Assistant"));
    // With something held on purpose, a picture is another shortcut.
    session.input(key_down(keys::SUPER));
    session.tap(217);
    session.input(key_up(keys::SUPER));
    assert_eq!(commands(&session.notices), []);
}

#[test]
fn what_belongs_to_an_app_goes_to_the_app() {
    let session = Session::start("800x600");
    let mut app = two_windows(&session);
    with_every_picture(&session);
    commands(&session.notices);
    // Back, forward, stop, reload, home, favorites, copy, paste, cut, undo, open, new, save, help, zoom. The last one is
    // `KEY_PRINT`: it prints what an app shows, and takes no picture of the screen.
    let codes = [
        158, 159, 128, 173, 172, 156, 133, 135, 137, 131, 134, 181, 234, 138, 418, 419, 210,
    ];
    for code in codes {
        session.tap(code);
    }
    app.until("the last key", |app| keys_seen(app).contains(&(210, false)));
    let heard: Vec<_> = codes
        .iter()
        .flat_map(|code| [(*code, true), (*code, false)])
        .collect();
    assert_eq!(keys_seen(&app), heard);
    assert_eq!(commands(&session.notices), []);
}

const ALL_WINDOWS: u32 = 120;
const ALL_APPS: u32 = 204;

#[test]
fn a_key_shows_all_windows_until_one_is_chosen() {
    let session = Session::start("800x600");
    with_frames(&session);
    let _app = three_windows(&session);
    with_every_picture(&session);
    let shows = || session.call(|state| state.seat.window_box().is_some());
    let is = |title: &str| {
        assert!(!shows());
        assert_eq!(active(&session).as_deref(), Some(title));
    };
    // Nothing is held, and it stays.
    session.tap(ALL_WINDOWS);
    assert!(shows());
    session.tap(keys::RIGHT_ARROW);
    session.tap(keys::LEFT_ARROW);
    assert!(shows());
    session.tap(28);
    is("Two");
    session.tap(ALL_WINDOWS);
    session.tap(keys::TAB);
    session.tap(28);
    is("One");
    // The same key, `Esc` and a click beside it leave everything as it was.
    session.tap(ALL_WINDOWS);
    session.tap(ALL_WINDOWS);
    is("One");
    session.tap(ALL_WINDOWS);
    session.tap(keys::ESC);
    is("One");
    session.tap(ALL_WINDOWS);
    session.inputs([motion(5.0, 5.0), press(LEFT), release(LEFT)]);
    is("One");
    // A click on an icon chooses its window.
    session.tap(ALL_WINDOWS);
    let at = session.call(|state| {
        let shown = state.seat.window_box().unwrap();
        let entry = shown.entries.iter().find(|entry| &*entry.title == "Three");
        let wanted = entry.unwrap().window;
        let area = shown.area();
        let places = (area.x..area.x + area.width)
            .flat_map(|x| (area.y..area.y + area.height).map(move |y| (x, y)));
        let mut places = places.filter(|(x, y)| {
            shown.window_at(doma_compositor::wm::Point::new(*x, *y)) == Some(wanted)
        });
        places.next().unwrap()
    });
    session.inputs([
        motion(f64::from(at.0) + 1.0, f64::from(at.1) + 1.0),
        press(LEFT),
        release(LEFT),
    ]);
    is("Three");
    // Something else opens, or only the volume changes.
    commands(&session.notices);
    session.tap(ALL_WINDOWS);
    session.tap(keys::VOLUME_UP);
    assert!(shows());
    session.tap(217);
    is("Three");
    assert_eq!(
        commands(&session.notices),
        [shortcut("XF86AudioRaiseVolume"), shortcut("XF86Search")].concat()
    );
    // The one for all apps is a tap on `Super`.
    session.tap(ALL_WINDOWS);
    session.tap(ALL_APPS);
    is("Three");
    assert_eq!(commands(&session.notices), [Notice::SuperTapped]);
    // The owner has something else on it.
    session.call(|state| {
        let list = [("mine".to_owned(), "XF86LaunchA".to_owned())];
        state.seat.shortcuts.set(list);
    });
    session.tap(ALL_WINDOWS);
    assert!(!shows());
    assert_eq!(commands(&session.notices), shortcut("mine"));
}

/// Wherever somebody is, the button leads to a question. Only the greeter and the lock screen get it themselves.
#[test]
fn the_power_button_is_heard_everywhere() {
    const POWER: u32 = 116;
    let session = Session::start("800x600");
    with_frames(&session);
    let mut app = two_windows(&session);
    session.call(|state| {
        let list = [("ask".to_owned(), "XF86PowerOff".to_owned())];
        assert_eq!(state.seat.shortcuts.set(list), [""; 0]);
    });
    let asks = |where_: &str| {
        commands(&session.notices);
        session.tap(POWER);
        assert_eq!(commands(&session.notices), shortcut("ask"), "{where_}");
    };
    asks("in a window");
    session.call(|state| {
        let id = state.windows.wm.active().unwrap();
        state.windows.wm.set_fullscreen(id, true, None);
        state.windows_changed();
    });
    asks("in an app that fills the screen");
    session.call(|state| {
        let id = state.windows.wm.active().unwrap();
        state.open_window_menu(id, (100.0, 100.0).into());
    });
    asks("in a menu");
    assert!(session.call(|state| state.seat.window_menu().is_none()));
    session.input(key_down(keys::ALT));
    session.tap(keys::TAB);
    asks("on the way to another window");
    assert!(session.call(|state| state.seat.window_box().is_none()));
    session.input(key_up(keys::ALT));
    app.roundtrip();
    assert!(!keys_seen(&app).contains(&(POWER, true)));
    // Nobody is there who could ask, as in the moment after a lock screen has crashed.
    session.call(|state| state.cover());
    asks("behind a cover without a lock screen");
}

/// As the question of the power button does over a film.
#[test]
fn a_window_that_opens_is_in_front_of_an_app_that_fills_the_screen() {
    let session = Session::start("800x600");
    let mut film = session.app();
    film.window("Film", (800, 600), RED);
    session.call(|state| {
        let id = state.windows.wm.active().unwrap();
        state.windows.wm.set_fullscreen(id, true, None);
        state.windows_changed();
    });
    film.roundtrip();
    let mut taskbar = session.app();
    taskbar.window("Shut down", (300, 200), GREEN);
    session.rest();
    assert_eq!(active(&session).as_deref(), Some("Shut down"));
    let picture = session.picture("HEADLESS-1");
    let green = |x, y| picture.pixel(x, y) == Some(GREEN);
    let shown = (0..800).any(|x| (0..600).any(|y| green(x, y)));
    assert!(shown, "it lies below the film");
}

mod layouts {
    use super::*;
    use doma_compositor::options::NextLayout;

    /// Three layouts, and what changes over.
    fn start(next: NextLayout) -> (Session, App) {
        let session = Session::with(&["800x600"], |options| {
            options.keyboard = Keyboard {
                layout: "us,de,gr".into(),
                next_layout: next,
                ..Keyboard::default()
            };
        });
        let mut app = session.app();
        app.window("One", (100, 100), RED);
        (session, app)
    }

    /// The layout that the app types with.
    fn group(app: &mut App) -> u32 {
        app.roundtrip();
        let group = app.last(|seen| match seen {
            Seen::Modifiers { group, .. } => Some(*group),
            _ => None,
        });
        group.unwrap_or(0)
    }

    fn chord(session: &Session, keys: &[u32]) {
        session.inputs(keys.iter().map(|key| key_down(*key)));
        session.inputs(keys.iter().rev().map(|key| key_up(*key)));
    }

    fn layout_names(session: &Session) -> Vec<String> {
        session.call(|state| {
            let keyboard = state.seat.keyboard().clone();
            keyboard.with_xkb_state(state, |context| {
                let xkb = context.xkb().lock().unwrap();
                let names = xkb
                    .layouts()
                    .map(|layout| xkb.layout_name(layout).to_owned());
                names.collect()
            })
        })
    }

    /// The codes of the keys that went to the app.
    fn typed(app: &App) -> Vec<u32> {
        let pressed = keys_seen(app).into_iter();
        pressed
            .filter(|(_, down)| *down)
            .map(|(key, _)| key)
            .collect()
    }

    #[test]
    fn super_and_space_go_through_all_of_them_in_every_app() {
        let (session, mut app) = start(NextLayout::SuperSpace);
        for expected in [1, 2, 0] {
            chord(&session, &[keys::SUPER, keys::SPACE]);
            assert_eq!(group(&mut app), expected);
        }
        // The app hears nothing of the space, and the main menu stays closed.
        assert!(!typed(&app).contains(&keys::SPACE));
        assert_eq!(commands(&session.notices), []);
        // The other keys are for apps then.
        chord(&session, &[keys::CTRL, keys::SHIFT]);
        assert_eq!(group(&mut app), 0);
    }

    #[test]
    fn a_shortcut_of_ones_own_comes_first() {
        let (session, mut app) = start(NextLayout::SuperSpace);
        session.call(|state| {
            let own = [("mine".to_owned(), "Super+Space".to_owned())];
            assert!(state.seat.shortcuts.set(own).is_empty());
        });
        chord(&session, &[keys::SUPER, keys::SPACE]);
        assert_eq!(
            commands(&session.notices),
            [Notice::Shortcut("mine".into())]
        );
        assert_eq!(group(&mut app), 0);
    }

    /// A slip in a profile that was written by hand, and one without the letters of most passwords. Nobody may be locked out by that.
    #[test]
    fn a_password_can_be_typed_with_whatever_a_profile_says() {
        let starts_with = |layouts: &str| {
            let session = Session::with(&["800x600"], |options| {
                options.keyboard = Keyboard::of(layouts.into(), String::new(), None);
            });
            layout_names(&session)
        };
        assert_eq!(starts_with("klingon,de,fr"), ["German", "French"]);
        assert_eq!(starts_with("gr"), ["Greek", "English (US)"]);
        assert_eq!(starts_with("klingon,ru"), ["Russian", "English (US)"]);
        assert_eq!(starts_with("gr,ru,ua,il,de").len(), 4);
        let (session, _app) = start(NextLayout::SuperSpace);
        let greek = Keyboard::of("gr".into(), String::new(), None);
        session
            .call(move |state| state.set_keyboard(&greek))
            .unwrap();
        assert_eq!(layout_names(&session), ["Greek", "English (US)"]);
    }

    #[test]
    fn a_single_layout_leaves_the_keys_to_apps() {
        let session = Session::start("800x600");
        let mut app = session.app();
        app.window("One", (100, 100), RED);
        chord(&session, &[keys::SUPER, keys::SPACE]);
        app.roundtrip();
        assert!(typed(&app).contains(&keys::SPACE));
    }

    #[test]
    fn two_keys_change_over_when_they_are_let_go_alone() {
        for (next, held) in [
            (NextLayout::LeftAltShift, keys::ALT),
            (NextLayout::CtrlShift, keys::CTRL),
        ] {
            let (session, mut app) = start(next);
            chord(&session, &[held, keys::SHIFT]);
            assert_eq!(group(&mut app), 1, "{next:?}");
            chord(&session, &[keys::SHIFT, held]);
            assert_eq!(group(&mut app), 2, "{next:?}");
            // A shortcut of an app, and windows.
            chord(&session, &[held, keys::SHIFT, keys::A]);
            chord(&session, &[held, keys::SHIFT, keys::TAB]);
            assert_eq!(group(&mut app), 2, "{next:?}");
            chord(&session, &[keys::SUPER, keys::SPACE]);
            assert_eq!(group(&mut app), 2, "{next:?}");
        }
    }

    #[test]
    fn what_caps_lock_does_counts_at_once_and_the_layout_stays() {
        let (session, mut app) = start(NextLayout::SuperSpace);
        chord(&session, &[keys::SUPER, keys::SPACE]);
        assert_eq!(group(&mut app), 1);
        let set = |change: fn(&mut doma_profile::Keyboard)| {
            let mut keys = doma_profile::Keyboard::default();
            change(&mut keys);
            let settings = Keyboard::of("us,gr,de".into(), String::new(), Some(keys));
            session
                .call(move |state| state.set_keyboard(&settings))
                .unwrap();
        };
        let state = || session.call(|state| state.seat.keyboard().modifier_state());
        // German is in another place now, and still in use.
        set(|keys| keys.num_lock = true);
        assert_eq!(group(&mut app), 2);
        assert!(state().num_lock);
        session.tap(keys::CAPS_LOCK);
        assert!(state().caps_lock);
        // Otherwise nobody could turn it off again.
        set(|keys| keys.caps_lock = doma_profile::CapsLock::Ctrl);
        assert!(!state().caps_lock && !state().num_lock);
        session.input(key_down(keys::CAPS_LOCK));
        assert!(state().ctrl);
        session.input(key_up(keys::CAPS_LOCK));
        set(|keys| keys.next_layout = NextLayout::CapsLock);
        assert_eq!(group(&mut app), 2);
        session.tap(keys::CAPS_LOCK);
        assert_eq!(group(&mut app), 0);
        assert!(!state().caps_lock);
        // Another first one is typed with at once.
        let german = Keyboard::of("de,us".into(), String::new(), None);
        session
            .call(move |state| state.set_keyboard(&german))
            .unwrap();
        assert_eq!(group(&mut app), 0);
        assert_eq!(layout_names(&session)[0], "German");
    }
}
