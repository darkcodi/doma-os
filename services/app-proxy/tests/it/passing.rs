//! While the compositor is there: everything goes through, with the numbers that the other side knows.

use std::os::unix::net::UnixStream;
use std::time::Instant;

use doma_app_proxy::protocol::OWN_PROTOCOL;
use doma_app_proxy::wire::{FIRST_SERVER_ID, Outbox};
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::stage::*;

#[test]
fn a_window_goes_through_with_every_detail() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let window = app.open_window();
    app.say(window.toplevel, "set_title", &[A::S("Notes")]);
    let (requests, events) = round(&mut app, &mut compositor);
    // The app counts from 12, because it has a registry and a callback more than the compositor knows of.
    assert_eq!((window.surface, window.xdg, window.toplevel), (12, 13, 14));
    assert_eq!(
        requests,
        [
            "wl_compositor#3.create_surface(new wl_surface#10)",
            "xdg_wm_base#6.get_xdg_surface(new xdg_surface#11, wl_surface#10)",
            "xdg_surface#11.get_toplevel(new xdg_toplevel#12)",
            "wl_surface#10.commit()",
            r#"xdg_toplevel#12.set_title("Notes")"#,
        ]
    );
    assert!(events.is_empty());

    compositor.configure(12, 11, (640, 480), &[4], 77);
    compositor.say(10, "enter", &[A::N(compositor.only("wl_output"))]);
    let (requests, events) = round(&mut app, &mut compositor);
    assert!(requests.is_empty());
    assert_eq!(
        events,
        [
            "xdg_toplevel#14.configure(640, 480, [4])",
            "xdg_surface#13.configure(77)",
            "wl_surface#12.enter(wl_output#9)"
        ]
    );

    app.say(window.xdg, "ack_configure", &[A::N(77)]);
    let (pool, buffer) = app.make_buffer("the picture");
    app.say(pool, "destroy", &[]);
    let frame = app.make("wl_callback");
    app.say(window.surface, "frame", &[A::New(frame)]);
    app.show(window.surface, buffer);
    let callback = app.sync();
    let (requests, files) = compositor.heard_with_files();
    assert_eq!(
        requests,
        [
            "xdg_surface#11.ack_configure(77)",
            r#"wl_registry#2.bind(3, "wl_shm", 1, new wl_shm#13)"#,
            "wl_shm#13.create_pool(new wl_shm_pool#14, file, 11)",
            "wl_shm_pool#14.create_buffer(new wl_buffer#15, 0, 4, 2, 16, 0)",
            "wl_shm_pool#14.destroy()",
            "wl_surface#10.frame(new wl_callback#16)",
            "wl_surface#10.attach(wl_buffer#15, 0, 0)",
            "wl_surface#10.damage_buffer(0, 0, 4, 2)",
            "wl_surface#10.commit()",
        ]
    );
    assert_eq!(files.len(), 1);
    assert_eq!(content(&files[0]), "the picture");
    assert_eq!(
        app.until(callback),
        [format!("wl_display#1.delete_id({pool})")]
    );

    compositor.say(15, "release", &[]);
    compositor.answer(16);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(
        events,
        [
            format!("wl_buffer#{buffer}.release()"),
            format!("wl_callback#{frame}.done(0)"),
            format!("wl_display#1.delete_id({frame})"),
        ]
    );
}

