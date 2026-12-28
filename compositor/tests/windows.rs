//! Windows and popups over the real wire: what an app asks for and what it is told.

mod common;

use common::{
    app::{Place, Seen},
    *,
};
use doma_compositor::notice::Notice;
use wayland_client::Proxy;
use wayland_protocols::xdg::{
    decoration::zv1::client::zxdg_toplevel_decoration_v1::Mode, shell::client::xdg_toplevel::State,
};

fn last_window(app: &app::App, name: &str) -> ((i32, i32), Vec<State>) {
    app.last(|seen| match seen {
        Seen::Window { on, size, states } if on == name => Some((*size, states.clone())),
        _ => None,
    })
    .expect("the window was told something")
}

fn popup(app: &app::App, name: &str) -> ((i32, i32), (i32, i32)) {
    app.last(|seen| match seen {
        Seen::Popup { on, at, size } if on == name => Some((*at, *size)),
        _ => None,
    })
    .expect("the popup was told something")
}

fn menu(anchor: (i32, i32, i32, i32), size: (i32, i32)) -> Place {
    Place {
        anchor,
        size,
        reactive: false,
    }
}

#[test]
fn a_window_opens_becomes_active_and_closes() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.until("it opens", |notice| {
        matches!(notice, Notice::WindowOpened(_))
    });
    let (.., width, height) = session.place("One");
    assert_eq!((width, height), (300, 200), "the app chose its size");
    app.until("it is active", |app| {
        last_window(app, "One").1.contains(&State::Activated)
    });
    assert!(app.saw(&Seen::KeyboardEnter("One".into())));
    assert!(app.saw(&Seen::Enter("One".into(), "HEADLESS-1".into())));

    app.window("Two", (100, 100), GREEN);
    app.until("the first one isn't active any more", |app| {
        !last_window(app, "One").1.contains(&State::Activated)
    });
    app.take();
    app.close("Two");
    session.until("it closes", |notice| {
        matches!(notice, Notice::WindowClosed(_))
    });
    app.until("the first one is active again", |app| {
        app.saw(&Seen::KeyboardEnter("One".into()))
    });
}

#[test]
fn an_app_is_asked_before_its_window_closes() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("Letter", (300, 200), RED);
    let id = session.window("Letter");
    session.call(move |state| state.close_window(id));
    app.until("it is asked", |app| {
        app.saw(&Seen::CloseWindow("Letter".into()))
    });
    assert_eq!(
        session.window("Letter"),
        id,
        "it stays until the app agrees"
    );
}

#[test]
fn a_window_that_hides_and_shows_itself_is_a_new_one() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let first = session.window("One");
    let surface = app.surface("One").clone();
    surface.attach(None, 0, 0);
    surface.commit();
    app.roundtrip();
    assert!(session.call(|state| state.windows.wm.windows().next().is_none()));
    app.forget_picture("One");
    // The compositor has forgotten everything about it, as the protocol says.
    app.toplevel("One").set_title("One".into());
    app.show_window("One");
    assert_ne!(session.window("One"), first);
}

#[test]
fn maximizing_and_filling_the_screen_change_the_size() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("Film", (300, 200), RED);
    let before = session.place("Film");
    app.toplevel("Film").set_maximized();
    app.roundtrip();
    app.roundtrip();
    let (size, states) = last_window(&app, "Film");
    assert_eq!(size, (800, 600));
    assert!(states.contains(&State::Maximized));
    assert_eq!(session.place("Film"), (0, 0, 800, 600));

    app.toplevel("Film").unset_maximized();
    app.roundtrip();
    app.roundtrip();
    assert_eq!(session.place("Film"), before);

    app.toplevel("Film").set_fullscreen(None);
    app.roundtrip();
    app.roundtrip();
    let (size, states) = last_window(&app, "Film");
    assert_eq!(size, (800, 600));
    assert!(states.contains(&State::Fullscreen));
    app.toplevel("Film").unset_fullscreen();
    app.roundtrip();
    app.roundtrip();
    assert_eq!(session.place("Film"), before);
    assert!(!last_window(&app, "Film").1.contains(&State::Fullscreen));
}

#[test]
fn a_film_smaller_than_the_screen_has_black_around_it() {
    let session = Session::with(&["800x600"], |options| {
        options.backdrop = [1.0, 1.0, 1.0];
    });
    let mut app = session.app();
    app.window("Film", (300, 200), RED);
    app.stops_following("Film");
    app.toplevel("Film").set_fullscreen(None);
    app.roundtrip();
    session.rest();
    let picture = session.picture("HEADLESS-1");
    let red = picture
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| **pixel == RED)
        .count();
    assert_eq!(red, 300 * 200);
    assert_eq!(picture.pixel(1, 1), Some(BLACK));
    assert_eq!(picture.pixel(799, 599), Some(BLACK));
}

