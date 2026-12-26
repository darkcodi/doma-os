//! The compositor goes away, and another one takes its place.

use std::os::fd::OwnedFd;

use doma_app_proxy::protocol::OWN_PROTOCOL;

use crate::stage::*;

/// The same offer from a compositor that counts differently.
const OTHERS: &[(u32, &str, u32)] = &[
    (31, "wl_seat", 9),
    (30, "wl_output", 4),
    (29, "xdg_wm_base", 6),
    (28, "wl_shm", 1),
    (27, "wl_data_device_manager", 3),
    (26, "wl_subcompositor", 1),
    (25, "wl_compositor", 6),
];

fn with(more: &[(u32, &'static str, u32)]) -> Vec<(u32, &'static str, u32)> {
    [GLOBALS, more].concat()
}

/// A window that is on screen, with a buffer that the compositor still has.
fn window_on_screen(app: &mut Side, compositor: &mut Side) -> (Window, u32) {
    let window = app.open_window();
    round(app, compositor);
    let (toplevel, xdg) = (
        compositor.only("xdg_toplevel"),
        compositor.only("xdg_surface"),
    );
    compositor.configure(toplevel, xdg, (640, 480), &[4], 50);
    round(app, compositor);
    app.say(window.xdg, "ack_configure", &[A::N(50)]);
    let (_, buffer) = app.make_buffer("the picture");
    app.show(window.surface, buffer);
    round(app, compositor);
    (window, buffer)
}

/// What the compositor hears before it has said anything about sizes. Nothing may follow until then.
fn rebuilt(compositor: &mut Side, last: &str) -> Vec<String> {
    let mut all = Vec::new();
    loop {
        let said = compositor
            .read()
            .unwrap_or_else(|| panic!("the proxy has left after {all:#?}"));
        all.push(said.text);
        if all.last().is_some_and(|text| text == last) {
            return all;
        }
    }
}

#[test]
fn a_window_comes_back_as_it_was() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let window = app.open_window();
    app.say(window.toplevel, "set_title", &[A::S("Draft")]);
    app.say(window.toplevel, "set_title", &[A::S("Notes")]);
    app.say(window.toplevel, "set_app_id", &[A::S("org.example.Notes")]);
    app.say(window.toplevel, "set_min_size", &[A::I(100), A::I(50)]);
    app.say(
        window.xdg,
        "set_window_geometry",
        &[A::I(5), A::I(5), A::I(630), A::I(470)],
    );
    let region = app.make("wl_region");
    app.say(COMPOSITOR, "create_region", &[A::New(region)]);
    app.say(region, "add", &[A::I(0), A::I(0), A::I(640), A::I(480)]);
    app.say(region, "subtract", &[A::I(0), A::I(0), A::I(5), A::I(5)]);
    app.say(window.surface, "set_input_region", &[A::N(region)]);
    app.say(region, "destroy", &[]);
    app.say(window.surface, "set_buffer_scale", &[A::I(2)]);
    round(&mut app, &mut compositor);
    compositor.configure(12, 11, (640, 480), &[4], 50);
    compositor.say(10, "enter", &[A::N(8)]);
    round(&mut app, &mut compositor);
    app.say(window.xdg, "ack_configure", &[A::N(50)]);
    let (pool, buffer) = app.make_buffer("the picture");
    let frame = app.make("wl_callback");
    app.say(window.surface, "frame", &[A::New(frame)]);
    app.show(window.surface, buffer);
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(OTHERS);
    assert_eq!(
        rebuilt(&mut compositor, "wl_surface#11.commit()"),
        [
            r#"wl_registry#2.bind(25, "wl_compositor", 6, new wl_compositor#4)"#,
            r#"wl_registry#2.bind(26, "wl_subcompositor", 1, new wl_subcompositor#5)"#,
            r#"wl_registry#2.bind(28, "wl_shm", 1, new wl_shm#6)"#,
            r#"wl_registry#2.bind(29, "xdg_wm_base", 6, new xdg_wm_base#7)"#,
            r#"wl_registry#2.bind(31, "wl_seat", 9, new wl_seat#8)"#,
            r#"wl_registry#2.bind(30, "wl_output", 4, new wl_output#9)"#,
            r#"wl_registry#2.bind(27, "wl_data_device_manager", 3, new wl_data_device_manager#10)"#,
            "wl_compositor#4.create_surface(new wl_surface#11)",
            "xdg_wm_base#7.get_xdg_surface(new xdg_surface#12, wl_surface#11)",
            "xdg_surface#12.get_toplevel(new xdg_toplevel#13)",
            r#"wl_registry#2.bind(28, "wl_shm", 1, new wl_shm#14)"#,
            "wl_shm#14.create_pool(new wl_shm_pool#15, file, 11)",
            "wl_shm_pool#15.create_buffer(new wl_buffer#16, 0, 4, 2, 16, 0)",
            r#"xdg_toplevel#13.set_title("Notes")"#,
            r#"xdg_toplevel#13.set_app_id("org.example.Notes")"#,
            "xdg_toplevel#13.set_min_size(100, 50)",
            // Without a picture: a window has to ask for its size first.
            "wl_surface#11.commit()",
        ]
    );
    // Nothing more comes before the answer. The app hears nothing of all this.
    let (requests, events) = round(&mut app, &mut compositor);
    assert!(requests.is_empty(), "{requests:#?}");
    assert!(events.is_empty(), "{events:#?}");

    compositor.configure(13, 12, (0, 0), &[], 3);
    let shown = compositor.heard();
    assert_eq!(
        shown,
        [
            "xdg_surface#12.ack_configure(3)",
            "xdg_surface#12.set_window_geometry(5, 5, 630, 470)",
            r#"wl_registry#2.bind(25, "wl_compositor", 6, new wl_compositor#3)"#,
            "wl_compositor#3.create_region(new wl_region#17)",
            "wl_region#17.add(0, 0, 640, 480)",
            "wl_region#17.subtract(0, 0, 5, 5)",
            "wl_surface#11.set_input_region(wl_region#17)",
            "wl_region#17.destroy()",
            "wl_surface#11.set_buffer_scale(2)",
            "wl_surface#11.attach(wl_buffer#16, 0, 0)",
            "wl_surface#11.damage_buffer(0, 0, 2147483647, 2147483647)",
            "wl_surface#11.frame(new wl_callback#18)",
            "wl_surface#11.commit()",
        ]
    );
    // "As you like" would give it the size it once started with, so the app hears the one it had.
    compositor.say(11, "enter", &[A::N(9)]);
    compositor.say(16, "release", &[]);
    compositor.answer(18);
    let (requests, events) = round(&mut app, &mut compositor);
    assert!(requests.is_empty(), "{requests:#?}");
    let serial = events[1]
        .trim_start_matches(&format!("xdg_surface#{}.configure(", window.xdg))
        .trim_end_matches(')');
    let serial: u32 = serial.parse().expect("a serial");
    assert!(serial > 50, "it can't be mixed up with an earlier one");
    assert_eq!(
        events,
        [
            format!("xdg_toplevel#{}.configure(630, 470, [])", window.toplevel),
            format!("xdg_surface#{}.configure({serial})", window.xdg),
            // It was on this display before, so there is no news in that.
            format!("wl_buffer#{buffer}.release()"),
            format!("wl_callback#{frame}.done(0)"),
            format!("wl_display#1.delete_id({frame})"),
        ]
    );

    // The app's own answer would be the second one, which is an error. Everything else goes on as usual.
    app.say(window.xdg, "ack_configure", &[A::N(serial)]);
    app.show(window.surface, buffer);
    app.say(pool, "resize", &[A::I(40)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(
        requests,
        [
            "wl_surface#11.attach(wl_buffer#16, 0, 0)",
            "wl_surface#11.damage_buffer(0, 0, 4, 2)",
            "wl_surface#11.commit()",
            "wl_shm_pool#15.resize(40)",
        ]
    );
    compositor.configure(13, 12, (800, 600), &[4], 9);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(
        events[0],
        format!("xdg_toplevel#{}.configure(800, 600, [4])", window.toplevel)
    );
    app.say(window.xdg, "ack_configure", &[A::N(serial + 6)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(requests, ["xdg_surface#12.ack_configure(9)"]);
}

#[test]
fn an_app_may_go_on_while_nobody_is_there() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (first, buffer) = window_on_screen(&mut app, &mut compositor);
    drop(compositor);
    let mut compositor = stage.accept();
    // This compositor takes its time. The app draws, opens a second window, closes it and opens a third.
    let (_, second) = app.make_buffer("another picture");
    app.show(first.surface, second);
    assert_eq!(
        app.read().expect("release").text,
        format!("wl_buffer#{buffer}.release()")
    );
    let gone = app.open_window();
    app.say(gone.toplevel, "destroy", &[]);
    app.say(gone.xdg, "destroy", &[]);
    app.say(gone.surface, "destroy", &[]);
    for id in [gone.toplevel, gone.xdg, gone.surface] {
        app.expect(&format!("wl_display#1.delete_id({id})"));
    }
    let third = app.open_window();
    app.say(third.toplevel, "set_title", &[A::S("Third")]);
    let callback = app.sync();

    compositor.announce(GLOBALS);
    let said = compositor.heard();
    let of_windows: Vec<&String> = said
        .iter()
        .filter(|text| !text.contains(".bind("))
        .collect();
    assert_eq!(
        of_windows,
        [
            "wl_compositor#4.create_surface(new wl_surface#11)",
            "xdg_wm_base#7.get_xdg_surface(new xdg_surface#12, wl_surface#11)",
            "xdg_surface#12.get_toplevel(new xdg_toplevel#13)",
            "wl_shm#14.create_pool(new wl_shm_pool#15, file, 11)",
            "wl_shm_pool#15.create_buffer(new wl_buffer#16, 0, 4, 2, 16, 0)",
            "wl_shm#14.create_pool(new wl_shm_pool#17, file, 15)",
            "wl_shm_pool#17.create_buffer(new wl_buffer#18, 0, 4, 2, 16, 0)",
            "wl_compositor#4.create_surface(new wl_surface#19)",
            "xdg_wm_base#7.get_xdg_surface(new xdg_surface#20, wl_surface#19)",
            "xdg_surface#20.get_toplevel(new xdg_toplevel#21)",
            r#"xdg_toplevel#21.set_title("Third")"#,
            "wl_surface#19.commit()",
            "wl_surface#11.commit()",
        ]
    );
    // Its question is answered once everything before it is done.
    assert!(app.until(callback).is_empty());
    compositor.configure(13, 12, (640, 480), &[4], 1);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(
        requests,
        [
            "xdg_surface#12.ack_configure(1)",
            "wl_surface#11.attach(wl_buffer#18, 0, 0)",
            "wl_surface#11.damage_buffer(0, 0, 2147483647, 2147483647)",
            "wl_surface#11.commit()",
        ]
    );
}

#[test]
fn an_app_can_start_while_nobody_is_there() {
    let stage = Stage::new();
    let mut app = stage.app();
    let registry = app.make("wl_registry");
    app.say(1, "get_registry", &[A::New(registry)]);
    let callback = app.sync();
    let mut compositor = stage.compositor(GLOBALS);
    assert!(compositor.heard().is_empty());
    assert_eq!(app.until(callback).len(), GLOBALS.len() + 1);
}

/// The next compositor is older or newer: going back in History must work as well as an update.
#[test]
fn another_offer_of_globals() {
    let stage = Stage::new();
    let (mut app, mut compositor) =
        stage.pair(&with(&[(8, "wp_viewporter", 1), (9, "wl_output", 4)]));
    let (window, buffer) = window_on_screen(&mut app, &mut compositor);
    let viewport = app.make("wp_viewport");
    let viewporter = 11;
    app.say(
        viewporter,
        "get_viewport",
        &[A::New(viewport), A::N(window.surface)],
    );
    app.say(viewport, "set_destination", &[A::I(320), A::I(240)]);
    app.say(window.surface, "commit", &[]);
    let (surface, displays) = (compositor.only("wl_surface"), [8, 11]);
    for (display, name) in displays.into_iter().zip(["DP-1", "HDMI-A-1"]) {
        compositor.say(surface, "enter", &[A::N(display)]);
        compositor.say(display, "name", &[A::S(name)]);
    }
    round(&mut app, &mut compositor);

    // An older one without viewports, with one display less, and with something the app has never seen.
    drop(compositor);
    let mut compositor = stage.accept();
    compositor.announce(&[
        (1, "wl_compositor", 3),
        (2, "wl_shm", 1),
        (3, "xdg_wm_base", 2),
        (4, "wl_output", 4),
        (5, "wl_subcompositor", 1),
        (6, "wl_seat", 5),
        (7, "wl_data_device_manager", 3),
        (8, "wp_presentation", 1),
    ]);
    // Which display is it? The proxy asks.
    let named = compositor.read().expect("bind").text;
    assert_eq!(
        named,
        r#"wl_registry#2.bind(4, "wl_output", 4, new wl_output#4)"#
    );
    compositor.say(4, "name", &[A::S("HDMI-A-1")]);
    assert!(compositor.heard().is_empty());
    let said = rebuilt(&mut compositor, "wl_surface#12.commit()");
    assert_eq!(
        said[..9],
        [
            "wl_output#4.release()",
            r#"wl_registry#2.bind(1, "wl_compositor", 3, new wl_compositor#3)"#,
            r#"wl_registry#2.bind(5, "wl_subcompositor", 1, new wl_subcompositor#6)"#,
            r#"wl_registry#2.bind(2, "wl_shm", 1, new wl_shm#7)"#,
            r#"wl_registry#2.bind(3, "xdg_wm_base", 2, new xdg_wm_base#8)"#,
            r#"wl_registry#2.bind(6, "wl_seat", 5, new wl_seat#9)"#,
            r#"wl_registry#2.bind(7, "wl_data_device_manager", 3, new wl_data_device_manager#10)"#,
            r#"wl_registry#2.bind(4, "wl_output", 4, new wl_output#11)"#,
            "wl_compositor#3.create_surface(new wl_surface#12)",
        ]
    );
    assert!(
        said.iter().all(|text| !text.contains("viewport")),
        "{said:#?}"
    );
    let events = round(&mut app, &mut compositor).1;
    assert_eq!(
        events,
        [
            "wl_registry#2.global_remove(9)".to_owned(),
            "wl_registry#2.global_remove(7)".to_owned(),
            format!("wl_surface#{}.leave(wl_output#9)", window.surface),
            r#"wl_registry#2.global(11, "wp_presentation", 1)"#.to_owned(),
        ]
    );

    let (toplevel, xdg) = (
        compositor.only("xdg_toplevel"),
        compositor.only("xdg_surface"),
    );
    compositor.configure(toplevel, xdg, (640, 480), &[4], 1);
    let shown = compositor.heard();
    assert_eq!(
        shown[2], "wl_surface#12.damage(0, 0, 2147483647, 2147483647)",
        "{shown:#?}"
    );
    // Requests this compositor doesn't have are left out or put another way.
    round(&mut app, &mut compositor);
    app.show(window.surface, buffer);
    app.say(viewport, "set_destination", &[A::I(300), A::I(200)]);
    app.say(viewport, "destroy", &[]);
    let (requests, events) = round(&mut app, &mut compositor);
    assert_eq!(requests.len(), 3, "{requests:#?}");
    assert_eq!(
        requests[1],
        "wl_surface#12.damage(0, 0, 2147483647, 2147483647)"
    );
    assert_eq!(events, [format!("wl_display#1.delete_id({viewport})")]);
}

#[test]
fn a_menu_closes_and_its_window_stays() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (window, _) = window_on_screen(&mut app, &mut compositor);
    let positioner = app.make("xdg_positioner");
    app.say(WM_BASE, "create_positioner", &[A::New(positioner)]);
    app.say(positioner, "set_size", &[A::I(100), A::I(200)]);
    app.say(
        positioner,
        "set_anchor_rect",
        &[A::I(0), A::I(0), A::I(1), A::I(1)],
    );
    let mut menus = Vec::new();
    let mut parent = window.xdg;
    for _ in 0..2 {
        let surface = app.make("wl_surface");
        app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
        let xdg = app.make("xdg_surface");
        app.say(WM_BASE, "get_xdg_surface", &[A::New(xdg), A::N(surface)]);
        let popup = app.make("xdg_popup");
        app.say(
            xdg,
            "get_popup",
            &[A::New(popup), A::N(parent), A::N(positioner)],
        );
        app.say(popup, "grab", &[A::N(SEAT), A::N(50)]);
        let (_, buffer) = app.make_buffer("a menu");
        let frame = app.make("wl_callback");
        app.say(surface, "frame", &[A::New(frame)]);
        app.show(surface, buffer);
        parent = xdg;
        menus.push((surface, xdg, popup, buffer, frame));
    }
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(OTHERS);
    let said = rebuilt(&mut compositor, "wl_surface#11.commit()");
    assert!(said.iter().all(|text| !text.contains("popup")), "{said:#?}");
    assert_eq!(
        said.iter()
            .filter(|text| text.contains("get_xdg_surface"))
            .count(),
        1
    );
    let events = round(&mut app, &mut compositor).1;
    // The last one that was opened closes first. Nothing keeps the app waiting.
    for (index, (_, _, popup, buffer, frame)) in menus.iter().rev().enumerate() {
        assert_eq!(events[index * 3], format!("xdg_popup#{popup}.popup_done()"));
        assert!(events[index * 3 + 1].starts_with(&format!("wl_callback#{frame}.done(")));
        assert_eq!(
            events[index * 3 + 2],
            format!("wl_display#1.delete_id({frame})")
        );
        assert!(events.contains(&format!("wl_buffer#{buffer}.release()")));
    }
    assert_eq!(events.len(), 8, "{events:#?}");

    // The app clears up. It has no reason to know that the compositor never heard of these menus.
    for (surface, xdg, popup, _, _) in menus.iter().rev() {
        app.say(*popup, "destroy", &[]);
        app.say(*xdg, "destroy", &[]);
        app.say(*surface, "destroy", &[]);
    }
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(
        requests,
        ["wl_surface#21.destroy()", "wl_surface#18.destroy()"]
    );

    // A new one opens as always.
    let surface = app.make("wl_surface");
    app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
    let xdg = app.make("xdg_surface");
    app.say(WM_BASE, "get_xdg_surface", &[A::New(xdg), A::N(surface)]);
    let popup = app.make("xdg_popup");
    app.say(
        xdg,
        "get_popup",
        &[A::New(popup), A::N(window.xdg), A::N(positioner)],
    );
    let (requests, events) = round(&mut app, &mut compositor);
    assert_eq!(requests.len(), 3);
    assert!(events.is_empty(), "{events:#?}");
}

#[test]
fn input_ends_and_starts_again() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (window, _) = window_on_screen(&mut app, &mut compositor);
    compositor.say(7, "capabilities", &[A::N(7)]);
    round(&mut app, &mut compositor);
    let (pointer, keyboard, touch) = (
        app.make("wl_pointer"),
        app.make("wl_keyboard"),
        app.make("wl_touch"),
    );
    app.say(SEAT, "get_pointer", &[A::New(pointer)]);
    app.say(SEAT, "get_keyboard", &[A::New(keyboard)]);
    app.say(SEAT, "get_touch", &[A::New(touch)]);
    round(&mut app, &mut compositor);
    let ids = ["wl_pointer", "wl_keyboard", "wl_touch"].map(|interface| compositor.only(interface));
    compositor.say(ids[0], "enter", &[A::N(60), A::N(10), A::I(0), A::I(0)]);
    compositor.say(ids[1], "enter", &[A::N(61), A::N(10), A::Bytes(&[])]);
    compositor.say(
        ids[2],
        "down",
        &[A::N(62), A::N(1), A::N(10), A::I(0), A::I(0), A::I(0)],
    );
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(OTHERS);
    let said = rebuilt(&mut compositor, "wl_surface#11.commit()");
    // The new compositor hasn't found any devices yet, and asking for them would be an error.
    assert!(
        said.iter().all(|text| !text.contains("wl_seat#8.")),
        "{said:#?}"
    );
    let events = round(&mut app, &mut compositor).1;
    let surface = window.surface;
    assert_eq!(
        events,
        [
            format!("wl_pointer#{pointer}.leave(62, wl_surface#{surface})"),
            format!("wl_pointer#{pointer}.frame()"),
            format!("wl_keyboard#{keyboard}.leave(62, wl_surface#{surface})"),
            format!("wl_touch#{touch}.cancel()"),
        ]
    );
    compositor.say(8, "capabilities", &[A::N(1)]);
    assert_eq!(
        compositor.read().expect("a request").text,
        "wl_seat#8.get_pointer(new wl_pointer#3)"
    );
    compositor.say(8, "capabilities", &[A::N(7)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(
        requests,
        [
            "wl_seat#8.get_keyboard(new wl_keyboard#17)",
            "wl_seat#8.get_touch(new wl_touch#18)"
        ]
    );

    // The app still answers to the old compositor. Its numbers mean something else now, or nothing.
    app.say(
        pointer,
        "set_cursor",
        &[A::N(60), A::N(0), A::I(0), A::I(0)],
    );
    app.say(window.toplevel, "move", &[A::N(SEAT), A::N(60)]);
    app.say(window.xdg, "ack_configure", &[A::N(50)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert!(requests.is_empty(), "{requests:#?}");
    compositor.say(3, "enter", &[A::N(4), A::N(11), A::I(0), A::I(0)]);
    let (_, events) = round(&mut app, &mut compositor);
    let serial: u32 = events[0]
        .split(['(', ','])
        .nth(1)
        .expect("a serial")
        .parse()
        .expect("a serial");
    assert!(serial > 62);
    app.say(
        pointer,
        "set_cursor",
        &[A::N(serial), A::N(0), A::I(0), A::I(0)],
    );
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(requests, ["wl_pointer#3.set_cursor(4, none, 0, 0)"]);
}

/// Chrome gives its pointer back and goes on choosing what it looks like.
#[test]
fn the_shape_of_the_pointer_comes_back_without_the_pointer() {
    let stage = Stage::new();
    let more = [(8, "wp_cursor_shape_manager_v1", 1)];
    let (mut app, mut compositor) = stage.pair(&with(&more));
    compositor.say(7, "capabilities", &[A::N(1)]);
    round(&mut app, &mut compositor);
    let (pointer, shape) = (
        app.make("wl_pointer"),
        app.make("wp_cursor_shape_device_v1"),
    );
    app.say(SEAT, "get_pointer", &[A::New(pointer)]);
    app.say(11, "get_pointer", &[A::New(shape), A::N(pointer)]);
    app.say(pointer, "release", &[]);
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(&with(&more));
    let said = compositor.heard();
    assert!(said.iter().all(|text| text.contains(".bind(")), "{said:#?}");
    compositor.say(8, "capabilities", &[A::N(1)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(
        requests,
        [
            "wl_seat#8.get_pointer(new wl_pointer#12)",
            "wp_cursor_shape_manager_v1#11.get_pointer(new wp_cursor_shape_device_v1#3, wl_pointer#12)",
            "wl_pointer#12.release()",
        ]
    );
    app.say(shape, "set_shape", &[A::N(0), A::N(4)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(requests, ["wp_cursor_shape_device_v1#3.set_shape(0, 4)"]);
}

/// The buffer a window shows may be gone, or the app may be drawing into it. Its picture has to appear all the same.
#[test]
fn pictures_come_back_without_their_buffers() {
    let stage = Stage::new();
    let more = [
        (8, "zwp_linux_dmabuf_v1", 4),
        (9, "wp_single_pixel_buffer_manager_v1", 1),
    ];
    let (mut app, mut compositor) = stage.pair(&with(&more));
    let (dmabuf, pixels) = (11, 12);
    let surfaces: Vec<u32> = (0..4)
        .map(|_| {
            let surface = app.make("wl_surface");
            app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
            surface
        })
        .collect();
    // Two in one pool that has grown, one of them destroyed and one given back.
    let (pool, destroyed) = app.make_buffer("shared memory");
    app.say(pool, "resize", &[A::I(64)]);
    let returned = app.make("wl_buffer");
    app.say(
        pool,
        "create_buffer",
        &[
            A::New(returned),
            A::I(32),
            A::I(4),
            A::I(2),
            A::I(16),
            A::N(0),
        ],
    );
    app.say(pool, "destroy", &[]);
    app.show(surfaces[0], destroyed);
    app.show(surfaces[1], returned);
    app.say(destroyed, "destroy", &[]);
    // One on the graphics card, with two planes.
    let params = app.make("zwp_linux_buffer_params_v1");
    app.say(dmabuf, "create_params", &[A::New(params)]);
    for plane in 0..2 {
        let file: OwnedFd = file(&format!("plane {plane}"));
        app.say(
            params,
            "add",
            &[
                A::Fd(file),
                A::N(plane),
                A::N(plane * 100),
                A::N(16),
                A::N(7),
                A::N(8),
            ],
        );
    }
    let on_card = app.make("wl_buffer");
    app.say(
        params,
        "create_immed",
        &[A::New(on_card), A::I(4), A::I(2), A::N(875713112), A::N(0)],
    );
    app.say(params, "destroy", &[]);
    app.show(surfaces[2], on_card);
    app.say(on_card, "destroy", &[]);
    // One of a single color.
    let pixel = app.make("wl_buffer");
    app.say(
        pixels,
        "create_u32_rgba_buffer",
        &[A::New(pixel), A::N(1), A::N(2), A::N(3), A::N(4)],
    );
    app.show(surfaces[3], pixel);
    app.say(pixel, "destroy", &[]);
    let (requests, _) = round(&mut app, &mut compositor);
    let made = |text: &&String| text.contains("create_buffer(new wl_buffer#");
    let second = requests
        .iter()
        .filter(made)
        .nth(1)
        .expect("the second buffer");
    let second = second
        .split(['#', ','])
        .nth(2)
        .expect("a number")
        .parse()
        .expect("a number");
    compositor.say(second, "release", &[]);
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(&with(&more));
    let (said, files) = compositor.heard_with_files();
    let of_pictures: Vec<&str> = said
        .iter()
        .map(String::as_str)
        .skip_while(|text| !text.contains("create_surface"))
        .skip(4)
        .collect();
    assert_eq!(
        of_pictures,
        [
            // The buffer that the app still has, for the app to use again.
            r#"wl_registry#2.bind(3, "wl_shm", 1, new wl_shm#17)"#,
            "wl_shm#17.create_pool(new wl_shm_pool#18, file, 64)",
            "wl_shm_pool#18.create_buffer(new wl_buffer#19, 32, 4, 2, 16, 0)",
            r#"wl_registry#2.bind(9, "wp_single_pixel_buffer_manager_v1", 1, new wp_single_pixel_buffer_manager_v1#20)"#,
            "wp_single_pixel_buffer_manager_v1#20.create_u32_rgba_buffer(new wl_buffer#21, 1, 2, 3, 4)",
            "wl_surface#16.attach(wl_buffer#21, 0, 0)",
            "wl_surface#16.damage_buffer(0, 0, 2147483647, 2147483647)",
            "wl_surface#16.commit()",
            r#"wl_registry#2.bind(8, "zwp_linux_dmabuf_v1", 4, new zwp_linux_dmabuf_v1#22)"#,
            "zwp_linux_dmabuf_v1#22.create_params(new zwp_linux_buffer_params_v1#23)",
            "zwp_linux_buffer_params_v1#23.add(file, 0, 0, 16, 7, 8)",
            "zwp_linux_buffer_params_v1#23.add(file, 1, 100, 16, 7, 8)",
            "zwp_linux_buffer_params_v1#23.create_immed(new wl_buffer#24, 4, 2, 875713112, 0)",
            "zwp_linux_buffer_params_v1#23.destroy()",
            "wl_surface#15.attach(wl_buffer#24, 0, 0)",
            "wl_surface#15.damage_buffer(0, 0, 2147483647, 2147483647)",
            "wl_surface#15.commit()",
            // Another one for the same memory, because the app may be drawing into its own.
            "wl_shm_pool#18.create_buffer(new wl_buffer#25, 32, 4, 2, 16, 0)",
            "wl_surface#14.attach(wl_buffer#25, 0, 0)",
            "wl_surface#14.damage_buffer(0, 0, 2147483647, 2147483647)",
            "wl_surface#14.commit()",
            "wl_shm_pool#18.create_buffer(new wl_buffer#26, 0, 4, 2, 16, 0)",
            "wl_surface#13.attach(wl_buffer#26, 0, 0)",
            "wl_surface#13.damage_buffer(0, 0, 2147483647, 2147483647)",
            "wl_surface#13.commit()",
            "wl_shm_pool#18.destroy()",
        ]
    );
    assert_eq!(
        files.iter().map(content).collect::<Vec<_>>(),
        ["shared memory", "plane 0", "plane 1"]
    );
    // The app never hears of the proxy's own buffers.
    for buffer in [21, 24, 25, 26] {
        compositor.say(buffer, "release", &[]);
    }
    let (requests, events) = round(&mut app, &mut compositor);
    assert_eq!(
        requests,
        [21, 24, 25, 26].map(|buffer| format!("wl_buffer#{buffer}.destroy()"))
    );
    assert!(events.is_empty(), "{events:#?}");
}

#[test]
fn parts_of_a_window_keep_their_place_and_order() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (window, buffer) = window_on_screen(&mut app, &mut compositor);
    let mut parts = Vec::new();
    for index in 0..3 {
        let surface = app.make("wl_surface");
        app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
        let part = app.make("wl_subsurface");
        app.say(
            SUBCOMPOSITOR,
            "get_subsurface",
            &[A::New(part), A::N(surface), A::N(window.surface)],
        );
        app.say(part, "set_desync", &[]);
        app.say(part, "set_position", &[A::I(index), A::I(10)]);
        let (_, picture) = app.make_buffer("a part");
        app.show(surface, picture);
        parts.push((surface, part));
    }
    // The last one goes below the window, and the first one to the top.
    app.say(parts[2].1, "place_below", &[A::N(window.surface)]);
    app.say(parts[0].1, "place_above", &[A::N(parts[1].0)]);
    app.show(window.surface, buffer);
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(OTHERS);
    let said = rebuilt(&mut compositor, "wl_surface#11.commit()");
    let at = |text: &str| {
        said.iter()
            .position(|said| said == text)
            .unwrap_or_else(|| panic!("{text} in {said:#?}"))
    };
    assert!(at("wl_subsurface#18.set_desync()") < at("wl_surface#17.commit()"));
    for surface in [17, 21, 25] {
        assert!(
            at(&format!("wl_surface#{surface}.commit()")) < said.len() - 1,
            "parts are ready before their window"
        );
    }
    compositor.configure(13, 12, (640, 480), &[4], 1);
    let shown = compositor.heard();
    assert_eq!(
        shown[1..],
        [
            "wl_subsurface#18.set_position(0, 10)",
            "wl_subsurface#22.set_position(1, 10)",
            "wl_subsurface#26.set_position(2, 10)",
            "wl_subsurface#22.place_above(wl_surface#11)",
            "wl_subsurface#18.place_above(wl_surface#21)",
            "wl_subsurface#26.place_below(wl_surface#11)",
            "wl_surface#11.attach(wl_buffer#16, 0, 0)",
            "wl_surface#11.damage_buffer(0, 0, 2147483647, 2147483647)",
            "wl_surface#11.commit()",
        ]
    );
}

#[test]
fn states_of_a_window_come_back() {
    let stage = Stage::new();
    let more = [
        (8, "zxdg_decoration_manager_v1", 1),
        (9, "xdg_toplevel_icon_manager_v1", 1),
    ];
    let (mut app, mut compositor) = stage.pair(&with(&more));
    let (decorations, icons) = (11, 12);
    let (window, _) = window_on_screen(&mut app, &mut compositor);
    let decoration = app.make("zxdg_toplevel_decoration_v1");
    app.say(
        decorations,
        "get_toplevel_decoration",
        &[A::New(decoration), A::N(window.toplevel)],
    );
    app.say(decoration, "set_mode", &[A::N(2)]);
    let icon = app.make("xdg_toplevel_icon_v1");
    app.say(icons, "create_icon", &[A::New(icon)]);
    app.say(icon, "set_name", &[A::S("notes")]);
    let (pool, picture) = app.make_buffer("an icon");
    app.say(icon, "add_buffer", &[A::N(picture), A::I(2)]);
    app.say(icons, "set_icon", &[A::N(window.toplevel), A::N(icon)]);
    for gone in [icon, picture, pool] {
        app.say(gone, "destroy", &[]);
    }
    app.say(window.toplevel, "set_fullscreen", &[A::N(OUTPUT)]);
    app.say(window.toplevel, "set_maximized", &[]);
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(&with(&more));
    let said = rebuilt(&mut compositor, "wl_surface#13.commit()");
    let start = said
        .iter()
        .position(|text| text.ends_with("set_maximized()"))
        .expect("maximized");
    assert_eq!(
        said[start..],
        [
            "xdg_toplevel#15.set_maximized()",
            "xdg_toplevel#15.set_fullscreen(wl_output#9)",
            "xdg_toplevel_icon_manager_v1#12.create_icon(new xdg_toplevel_icon_v1#20)",
            r#"xdg_toplevel_icon_v1#20.set_name("notes")"#,
            "wl_shm#16.create_pool(new wl_shm_pool#21, file, 7)",
            "wl_shm_pool#21.create_buffer(new wl_buffer#22, 0, 4, 2, 16, 0)",
            "xdg_toplevel_icon_v1#20.add_buffer(wl_buffer#22, 2)",
            "xdg_toplevel_icon_manager_v1#12.set_icon(xdg_toplevel#15, xdg_toplevel_icon_v1#20)",
            "xdg_toplevel_icon_v1#20.destroy()",
            "wl_buffer#22.destroy()",
            "zxdg_toplevel_decoration_v1#19.set_mode(2)",
            "wl_surface#13.commit()",
        ]
    );

    // The compositor takes the window out of fullscreen. The next one doesn't put it back.
    compositor.configure(15, 14, (300, 200), &[], 1);
    round(&mut app, &mut compositor);
    drop(compositor);
    let mut compositor = stage.compositor(&with(&more));
    let said = rebuilt(&mut compositor, "wl_surface#13.commit()");
    assert!(
        said.iter()
            .all(|text| !text.contains("set_fullscreen") && !text.contains("set_maximized")),
        "{said:#?}"
    );
}

fn copy(app: &mut Side, compositor: &mut Side) -> (u32, u32) {
    let source = app.make("wl_data_source");
    app.say(DATA_DEVICE_MANAGER, "create_data_source", &[A::New(source)]);
    app.say(source, "offer", &[A::S("text/plain")]);
    app.say(source, "offer", &[A::S("text/html")]);
    let device = app.make("wl_data_device");
    app.say(
        DATA_DEVICE_MANAGER,
        "get_data_device",
        &[A::New(device), A::N(SEAT)],
    );
    compositor.say(compositor.only("wl_seat"), "capabilities", &[A::N(2)]);
    round(app, compositor);
    let keyboard = app.make("wl_keyboard");
    app.say(SEAT, "get_keyboard", &[A::New(keyboard)]);
    round(app, compositor);
    let (keyboard, surface) = (
        compositor.only("wl_keyboard"),
        compositor.only("wl_surface"),
    );
    compositor.say(keyboard, "enter", &[A::N(70), A::N(surface), A::Bytes(&[])]);
    round(app, compositor);
    app.say(device, "set_selection", &[A::N(source), A::N(70)]);
    let (requests, _) = round(app, compositor);
    assert_eq!(requests.len(), 1);
    (source, device)
}

/// The keyboard comes to the app on the new compositor.
fn focus(app: &mut Side, compositor: &mut Side) -> Vec<String> {
    compositor.say(compositor.only("wl_seat"), "capabilities", &[A::N(2)]);
    round(app, compositor);
    let (keyboard, surface) = (
        compositor.only("wl_keyboard"),
        compositor.only("wl_surface"),
    );
    compositor.say(keyboard, "enter", &[A::N(5), A::N(surface), A::Bytes(&[])]);
    // The proxy asks whether there is anything newer.
    let mut said = compositor.heard();
    said.extend(round(app, compositor).0);
    said
}

#[test]
fn the_clipboard_comes_back_to_its_owner() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    window_on_screen(&mut app, &mut compositor);
    let (source, device) = copy(&mut app, &mut compositor);
    let offer = compositor.make("wl_data_offer");
    let there = compositor.only("wl_data_device");
    compositor.say(there, "data_offer", &[A::New(offer)]);
    compositor.say(there, "selection", &[A::N(offer)]);
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(OTHERS);
    let said = rebuilt(&mut compositor, "wl_surface#11.commit()");
    let source_there = compositor.only("wl_data_source");
    for kind in ["text/plain", "text/html"] {
        assert!(
            said.contains(&format!(r#"wl_data_source#{source_there}.offer("{kind}")"#)),
            "{said:#?}"
        );
    }
    let events = round(&mut app, &mut compositor).1;
    // What it could paste belonged to the old compositor.
    assert!(
        events.contains(&format!("wl_data_device#{device}.selection(none)")),
        "{events:#?}"
    );
    let said = focus(&mut app, &mut compositor);
    let there = compositor.only("wl_data_device");
    assert_eq!(
        said,
        [format!(
            "wl_data_device#{there}.set_selection(wl_data_source#{source_there}, 5)"
        )]
    );

    // The app can ask an offer from before for anything, and gets an empty answer.
    app.say(offer, "receive", &[A::S("text/plain"), A::Fd(file(""))]);
    app.say(offer, "destroy", &[]);
    let (requests, events) = round(&mut app, &mut compositor);
    assert!(
        requests.is_empty() && events.is_empty(),
        "{requests:#?} {events:#?}"
    );

    // Another app pastes from this one.
    compositor.say(
        source_there,
        "send",
        &[A::S("text/plain"), A::Fd(file("a pipe"))],
    );
    let callback = app.sync();
    compositor.heard();
    let send = app.read().expect("send");
    assert_eq!(
        send.text,
        format!(r#"wl_data_source#{source}.send("text/plain", file)"#)
    );
    assert_eq!(content(&send.fds[0]), "a pipe");
    app.until(callback);
}

#[test]
fn something_newer_on_the_clipboard_stays() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    window_on_screen(&mut app, &mut compositor);
    let (source, _) = copy(&mut app, &mut compositor);
    drop(compositor);
    let mut compositor = stage.compositor(OTHERS);
    rebuilt(&mut compositor, "wl_surface#11.commit()");
    compositor.say(8, "capabilities", &[A::N(2)]);
    round(&mut app, &mut compositor);
    let (keyboard, device) = (
        compositor.only("wl_keyboard"),
        compositor.only("wl_data_device"),
    );
    // Compositors differ in what they say first.
    compositor.say(keyboard, "enter", &[A::N(5), A::N(11), A::Bytes(&[])]);
    let offer = compositor.make("wl_data_offer");
    compositor.say(device, "data_offer", &[A::New(offer)]);
    compositor.say(device, "selection", &[A::N(offer)]);
    assert!(compositor.heard().is_empty());
    let (requests, events) = round(&mut app, &mut compositor);
    assert!(requests.is_empty(), "{requests:#?}");
    assert_eq!(
        events.last(),
        Some(&format!("wl_data_source#{source}.cancelled()"))
    );
}

#[test]
fn a_clipboard_tool_keeps_what_it_holds() {
    let stage = Stage::new();
    let more = [(8, "ext_data_control_manager_v1", 1)];
    let (mut app, mut compositor) = stage.pair(&with(&more));
    let manager = 11;
    let sources: Vec<u32> = (0..2)
        .map(|_| {
            let source = app.make("ext_data_control_source_v1");
            app.say(manager, "create_data_source", &[A::New(source)]);
            app.say(source, "offer", &[A::S("text/plain")]);
            source
        })
        .collect();
    let device = app.make("ext_data_control_device_v1");
    app.say(manager, "get_data_device", &[A::New(device), A::N(SEAT)]);
    app.say(device, "set_selection", &[A::N(sources[0])]);
    app.say(device, "set_primary_selection", &[A::N(sources[1])]);
    round(&mut app, &mut compositor);
    // Somebody else has selected something since.
    compositor.say(12, "cancelled", &[]);
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(&with(&more));
    let said = compositor.heard();
    let set: Vec<&String> = said.iter().filter(|text| text.contains("set_")).collect();
    assert_eq!(
        set,
        ["ext_data_control_device_v1#14.set_selection(ext_data_control_source_v1#12)"]
    );
}

#[test]
fn a_drag_ends_with_the_compositor() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (window, _) = window_on_screen(&mut app, &mut compositor);
    let (source, device) = copy(&mut app, &mut compositor);
    let dragged = app.make("wl_data_source");
    app.say(
        DATA_DEVICE_MANAGER,
        "create_data_source",
        &[A::New(dragged)],
    );
    app.say(
        device,
        "start_drag",
        &[A::N(dragged), A::N(window.surface), A::N(0), A::N(70)],
    );
    round(&mut app, &mut compositor);
    let there = compositor.only("wl_data_device");
    compositor.say(
        there,
        "enter",
        &[A::N(71), A::N(10), A::I(0), A::I(0), A::N(0)],
    );
    round(&mut app, &mut compositor);
    drop(compositor);
    let mut compositor = stage.compositor(OTHERS);
    let said = rebuilt(&mut compositor, "wl_surface#11.commit()");
    assert_eq!(
        said.iter()
            .filter(|text| text.contains("create_data_source"))
            .count(),
        1,
        "{said:#?}"
    );
    let events = round(&mut app, &mut compositor).1;
    assert!(
        events.contains(&format!("wl_data_device#{device}.leave()")),
        "{events:#?}"
    );
    assert!(
        events.contains(&format!("wl_data_source#{dragged}.cancelled()")),
        "{events:#?}"
    );
    assert!(
        !events.contains(&format!("wl_data_source#{source}.cancelled()")),
        "{events:#?}"
    );
}

#[test]
fn what_can_not_come_back_is_said_to_be_over() {
    let stage = Stage::new();
    let more = [
        (8, "wp_presentation", 1),
        (9, "zwp_pointer_constraints_v1", 1),
        (10, "ext_idle_notifier_v1", 2),
        (11, "xdg_activation_v1", 1),
        (12, "zwp_text_input_manager_v3", 1),
        (13, "zxdg_importer_v2", 1),
    ];
    let (mut app, mut compositor) = stage.pair(&with(&more));
    let (presentation, constraints, idle, activation, texts, importer) = (11, 12, 13, 14, 15, 16);
    let surface = app.make("wl_surface");
    app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
    compositor.say(7, "capabilities", &[A::N(1)]);
    round(&mut app, &mut compositor);
    let pointer = app.make("wl_pointer");
    app.say(SEAT, "get_pointer", &[A::New(pointer)]);
    let feedback = app.make("wp_presentation_feedback");
    app.say(presentation, "feedback", &[A::N(surface), A::New(feedback)]);
    let lock = app.make("zwp_locked_pointer_v1");
    let args = [A::New(lock), A::N(surface), A::N(pointer), A::N(0), A::N(2)];
    app.say(constraints, "lock_pointer", &args);
    let notification = app.make("ext_idle_notification_v1");
    app.say(
        idle,
        "get_idle_notification",
        &[A::New(notification), A::N(1000), A::N(SEAT)],
    );
    let token = app.make("xdg_activation_token_v1");
    app.say(activation, "get_activation_token", &[A::New(token)]);
    app.say(token, "commit", &[]);
    let input = app.make("zwp_text_input_v3");
    app.say(texts, "get_text_input", &[A::New(input), A::N(SEAT)]);
    app.say(input, "enable", &[]);
    app.say(input, "commit", &[]);
    app.say(input, "commit", &[]);
    let imported = app.make("zxdg_imported_v2");
    app.say(
        importer,
        "import_toplevel",
        &[A::New(imported), A::S("handle")],
    );
    round(&mut app, &mut compositor);
    let id = |compositor: &Side, name: &str| compositor.only(name);
    compositor.say(id(&compositor, "zwp_locked_pointer_v1"), "locked", &[]);
    compositor.say(id(&compositor, "ext_idle_notification_v1"), "idled", &[]);
    let there = id(&compositor, "wl_surface");
    compositor.say(
        id(&compositor, "zwp_text_input_v3"),
        "enter",
        &[A::N(there)],
    );
    compositor.say(id(&compositor, "zwp_text_input_v3"), "done", &[A::N(2)]);
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(&with(&more));
    let said = compositor.heard();
    let events = round(&mut app, &mut compositor).1;
    assert_eq!(
        events,
        [
            format!("wp_presentation_feedback#{feedback}.discarded()"),
            format!("wl_display#1.delete_id({feedback})"),
            format!("zwp_locked_pointer_v1#{lock}.unlocked()"),
            format!("ext_idle_notification_v1#{notification}.resumed()"),
            format!("zwp_text_input_v3#{input}.leave(wl_surface#{surface})"),
            format!("zxdg_imported_v2#{imported}.destroyed()"),
        ]
    );
    // The token is asked for once more, so that the app gets its answer.
    assert!(said.iter().any(|text| text.starts_with("xdg_activation_token_v1#") && text.ends_with(".commit()")));

    // The pointer comes, and with it the lock. The counter of text input goes on where it was for the app.
    let seat = id(&compositor, "wl_seat");
    compositor.say(seat, "capabilities", &[A::N(1)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(requests.len(), 2, "{requests:#?}");
    assert!(
        requests[1].contains(".lock_pointer(new zwp_locked_pointer_v1#"),
        "{requests:#?}"
    );
    app.say(input, "commit", &[]);
    round(&mut app, &mut compositor);
    compositor.say(id(&compositor, "zwp_text_input_v3"), "done", &[A::N(1)]);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(events, [format!("zwp_text_input_v3#{input}.done(3)")]);
}

#[test]
fn the_compositor_learns_which_window_it_is() {
    let stage = Stage::new();
    let own = [(9, OWN_PROTOCOL, 1)];
    let (mut app, mut compositor) = stage.pair(&with(&own));
    window_on_screen(&mut app, &mut compositor);
    copy(&mut app, &mut compositor);
    drop(compositor);
    let mut compositor = stage.compositor(&with(&own));
    let said = rebuilt(&mut compositor, "wl_surface#12.commit()");
    let own: Vec<&String> = said
        .iter()
        .filter(|text| text.starts_with(OWN_PROTOCOL))
        .collect();
    assert_eq!(
        own,
        [
            &format!("{OWN_PROTOCOL}#4.set_process({})", std::process::id()),
            &format!(
                "{OWN_PROTOCOL}#4.set_window(xdg_toplevel#14, {}, 1)",
                stage.first_window()
            ),
            &format!("{OWN_PROTOCOL}#4.restore_selection(wl_data_device#19, wl_data_source#18)"),
        ]
    );
    // It has the clipboard already, so nothing more is needed when the keyboard comes.
    compositor.say(9, "capabilities", &[A::N(2)]);
    round(&mut app, &mut compositor);
    let keyboard = compositor.only("wl_keyboard");
    compositor.say(keyboard, "enter", &[A::N(5), A::N(12), A::Bytes(&[])]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert!(requests.is_empty(), "{requests:#?}");
}

/// Something that the new compositor doesn't accept must not take the app with it.
#[test]
fn what_is_refused_is_left_out() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (window, buffer) = window_on_screen(&mut app, &mut compositor);
    drop(compositor);
    let mut compositor = stage.compositor(GLOBALS);
    rebuilt(&mut compositor, "wl_surface#11.commit()");
    let buffer_there = compositor.only("wl_buffer");
    compositor.say(
        1,
        "error",
        &[A::N(buffer_there), A::N(0), A::S("unknown format")],
    );
    drop(compositor);

    let mut compositor = stage.compositor(GLOBALS);
    let said = rebuilt(&mut compositor, "wl_surface#11.commit()");
    assert!(
        said.iter().all(|text| !text.contains("create_buffer")),
        "{said:#?}"
    );
    let events = round(&mut app, &mut compositor).1;
    assert_eq!(
        events,
        [format!("wl_buffer#{buffer}.release()")],
        "the app may draw again"
    );
    // It still has its window, and shows something else there.
    let (_, second) = app.make_buffer("another picture");
    app.show(window.surface, second);
    round(&mut app, &mut compositor);
    compositor.configure(13, 12, (640, 480), &[], 1);
    let shown = round(&mut app, &mut compositor).0;
    assert_eq!(
        shown.last().map(String::as_str),
        Some("wl_surface#11.commit()")
    );
    // From here on, errors are the app's own again.
    round(&mut app, &mut compositor);
    compositor.say(1, "error", &[A::N(13), A::N(0), A::S("your fault")]);
    drop(compositor);
    assert!(
        app.end()
            .last()
            .is_some_and(|text| text.contains("your fault"))
    );
}

#[test]
fn a_compositor_may_fail_at_any_moment() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (window, buffer) = window_on_screen(&mut app, &mut compositor);
    drop(compositor);
    // Before it says anything.
    drop(stage.accept());
    // While it names its globals.
    let mut third = stage.accept();
    third.read();
    third.say(2, "global", &[A::N(1), A::S("wl_compositor"), A::N(6)]);
    drop(third);
    // In the middle of the rebuild, and of a message.
    let mut fourth = stage.compositor(OTHERS);
    for _ in 0..5 {
        fourth.read();
    }
    drop(fourth);
    // With nonsense.
    let mut fifth = stage.compositor(GLOBALS);
    fifth.push(&mut {
        let mut out = doma_app_proxy::wire::Outbox::default();
        out.message(4711, 3, &[1, 2, 3]);
        out
    });
    fifth.end();

    let mut compositor = stage.compositor(GLOBALS);
    rebuilt(&mut compositor, "wl_surface#11.commit()");
    compositor.configure(13, 12, (640, 480), &[4], 1);
    let (requests, events) = round(&mut app, &mut compositor);
    assert_eq!(requests[1], "wl_surface#11.attach(wl_buffer#16, 0, 0)");
    assert_eq!(
        events[0],
        format!("xdg_toplevel#{}.configure(640, 480, [4])", window.toplevel)
    );
    assert_eq!(events.len(), 2, "{events:#?}");
    compositor.say(16, "release", &[]);
    assert_eq!(
        round(&mut app, &mut compositor).1,
        [format!("wl_buffer#{buffer}.release()")]
    );
}

/// Two terminals look the same to a compositor. It tells them apart by who comes first, so the older window does.
#[test]
fn windows_come_back_in_the_order_they_were_opened() {
    let stage = Stage::new();
    let (mut apps, mut compositors): (Vec<Side>, Vec<Side>) =
        (0..4).map(|_| stage.pair(GLOBALS)).unzip();
    let opened = [2, 0, 3, 1];
    for at in opened {
        let window = apps[at].open_window();
        let title = format!("window {at}");
        apps[at].say(window.toplevel, "set_title", &[A::S(&title)]);
        round(&mut apps[at], &mut compositors[at]);
    }
    // They hear of it in yet another order.
    compositors.swap(0, 3);
    drop(compositors);
    for at in opened {
        let mut compositor = stage.compositor(GLOBALS);
        let title = loop {
            let said = compositor.read().expect("a title");
            if said.name == "set_title" && said.text.contains("window ") {
                break said.text;
            }
        };
        assert!(
            title.ends_with(&format!(r#".set_title("window {at}")"#)),
            "{title} instead of {at}"
        );
    }
}

/// There and back again, many times: nothing piles up.
#[test]
fn a_hundred_compositors_in_a_row() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (window, buffer) = window_on_screen(&mut app, &mut compositor);
    for round_number in 0..100u32 {
        drop(compositor);
        compositor = stage.compositor(if round_number % 2 == 0 {
            OTHERS
        } else {
            GLOBALS
        });
        let said = rebuilt(&mut compositor, "wl_surface#11.commit()");
        assert_eq!(said.len(), 14, "{said:#?}");
        compositor.configure(13, 12, (640, 480), &[4], round_number + 1);
        round(&mut app, &mut compositor);
        app.show(window.surface, buffer);
        let (requests, _) = round(&mut app, &mut compositor);
        assert_eq!(requests.len(), 3);
    }
    drop((app, compositor));
    stage.is_at_rest();
}

#[test]
fn it_stays_for_its_last_app_after_another_one_has_taken_over() {
    let mut stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let window = app.open_window();
    round(&mut app, &mut compositor);
    stage.retire();
    // The app doesn't notice, not even when the compositor is replaced.
    app.say(window.toplevel, "set_title", &[A::S("Notes")]);
    round(&mut app, &mut compositor);
    drop(compositor);
    let mut compositor = stage.compositor(GLOBALS);
    let said = rebuilt(&mut compositor, "wl_surface#11.commit()");
    assert!(said.iter().any(|text| text.contains("Notes")), "{said:#?}");
    drop(app);
    assert!(stage.ended());
}