#[test]
fn apps_see_only_what_the_proxy_can_make_again() {
    let stage = Stage::new();
    let mut app = stage.app();
    let mut compositor = stage.compositor(&[
        (1, "wl_compositor", 9),
        (2, "zwlr_layer_shell_v1", 4),
        (3, "xdg_wm_base", 3),
        (4, "made_up_v1", 1),
        (5, "ext_session_lock_manager_v1", 1),
        (6, "wp_security_context_manager_v1", 1),
    ]);
    let registry = app.make("wl_registry");
    app.say(1, "get_registry", &[A::New(registry)]);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(
        events,
        [
            r#"wl_registry#2.global(1, "wl_fixes", 2)"#,
            // Never newer than what the proxy understands, never newer than what the compositor has.
            r#"wl_registry#2.global(2, "wl_compositor", 6)"#,
            r#"wl_registry#2.global(3, "xdg_wm_base", 3)"#,
        ]
    );

    // One comes while the app runs, and goes again.
    compositor.say(2, "global", &[A::N(40), A::S("wl_output"), A::N(4)]);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(events, [r#"wl_registry#2.global(4, "wl_output", 4)"#]);
    compositor.say(2, "global_remove", &[A::N(40)]);
    let (_, events) = round(&mut app, &mut compositor);
    assert_eq!(events, ["wl_registry#2.global_remove(4)"]);

    // The app hasn't noticed yet and binds it. That is no mistake, and nobody needs to hear of it.
    let output = app.make("wl_output");
    app.say(
        registry,
        "bind",
        &[A::N(4), A::S("wl_output"), A::N(4), A::New(output)],
    );
    app.say(output, "release", &[]);
    let (requests, events) = round(&mut app, &mut compositor);
    assert!(requests.is_empty());
    assert_eq!(events, [format!("wl_display#1.delete_id({output})")]);
}

#[test]
fn objects_of_the_compositor_and_their_files_arrive() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let window = app.open_window();
    let device = app.make("wl_data_device");
    app.say(
        DATA_DEVICE_MANAGER,
        "get_data_device",
        &[A::New(device), A::N(SEAT)],
    );
    compositor.say(7, "capabilities", &[A::N(3)]);
    round(&mut app, &mut compositor);
    let keyboard = app.make("wl_keyboard");
    app.say(SEAT, "get_keyboard", &[A::New(keyboard)]);
    let (requests, _) = round(&mut app, &mut compositor);
    assert_eq!(requests, ["wl_seat#7.get_keyboard(new wl_keyboard#14)"]);

    compositor.say(14, "keymap", &[A::N(1), A::Fd(file("the keys")), A::N(8)]);
    let offer = compositor.make("wl_data_offer");
    assert_eq!(offer, FIRST_SERVER_ID);
    compositor.say(13, "data_offer", &[A::New(offer)]);
    compositor.say(offer, "offer", &[A::S("text/plain")]);
    compositor.say(13, "selection", &[A::N(offer)]);
    compositor.say(14, "enter", &[A::N(5), A::N(10), A::Bytes(&[30, 31])]);
    let callback = app.sync();
    compositor.heard();
    let keymap = app.read().expect("the keymap");
    assert_eq!(
        keymap.text,
        format!("wl_keyboard#{keyboard}.keymap(1, file, 8)")
    );
    assert_eq!(content(&keymap.fds[0]), "the keys");
    assert_eq!(
        app.until(callback),
        [
            format!("wl_data_device#{device}.data_offer(new wl_data_offer#{offer})"),
            format!(r#"wl_data_offer#{offer}.offer("text/plain")"#),
            format!("wl_data_device#{device}.selection(wl_data_offer#{offer})"),
            format!(
                "wl_keyboard#{keyboard}.enter(5, wl_surface#{}, [30, 31])",
                window.surface
            ),
        ]
    );

    // The app pastes: its end of a pipe goes to the compositor.
    app.say(
        offer,
        "receive",
        &[A::S("text/plain"), A::Fd(file("into here"))],
    );
    app.say(offer, "destroy", &[]);
    app.sync();
    let (requests, files) = compositor.heard_with_files();
    assert_eq!(
        requests,
        [
            format!(r#"wl_data_offer#{offer}.receive("text/plain", file)"#),
            format!("wl_data_offer#{offer}.destroy()")
        ]
    );
    assert_eq!(content(&files[0]), "into here");
}

#[test]
fn numbers_are_used_again_on_both_sides() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    // An app that counts like libwayland takes the number that has just become free.
    for _ in 0..5 {
        let mut out = Outbox::default();
        out.message(COMPOSITOR, 1, &[12]);
        out.message(12, 1, &[0, 0, 5, 5]);
        out.message(12, 0, &[]);
        app.push(&mut out);
        assert_eq!(
            compositor.read().expect("a region").text,
            "wl_compositor#3.create_region(new wl_region#10)"
        );
        compositor.expect("wl_region#10.add(0, 0, 5, 5)");
        compositor.expect("wl_region#10.destroy()");
        app.expect("wl_display#1.delete_id(12)");
    }
}

#[test]
fn an_error_of_the_compositor_reaches_the_app() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let window = app.open_window();
    round(&mut app, &mut compositor);
    compositor.say(
        1,
        "error",
        &[A::N(11), A::N(3), A::S("unconfigured buffer")],
    );
    drop(compositor);
    assert_eq!(
        app.end(),
        [format!(
            r#"wl_display#1.error(xdg_surface#{}, 3, "unconfigured buffer")"#,
            window.xdg
        )]
    );
}

#[test]
fn an_app_that_leaves_leaves_the_compositor_too() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    app.open_window();
    drop(app);
    let last = compositor.end();
    assert_eq!(
        last.len(),
        4,
        "what it said just before still counts: {last:?}"
    );
}