#[test]
fn every_request_gets_an_answer_even_if_nothing_changes() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    app.take();
    app.toplevel("One").unset_maximized();
    app.roundtrip();
    app.roundtrip();
    assert!(app.count(|seen| matches!(seen, Seen::Window { .. })) >= 1);
}

#[test]
fn what_an_app_wants_before_its_first_picture_counts() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.prepare_window("Film", (300, 200), RED);
    app.toplevel("Film").set_fullscreen(None);
    app.show_window("Film");
    let first = app.last(|seen| match seen {
        Seen::Window { size, .. } => Some(*size),
        _ => None,
    });
    assert_eq!(first, Some((800, 600)));
    assert_eq!(app.size("Film"), (800, 600), "its first picture is right");
}

#[test]
fn a_minimized_window_is_told_to_rest_and_comes_back() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    app.toplevel("One").set_minimized();
    app.roundtrip();
    app.until("it is told", |app| {
        last_window(app, "One").1.contains(&State::Suspended)
    });
    app.until("it leaves the display", |app| {
        app.saw(&Seen::Leave("One".into(), "HEADLESS-1".into()))
    });
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert!(picture.pixels.as_chunks::<4>().0.iter().all(|p| *p == DESK));
    let id = session.window("One");
    session.call(move |state| state.activate_window(id));
    app.until("it is back", |app| {
        !last_window(app, "One").1.contains(&State::Suspended)
    });
}

#[test]
fn windows_behind_the_lock_screen_are_told_to_rest() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let told = |app: &app::App, name: &str| {
        app.last(|seen| match seen {
            Seen::Window { on, states, .. } if on == name => {
                Some(states.contains(&State::Suspended))
            }
            _ => None,
        })
    };
    let rests = |app: &app::App, name: &str| told(app, name) == Some(true);
    session.call(|state| state.cover());
    app.until("it is told", |app| rests(app, "One"));
    // One that opens meanwhile still draws its first picture. Some apps never do if they have to rest before.
    app.window("Two", (100, 100), GREEN);
    let first = app.notes.seen.iter().find_map(|seen| match seen {
        Seen::Window { on, states, .. } if on == "Two" => Some(states.contains(&State::Suspended)),
        _ => None,
    });
    assert_eq!(first, Some(false));
    app.until("the new one is told, too", |app| rests(app, "Two"));
    session.call(|state| state.uncover());
    app.until("both are back", |app| {
        !rests(app, "One") && !rests(app, "Two")
    });

    let session = Session::with(&["800x600"], |options| options.locked = true);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    app.until("it is told from the start", |app| rests(app, "One"));
}

#[test]
fn the_compositor_always_draws_the_title_bar() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.prepare_window("One", (300, 200), RED);
    let decoration = app.decorate("One");
    decoration.set_mode(Mode::ClientSide);
    app.show_window("One");
    assert!(app.saw(&Seen::Decoration(Mode::ServerSide)));
    app.take();
    decoration.set_mode(Mode::ClientSide);
    app.roundtrip();
    // It is answered, and the answer hasn't changed.
    assert!(app.count(|seen| matches!(seen, Seen::Window { .. })) >= 1);
    decoration.unset_mode();
    app.roundtrip();
    assert!(!app.saw(&Seen::Decoration(Mode::ClientSide)));
    assert!(app.has_global("org_kde_kwin_server_decoration_manager"));
}

#[test]
fn a_dialog_opens_in_front_of_its_window() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("Letter", (400, 300), RED);
    app.prepare_window("Save", (200, 100), GREEN);
    let parent = app.toplevel("Letter").clone();
    app.toplevel("Save").set_parent(Some(&parent));
    app.show_window("Save");
    let (letter, save) = (session.window("Letter"), session.window("Save"));
    let info = session.call(move |state| state.windows.wm.info(save).unwrap());
    assert_eq!(info.parent, Some(letter));
    let letter = session.place("Letter");
    let save = session.place("Save");
    assert_eq!(save.0 - letter.0, 100, "in the middle");
    assert_eq!(save.1 - letter.1, 100);
}

