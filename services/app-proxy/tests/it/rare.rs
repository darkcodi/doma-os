//! What few apps use: pens, input methods, gestures, the primary selection, exported windows, and pictures that the
//! compositor makes in its own time.

use crate::stage::*;

/// The first global that a test adds to the usual ones.
const MORE: u32 = 8;
/// The app's number for the object bound from it.
const FIRST: u32 = 11;

fn with(more: &[(u32, &'static str, u32)]) -> Vec<(u32, &'static str, u32)> {
    [GLOBALS, more].concat()
}

/// Another compositor takes over. Returns what it is asked for, without the globals, and what the app hears.
fn replace(
    stage: &Stage,
    app: &mut Side,
    old: Side,
    globals: &[(u32, &'static str, u32)],
) -> (Side, Vec<String>, Vec<String>) {
    drop(old);
    let mut compositor = stage.compositor(globals);
    let mut said = compositor.heard();
    said.retain(|text| !text.contains(".bind("));
    let events = round(app, &mut compositor).1;
    (compositor, said, events)
}

/// The seat has these devices: 1 is a pointer, 2 is a keyboard.
fn plug_in(app: &mut Side, compositor: &mut Side, devices: u32) -> Vec<String> {
    let seat = compositor.only("wl_seat");
    compositor.say(seat, "capabilities", &[A::N(devices)]);
    round(app, compositor).0
}

fn surface(app: &mut Side) -> u32 {
    let surface = app.make("wl_surface");
    app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
    surface
}

/// A pen that is drawing is lifted and put away, and so is the tablet. The next compositor finds them again.
#[test]
fn a_pen_is_lifted_and_comes_back() {
    let stage = Stage::new();
    let globals = with(&[(MORE, "zwp_tablet_manager_v2", 1)]);
    let (mut app, mut compositor) = stage.pair(&globals);
    let window = surface(&mut app);
    let seat = app.make("zwp_tablet_seat_v2");
    app.say(FIRST, "get_tablet_seat", &[A::New(seat), A::N(SEAT)]);
    round(&mut app, &mut compositor);

    let seat_there = compositor.only("zwp_tablet_seat_v2");
    let surface_there = compositor.only("wl_surface");
    let tablet = compositor.make("zwp_tablet_v2");
    compositor.say(seat_there, "tablet_added", &[A::New(tablet)]);
    let tool = compositor.make("zwp_tablet_tool_v2");
    compositor.say(seat_there, "tool_added", &[A::New(tool)]);
    let pad = compositor.make("zwp_tablet_pad_v2");
    compositor.say(seat_there, "pad_added", &[A::New(pad)]);
    let near = [A::N(5), A::N(tablet), A::N(surface_there)];
    compositor.say(tool, "proximity_in", &near);
    compositor.say(tool, "down", &[A::N(6)]);
    compositor.say(tool, "frame", &[A::N(1000)]);
    let near = [A::N(7), A::N(tablet), A::N(surface_there)];
    compositor.say(pad, "enter", &near);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(events.len(), 7, "{events:#?}");
    // Both sides have counted the same way so far.
    assert_eq!(
        events[3],
        format!(
            "zwp_tablet_tool_v2#{tool}.proximity_in(5, zwp_tablet_v2#{tablet}, wl_surface#{window})"
        )
    );

    let (mut compositor, said, events) = replace(&stage, &mut app, compositor, &globals);
    let there = compositor.only("zwp_tablet_seat_v2");
    let of_tablets = said.iter().filter(|text| text.contains("tablet"));
    assert_eq!(of_tablets.count(), 1, "only the seat: {said:#?}");
    let of = |interface: &str| -> Vec<&str> {
        let mine = events.iter().filter(|text| text.starts_with(interface));
        mine.map(|text| text.split_once('.').expect("a message").1)
            .collect()
    };
    assert_eq!(of("zwp_tablet_v2#"), ["removed()"]);
    let of_tool = of("zwp_tablet_tool_v2#");
    assert_eq!(of_tool[..2], ["up()", "proximity_out()"]);
    assert!(of_tool[2].starts_with("frame("), "{of_tool:?}");
    assert_eq!(of_tool[3..], ["removed()"]);
    assert_eq!(
        of("zwp_tablet_pad_v2#"),
        [&format!("leave(7, wl_surface#{window})"), "removed()"]
    );

    // What the app does with the old ones is nobody's business any more.
    app.say(tool, "destroy", &[]);
    app.say(pad, "destroy", &[]);
    app.say(tablet, "destroy", &[]);
    let again = compositor.make("zwp_tablet_v2");
    compositor.say(there, "tablet_added", &[A::New(again)]);
    compositor.say(again, "name", &[A::S("Pen")]);
    let (requests, events) = round(&mut app, &mut compositor);
    assert!(requests.is_empty(), "{requests:#?}");
    assert_eq!(events.len(), 2, "{events:#?}");
    assert!(
        events[0].starts_with(&format!("zwp_tablet_seat_v2#{seat}.tablet_added(")),
        "{events:#?}"
    );
    assert!(events[1].ends_with(r#".name("Pen")"#), "{events:#?}");
}

/// The input method stops, and goes on counting where it was. A keyboard on the screen keeps its keys.
#[test]
fn an_input_method_goes_on_counting() {
    let stage = Stage::new();
    let globals = with(&[
        (MORE, "zwp_input_method_manager_v2", 1),
        (MORE + 1, "zwp_virtual_keyboard_manager_v1", 1),
    ]);
    let (mut app, mut compositor) = stage.pair(&globals);
    let method = app.make("zwp_input_method_v2");
    app.say(FIRST, "get_input_method", &[A::N(SEAT), A::New(method)]);
    let keys = app.make("zwp_virtual_keyboard_v1");
    let args = [A::N(SEAT), A::New(keys)];
    app.say(FIRST + 1, "create_virtual_keyboard", &args);
    let keymap = [A::N(1), A::Fd(file("the keymap")), A::N(10)];
    app.say(keys, "keymap", &keymap);
    app.say(keys, "key", &[A::N(1), A::N(30), A::N(1)]);
    round(&mut app, &mut compositor);
    let there = compositor.only("zwp_input_method_v2");
    compositor.say(there, "activate", &[]);
    compositor.say(there, "done", &[]);
    round(&mut app, &mut compositor);
    app.say(method, "commit_string", &[A::S("a")]);
    app.say(method, "commit", &[A::N(1)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(
        requests[1],
        format!("zwp_input_method_v2#{there}.commit(1)")
    );

    drop(compositor);
    let mut compositor = stage.compositor(&globals);
    let (said, files) = compositor.heard_with_files();
    let there = compositor.only("zwp_input_method_v2");
    let keys_there = compositor.only("zwp_virtual_keyboard_v1");
    let last = [&said[said.len() - 1]];
    // The key was pressed on the old compositor.
    assert_eq!(
        last,
        [&format!(
            "zwp_virtual_keyboard_v1#{keys_there}.keymap(1, file, 10)"
        )]
    );
    assert_eq!(
        files.iter().map(content).collect::<Vec<_>>(),
        ["the keymap"]
    );
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(
        events,
        [
            format!("zwp_input_method_v2#{method}.deactivate()"),
            format!("zwp_input_method_v2#{method}.done()"),
        ]
    );

    compositor.say(there, "activate", &[]);
    compositor.say(there, "done", &[]);
    round(&mut app, &mut compositor);
    // An answer to the old compositor comes too late, and one to this compositor has its count.
    app.say(method, "commit", &[A::N(1)]);
    app.say(method, "commit", &[A::N(3)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(requests, [format!("zwp_input_method_v2#{there}.commit(1)")]);
}

/// Fingers that were moving on the touchpad have to start again.
#[test]
fn a_gesture_is_cancelled() {
    let stage = Stage::new();
    let globals = with(&[(MORE, "zwp_pointer_gestures_v1", 3)]);
    let (mut app, mut compositor) = stage.pair(&globals);
    let window = surface(&mut app);
    plug_in(&mut app, &mut compositor, 1);
    let pointer = app.make("wl_pointer");
    app.say(SEAT, "get_pointer", &[A::New(pointer)]);
    let names = ["swipe", "pinch", "hold"];
    let gestures = names.map(|name| {
        let id = app.make(&format!("zwp_pointer_gesture_{name}_v1"));
        let args = [A::New(id), A::N(pointer)];
        app.say(FIRST, &format!("get_{name}_gesture"), &args);
        id
    });
    round(&mut app, &mut compositor);
    let surface_there = compositor.only("wl_surface");
    for name in ["swipe", "hold"] {
        let there = compositor.only(&format!("zwp_pointer_gesture_{name}_v1"));
        let args = [A::N(9), A::N(1000), A::N(surface_there), A::N(3)];
        compositor.say(there, "begin", &args);
    }
    // This one is over already.
    let there = compositor.only("zwp_pointer_gesture_hold_v1");
    compositor.say(there, "end", &[A::N(10), A::N(1010), A::N(0)]);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(
        events[0],
        format!(
            "zwp_pointer_gesture_swipe_v1#{}.begin(9, 1000, wl_surface#{window}, 3)",
            gestures[0]
        )
    );

    let (mut compositor, said, events) = replace(&stage, &mut app, compositor, &globals);
    assert!(
        !said.iter().any(|text| text.contains("gesture")),
        "there is no pointer yet: {said:#?}"
    );
    assert_eq!(events.len(), 1, "{events:#?}");
    let start = format!("zwp_pointer_gesture_swipe_v1#{}.end(10, ", gestures[0]);
    assert!(
        events[0].starts_with(&start) && events[0].ends_with(", 1)"),
        "{events:#?}"
    );
    let requests = plug_in(&mut app, &mut compositor, 1);
    let names: Vec<&str> = requests
        .iter()
        .filter_map(|text| text.split(['.', '(']).nth(1))
        .collect();
    assert_eq!(
        names,
        [
            "get_pointer",
            "get_swipe_gesture",
            "get_pinch_gesture",
            "get_hold_gesture"
        ]
    );
}

/// Text that was marked for the middle button is there again once the app has the keyboard.
#[test]
fn the_primary_selection_comes_back_to_its_owner() {
    let stage = Stage::new();
    let globals = with(&[(MORE, "zwp_primary_selection_device_manager_v1", 1)]);
    let (mut app, mut compositor) = stage.pair(&globals);
    let _ = surface(&mut app);
    plug_in(&mut app, &mut compositor, 2);
    let keyboard = app.make("wl_keyboard");
    app.say(SEAT, "get_keyboard", &[A::New(keyboard)]);
    let source = app.make("zwp_primary_selection_source_v1");
    app.say(FIRST, "create_source", &[A::New(source)]);
    app.say(source, "offer", &[A::S("text/plain")]);
    let device = app.make("zwp_primary_selection_device_v1");
    app.say(FIRST, "get_device", &[A::New(device), A::N(SEAT)]);
    round(&mut app, &mut compositor);
    let enter = |compositor: &mut Side, serial: u32| {
        let keyboard = compositor.only("wl_keyboard");
        let args = [
            A::N(serial),
            A::N(compositor.only("wl_surface")),
            A::Bytes(&[]),
        ];
        compositor.say(keyboard, "enter", &args);
    };
    enter(&mut compositor, 70);
    round(&mut app, &mut compositor);
    app.say(device, "set_selection", &[A::N(source), A::N(70)]);
    round(&mut app, &mut compositor);

    let (mut compositor, said, _) = replace(&stage, &mut app, compositor, &globals);
    let source_there = compositor.only("zwp_primary_selection_source_v1");
    let offer = format!(r#"zwp_primary_selection_source_v1#{source_there}.offer("text/plain")"#);
    assert!(said.contains(&offer), "{said:#?}");
    assert!(
        !said.iter().any(|text| text.contains("set_selection")),
        "without the keyboard it would be refused: {said:#?}"
    );
    plug_in(&mut app, &mut compositor, 2);
    enter(&mut compositor, 5);
    // The proxy asks whether there is anything newer.
    let mut said = compositor.heard();
    said.extend(round(&mut app, &mut compositor).0);
    let there = compositor.only("zwp_primary_selection_device_v1");
    let set = format!(
        "zwp_primary_selection_device_v1#{there}.set_selection(zwp_primary_selection_source_v1#{source_there}, 5)"
    );
    assert_eq!(said, [set]);

    // Somebody marks something else on this compositor.
    compositor.say(source_there, "cancelled", &[]);
    let (_, events) = round(&mut app, &mut compositor);
    let cancelled = format!("zwp_primary_selection_source_v1#{source}.cancelled()");
    assert_eq!(events, [cancelled]);
    let (_, said, _) = replace(&stage, &mut app, compositor, &globals);
    assert!(
        !said.iter().any(|text| text.contains("set_selection")),
        "{said:#?}"
    );
}

/// The name another program knows a window by ends with the compositor. The app may ask for a new one.
#[test]
fn an_exported_window_can_be_exported_again() {
    let stage = Stage::new();
    let globals = with(&[(MORE, "zxdg_exporter_v2", 1)]);
    let (mut app, mut compositor) = stage.pair(&globals);
    let window = surface(&mut app);
    let export = |app: &mut Side| {
        let exported = app.make("zxdg_exported_v2");
        let args = [A::New(exported), A::N(window)];
        app.say(FIRST, "export_toplevel", &args);
        exported
    };
    let first = export(&mut app);
    round(&mut app, &mut compositor);
    let there = compositor.only("zxdg_exported_v2");
    compositor.say(there, "handle", &[A::S("one")]);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(
        events,
        [format!(r#"zxdg_exported_v2#{first}.handle("one")"#)]
    );

    let (mut compositor, said, events) = replace(&stage, &mut app, compositor, &globals);
    assert!(
        !said.iter().any(|text| text.contains("export_toplevel")),
        "a second name would surprise the app: {said:#?}"
    );
    assert!(events.is_empty(), "{events:#?}");
    app.say(first, "destroy", &[]);
    let second = export(&mut app);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(requests.len(), 1, "{requests:#?}");
    let there = compositor.only("zxdg_exported_v2");
    compositor.say(there, "handle", &[A::S("two")]);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(
        events,
        [format!(r#"zxdg_exported_v2#{second}.handle("two")"#)]
    );
}

/// The older way to a picture on the graphics card: the compositor makes the buffer and says when it is there.
#[test]
fn pictures_that_the_compositor_makes_come_back() {
    let stage = Stage::new();
    let globals = with(&[(MORE, "zwp_linux_dmabuf_v1", 3)]);
    let (mut app, mut compositor) = stage.pair(&globals);
    let window = surface(&mut app);
    let ask = |app: &mut Side, picture: &str| {
        let params = app.make("zwp_linux_buffer_params_v1");
        app.say(FIRST, "create_params", &[A::New(params)]);
        let plane = [0, 0, 16, 7, 8].map(A::N);
        let mut args = vec![A::Fd(file(picture))];
        args.extend(plane);
        app.say(params, "add", &args);
        app.say(params, "create", &[4, 2, 875713112, 0].map(A::N));
        params
    };
    let first = ask(&mut app, "the first");
    round(&mut app, &mut compositor);
    let there = compositor.only("zwp_linux_buffer_params_v1");
    let buffer = compositor.make("wl_buffer");
    compositor.say(there, "created", &[A::New(buffer)]);
    let (_, events) = round(&mut app, &mut compositor);
    let created = format!("zwp_linux_buffer_params_v1#{first}.created(new wl_buffer#{buffer})");
    assert_eq!(events, [created]);
    app.say(first, "destroy", &[]);
    app.show(window, buffer);
    // The compositor hasn't answered this one when it goes.
    let second = ask(&mut app, "the second");
    round(&mut app, &mut compositor);

    drop(compositor);
    let mut compositor = stage.compositor(&globals);
    let (said, files) = compositor.heard_with_files();
    assert_eq!(
        files.iter().map(content).collect::<Vec<_>>(),
        ["the first", "the second"]
    );
    let made: Vec<&String> = said
        .iter()
        .filter(|text| text.contains(".create_immed(") || text.contains(".create("))
        .collect();
    assert_eq!(made.len(), 2, "{said:#?}");
    assert!(
        made[0].contains(".create_immed(new wl_buffer#")
            && made[0].ends_with(", 4, 2, 875713112, 0)"),
        "{said:#?}"
    );
    assert!(
        made[1].ends_with(".create(4, 2, 875713112, 0)"),
        "{said:#?}"
    );
    let there = compositor.only("wl_buffer");
    let surface_there = compositor.only("wl_surface");
    let attached = format!("wl_surface#{surface_there}.attach(wl_buffer#{there}, 0, 0)");
    assert!(said.contains(&attached), "{said:#?}");

    // The app has its buffer back under the number it knows, and gets the answer it still waits for.
    compositor.say(there, "release", &[]);
    let pending = compositor.only("zwp_linux_buffer_params_v1");
    let late = compositor.make("wl_buffer");
    compositor.say(pending, "created", &[A::New(late)]);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(events.len(), 2, "{events:#?}");
    assert_eq!(events[0], format!("wl_buffer#{buffer}.release()"));
    let start = format!("zwp_linux_buffer_params_v1#{second}.created(new wl_buffer#");
    assert!(events[1].starts_with(&start), "{events:#?}");
}