/// Doma's compositor hears which app this is, and nobody else sees that interface.
#[test]
fn the_compositor_learns_which_program_it_is() {
    let stage = Stage::new();
    let globals = [GLOBALS, &[(9, OWN_PROTOCOL, 1)]].concat();
    let (mut app, mut compositor) = stage.pair(&globals);
    assert!(app.offered.iter().all(|(_, name, _)| name != OWN_PROTOCOL));
    let me = std::process::id();
    let first = compositor.said_first.clone();
    assert_eq!(
        first[..2],
        [
            format!(r#"wl_registry#2.bind(9, "{OWN_PROTOCOL}", 1, new {OWN_PROTOCOL}#4)"#),
            format!("{OWN_PROTOCOL}#4.set_process({me})"),
        ]
    );
    app.open_window();
    app.open_window();
    let (requests, _) = round(&mut app, &mut compositor);
    let number = stage.first_window();
    let windows: Vec<_> = requests
        .iter()
        .filter(|request| request.starts_with(OWN_PROTOCOL))
        .collect();
    assert_eq!(
        windows,
        [
            &format!("{OWN_PROTOCOL}#4.set_window(xdg_toplevel#13, {number}, 0)"),
            &format!(
                "{OWN_PROTOCOL}#4.set_window(xdg_toplevel#16, {}, 0)",
                number + 1
            ),
        ]
    );
}

#[test]
fn many_apps_at_once_do_not_mix() {
    let stage = Stage::new();
    let mut pairs: Vec<_> = (0..20).map(|_| stage.pair(GLOBALS)).collect();
    for (index, (app, _)) in pairs.iter_mut().enumerate() {
        let window = app.open_window();
        app.say(
            window.toplevel,
            "set_title",
            &[A::S(&format!("App {index}"))],
        );
    }
    for (index, (app, compositor)) in pairs.iter_mut().enumerate() {
        let (requests, _) = round(app, compositor);
        assert_eq!(
            requests.last(),
            Some(&format!(r#"xdg_toplevel#12.set_title("App {index}")"#))
        );
    }
    assert!(UnixStream::connect(stage.path()).is_ok());
}

/// Nothing happens, so nothing runs. With and without a compositor.
#[test]
fn at_rest_the_proxy_never_wakes_up() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    app.open_window();
    round(&mut app, &mut compositor);
    let quiet = |app: &Side| {
        let before = wakeups(&stage);
        let half_a_second = Timespec {
            tv_sec: 0,
            tv_nsec: 500_000_000,
        };
        assert_eq!(
            poll(
                &mut [PollFd::new(&app.socket, PollFlags::IN)],
                Some(&half_a_second)
            ),
            Ok(0)
        );
        assert_eq!(wakeups(&stage), before);
    };
    quiet(&app);
    drop(compositor);
    let _slow_to_start = stage.accept();
    app.settle_alone();
    quiet(&app);
}

/// How often it has gone to sleep, as soon as it sleeps.
fn wakeups(stage: &Stage) -> String {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let status = std::fs::read_to_string(format!("/proc/{}/status", stage.process.id()))
            .expect("a process");
        let line = |name: &str| {
            status
                .lines()
                .find(|line| line.starts_with(name))
                .expect("a line")
                .to_owned()
        };
        if line("State:").contains("sleeping") {
            return line("voluntary_ctxt_switches");
        }
        assert!(Instant::now() < deadline, "it never sleeps");
        std::thread::yield_now();
    }
}