#[test]
fn title_and_app_are_known_and_can_change() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let id = session.window("One");
    app.toplevel("One").set_title("Letter – changed".into());
    app.toplevel("One").set_app_id("writer".into());
    app.roundtrip();
    let info = session.call(move |state| state.windows.wm.info(id).unwrap());
    assert_eq!(&*info.title, "Letter – changed");
    assert_eq!(&*info.app, "writer");
    assert_eq!(info.pid, Some(std::process::id()));
}

#[test]
fn a_popup_opens_where_the_app_wants_it() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 100, 100);
    app.popup(
        "Menu",
        "One",
        menu((20, 10, 60, 20), (90, 120)),
        WHITE,
        None,
    );
    assert_eq!(popup(&app, "Menu"), ((20, 30), (90, 120)));
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(121, 131), Some(WHITE));
    // It reaches out of its window.
    assert_eq!(picture.pixel(121, 249), Some(WHITE));

    // One popup out of another.
    app.popup(
        "Submenu",
        "Menu",
        menu((80, 0, 10, 20), (50, 50)),
        BLUE,
        None,
    );
    session.rest();
    assert_eq!(session.picture("HEADLESS-1").pixel(202, 152), Some(BLUE));
    app.close("Submenu");
    app.close("Menu");
    session.rest();
    assert_eq!(session.picture("HEADLESS-1").pixel(121, 131), Some(RED));
}

#[test]
fn a_popup_stays_on_the_display() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 480, 380);
    // Below the button there is no room, so it opens above. At the right edge it slides to the left.
    app.popup(
        "Menu",
        "One",
        menu((250, 170, 40, 20), (120, 100)),
        WHITE,
        None,
    );
    let ((x, y), size) = popup(&app, "Menu");
    assert_eq!(size, (120, 100));
    assert_eq!((480 + x, 380 + y), (680, 450));
}

#[test]
fn a_popup_can_move_and_follow_its_window() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 100, 100);
    let reactive = Place {
        reactive: true,
        ..menu((20, 10, 60, 20), (90, 120))
    };
    app.popup("List", "One", reactive, WHITE, None);
    app.reposition("List", menu((50, 10, 60, 20), (90, 120)), 7);
    assert!(app.saw(&Seen::PopupMoved("List".into(), 7)));
    assert_eq!(popup(&app, "List").0, (50, 30));

    app.reposition("List", reactive, 8);
    session.put("One", 100, 480);
    app.until("it opens above now", |app| {
        popup(app, "List").0 == (20, -110)
    });
}

#[test]
fn a_menu_takes_the_keyboard_and_closes_with_a_click_elsewhere() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 100, 100);
    session.inputs([motion(130.0, 115.0), press(0x110)]);
    app.until("the press arrives", |app| {
        app.saw(&Seen::Button(0x110, true))
    });
    let serial = app.notes.press;
    app.popup(
        "Menu",
        "One",
        menu((20, 10, 60, 20), (90, 120)),
        WHITE,
        Some(serial),
    );
    session.input(release(0x110));
    app.until("the menu has the keyboard", |app| {
        app.saw(&Seen::KeyboardEnter("Menu".into()))
    });
    session.tap(keys::A);
    session.input(motion(140.0, 150.0));
    app.until("the pointer is on it", |app| {
        app.last(|seen| match seen {
            Seen::PointerEnter { on, .. } => Some(on.clone()),
            _ => None,
        }) == Some("Menu".into())
    });
    assert!(!app.saw(&Seen::PopupDone("Menu".into())));
    app.take();
    session.click(700.0, 500.0);
    app.until("the menu closes", |app| {
        app.saw(&Seen::PopupDone("Menu".into()))
    });
    app.close("Menu");
    // The click went to the desktop, so no window is active. A click on the window gives it the keyboard back.
    session.click(130.0, 250.0);
    app.until("the window has the keyboard", |app| {
        app.saw(&Seen::KeyboardEnter("One".into()))
    });
}

#[test]
fn a_menu_beside_another_one_gives_the_keyboard_back_to_that() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.tap(keys::A);
    app.until("the key arrives", |app| app.saw(&Seen::Key(keys::A, true)));
    let serial = Some(app.notes.key);
    let (first, beside) = (
        menu((20, 10, 60, 20), (90, 120)),
        menu((80, 0, 10, 20), (90, 60)),
    );
    app.popup("Menu", "One", first, WHITE, serial);
    app.popup("Beside", "Menu", beside, WHITE, serial);
    app.until("the second menu has the keyboard", |app| {
        app.saw(&Seen::KeyboardEnter("Beside".into()))
    });
    app.roundtrip();
    let keyboard = |seen: &Seen| match seen {
        Seen::KeyboardEnter(on) => Some(on.clone()),
        _ => None,
    };
    assert_eq!(app.last(keyboard), Some("Beside".into()), "it keeps it");
    app.take();
    app.close("Beside");
    app.until("the first one has it again", |app| {
        app.saw(&Seen::KeyboardEnter("Menu".into()))
    });
    assert!(!app.saw(&Seen::PopupDone("Menu".into())), "it stays");
}

#[test]
fn a_menu_that_closes_itself_gives_the_keyboard_back() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 100, 100);
    session.tap(keys::A);
    app.until("the key arrives", |app| app.saw(&Seen::Key(keys::A, true)));
    let serial = app.notes.key;
    app.popup(
        "Menu",
        "One",
        menu((20, 10, 60, 20), (90, 120)),
        WHITE,
        Some(serial),
    );
    app.until("the menu has the keyboard", |app| {
        app.saw(&Seen::KeyboardEnter("Menu".into()))
    });
    app.take();
    app.close("Menu");
    app.until("the window has it back", |app| {
        app.saw(&Seen::KeyboardEnter("One".into()))
    });
    session.tap(keys::B);
    app.until("keys arrive again", |app| {
        app.saw(&Seen::Key(keys::B, true))
    });
}

#[test]
fn a_program_in_the_background_cannot_take_the_keyboard() {
    let session = Session::start("800x600");
    let mut front = session.app();
    let mut back = session.app();
    back.window("Back", (200, 200), GREEN);
    front.window("Front", (200, 200), RED);
    session.put("Back", 10, 10);
    session.put("Front", 400, 300);
    session.input(motion(450.0, 350.0));
    back.popup(
        "Trap",
        "Back",
        menu((0, 0, 10, 10), (90, 120)),
        WHITE,
        Some(1),
    );
    back.until("it is closed at once", |app| {
        app.saw(&Seen::PopupDone("Trap".into()))
    });
    front.take();
    session.tap(keys::A);
    front.until("the key goes where it belongs", |app| {
        app.saw(&Seen::Key(keys::A, true))
    });
}

#[test]
fn an_app_that_breaks_the_rules_goes_alone() {
    let session = Session::start("800x600");
    let mut good = session.app();
    good.window("Good", (200, 200), GREEN);
    let mut bad = session.app();
    bad.prepare_window("Bad", (200, 200), RED);
    // A picture before the first configure isn't allowed.
    let buffer = bad.buffer_from((1, 1), &[0; 4]);
    bad.surface("Bad").attach(Some(&buffer), 0, 0);
    bad.surface("Bad").commit();
    let error = bad.try_roundtrip().expect_err("it is cut off");
    assert!(!error.is_empty());
    session.until("it is gone", |notice| {
        matches!(notice, Notice::ClientLeft { .. })
    });
    good.roundtrip();
    good.paint("Good", BLUE);
}

#[test]
fn an_app_can_vanish_at_any_moment() {
    let session = Session::start("800x600");
    for round in 0..20 {
        let mut app = session.app();
        app.window("Gone", (200, 200), RED);
        session.put("Gone", 100, 100);
        session.inputs([motion(150.0, 150.0), press(0x110)]);
        app.until("the press arrives", |app| {
            app.saw(&Seen::Button(0x110, true))
        });
        let serial = app.notes.press;
        match round % 4 {
            0 => {}
            1 => app.popup(
                "Menu",
                "Gone",
                menu((0, 0, 9, 9), (50, 50)),
                BLUE,
                Some(serial),
            ),
            2 => app.drag("Gone", "text", Some(((20, 20), WHITE))),
            _ => {
                let seat = app.seat().clone();
                app.toplevel("Gone")._move(&seat, serial);
                app.roundtrip();
                session.input(motion(250.0, 190.0));
            }
        }
        drop(app);
        session.until("it is gone", |notice| {
            matches!(notice, Notice::ClientLeft { .. })
        });
        session.input(release(0x110));
    }
    let left = session.call(|state| state.windows.wm.windows().count());
    assert_eq!(left, 0);
    // All of it still works.
    let mut app = session.app();
    app.window("Last", (200, 200), RED);
    session.put("Last", 100, 100);
    session.input(motion(120.0, 120.0));
    app.until("the pointer arrives", |app| {
        app.count(|seen| matches!(seen, Seen::PointerEnter { .. })) > 0
    });
}

#[test]
fn the_shadow_of_an_app_is_cut_off_at_its_frame() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    // Around its content, it draws 30 pixels more.
    app.xdg_surface("One").set_window_geometry(30, 30, 240, 140);
    app.surface("One").commit();
    app.roundtrip();
    session.put("One", 100, 100);
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(102, 102), Some(RED));
    assert_eq!(picture.pixel(338, 238), Some(RED));
    for (x, y) in [(90, 170), (350, 170), (220, 250)] {
        assert_ne!(
            picture.pixel(x, y),
            Some(RED),
            "beside the frame at {x}, {y}"
        );
    }
}

#[test]
fn a_subsurface_moves_with_its_window() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    // Without this, everything that lies on a window counts as a part of its content.
    app.xdg_surface("One").set_window_geometry(0, 0, 300, 200);
    session.put("One", 100, 100);
    let badge = app.subsurface("Badge", "One", (-10, 20), (30, 30), BLUE);
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(95, 125), Some(BLUE), "outside of the window");
    badge.set_position(50, 50);
    app.surface("One").commit();
    app.roundtrip();
    session.put("One", 200, 200);
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(picture.pixel(255, 255), Some(BLUE));
    assert_eq!(picture.pixel(95, 125), Some(DESK));
}

#[test]
fn a_part_of_a_picture_and_a_single_pixel_can_be_stretched() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let viewport = app.viewport("One");
    viewport.set_destination(400, 250);
    app.surface("One").commit();
    app.single_pixel("One", GREEN);
    let (x, y, width, height) = session.place("One");
    assert_eq!((width, height), (400, 250));
    session.rest();
    let picture = session.picture("HEADLESS-1");
    assert_eq!(
        picture.pixel((x + 399) as u32, (y + 249) as u32),
        Some(GREEN)
    );
}

#[test]
fn apps_draw_for_the_scale_of_their_display() {
    let session = Session::with(&["800x600", "1500x900*1.5"], |_| {});
    let mut app = session.app();
    app.prepare_window("One", (200, 200), RED);
    app.watch_scale("One");
    app.show_window("One");
    let first = app
        .notes
        .seen
        .iter()
        .position(|seen| matches!(seen, Seen::Scale(..)))
        .expect("the scale");
    let configured = app
        .notes
        .seen
        .iter()
        .position(|seen| matches!(seen, Seen::Window { .. }))
        .expect("the size");
    assert!(
        first < configured,
        "or the first picture would be drawn twice"
    );
    session.put("One", 900, 100);
    app.until("the scale of the other display", |app| {
        app.saw(&Seen::Scale("One".into(), 1.5)) && app.saw(&Seen::BufferScale("One".into(), 2))
    });
    app.until("it has left the first one", |app| {
        app.saw(&Seen::Leave("One".into(), "HEADLESS-1".into()))
            && app.saw(&Seen::Enter("One".into(), "HEADLESS-2".into()))
    });
}

#[test]
fn an_app_hears_when_its_picture_was_shown() {
    let session = Session::start("800x600");
    let mut app = session.app();
    app.window("Film", (200, 200), RED);
    session.rest();
    app.watch_presentation("Film");
    app.paint("Film", GREEN);
    app.until("the picture was shown", |app| {
        app.count(|seen| matches!(seen, Seen::Presented(..))) == 1
    });
    let first = app.last(|seen| match seen {
        Seen::Presented(_, sequence) => Some(*sequence),
        _ => None,
    });
    app.watch_presentation("Film");
    app.paint("Film", BLUE);
    app.until("the next one, too", |app| {
        app.count(|seen| matches!(seen, Seen::Presented(..))) == 2
    });
    let second = app.last(|seen| match seen {
        Seen::Presented(_, sequence) => Some(*sequence),
        _ => None,
    });
    assert_eq!(second, first.map(|first| first + 1));
}

#[test]
fn apps_see_the_displays_as_they_are() {
    let session = Session::with(&["1440x900", "3000x2000*2/90"], |_| {});
    let mut app = session.app();
    let displays = app.outputs();
    assert_eq!(
        displays,
        [
            ("HEADLESS-1".to_owned(), 1, (0, 0), (1440, 900)),
            ("HEADLESS-2".to_owned(), 2, (1440, 0), (1000, 1500)),
        ]
    );
    assert!(app.surface_ids_are_unique());
}

impl app::App {
    /// Only makes sure that the client side is sane.
    fn surface_ids_are_unique(&mut self) -> bool {
        self.window("A", (10, 10), RED);
        self.window("B", (10, 10), RED);
        self.surface("A").id() != self.surface("B").id()
    }
}
