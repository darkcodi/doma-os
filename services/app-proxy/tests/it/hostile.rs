//! Apps that break the rules, on purpose or not. One of them may lose its connection. Nobody else may notice.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use doma_app_proxy::model::MOST_BYTES;
use doma_app_proxy::wire::Outbox;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::{FdFlags, fcntl_setfd};

use crate::stage::*;

/// Memory of the proxy in bytes.
fn memory(stage: &Stage) -> usize {
    let status =
        std::fs::read_to_string(format!("/proc/{}/status", stage.process.id())).expect("a process");
    let line = status
        .lines()
        .find(|line| line.starts_with("VmRSS:"))
        .expect("a number");
    line.split_whitespace()
        .nth(1)
        .and_then(|number| number.parse::<usize>().ok())
        .expect("a number")
        * 1024
}

/// The app is told what was wrong, and then it is on its own.
#[track_caller]
fn refused(app: &mut Side, about: &str) {
    let last = app.end();
    let last = last.last().expect("a last word");
    assert!(last.starts_with("wl_display#1.error("), "{last}");
    assert!(last.contains(about), "{last} doesn't speak of {about}");
}

#[test]
fn broken_messages_end_only_their_own_connection() {
    let stage = Stage::new();
    let (mut other, mut its_compositor) = stage.pair(GLOBALS);
    let words = |object: u32, opcode: u16, words: &[u32]| {
        let mut out = Outbox::default();
        out.message(object, opcode, words);
        out
    };
    let raw = |bytes: &[u8]| {
        let mut out = Outbox::default();
        out.raw(bytes);
        out
    };
    let header = |size: u32| [1u32.to_ne_bytes(), (size << 16).to_ne_bytes()].concat();
    let cases = [
        ("a message can't have 0 bytes", raw(&header(0))),
        ("a message can't have 7 bytes", raw(&header(7))),
        ("a message can't have 65532 bytes", raw(&header(65532))),
        ("invalid object 4000", words(4000, 0, &[])),
        ("invalid object 4278190080", words(0xff00_0000, 0, &[])),
        (
            "invalid method 99, object wl_surface#12",
            words(12, 99, &[]),
        ),
        (
            "invalid arguments for wl_surface#12.attach",
            words(12, 1, &[0, 0]),
        ),
        (
            "invalid arguments for wl_surface#12.commit",
            words(12, 6, &[1]),
        ),
        // A text that claims to be longer than its message.
        (
            "invalid arguments for wl_registry#2.bind",
            words(2, 0, &[1, 4000, 0, 1, 13]),
        ),
        (
            "invalid arguments for wl_registry#2.bind",
            words(2, 0, &[1, u32::MAX, 0, 1, 13]),
        ),
        // Something that is there, but is something else.
        ("invalid object 4", words(12, 1, &[4, 0, 0])),
        ("invalid object 77", words(12, 1, &[77, 0, 0])),
        ("invalid object 0", words(WM_BASE, 2, &[13, 0])),
        // New objects under numbers that aren't free.
        ("invalid new id 12", words(COMPOSITOR, 0, &[12])),
        ("invalid new id 0", words(COMPOSITOR, 0, &[0])),
        ("invalid new id 1000000", words(COMPOSITOR, 0, &[1_000_000])),
        (
            "invalid new id 4278190080",
            words(COMPOSITOR, 0, &[0xff00_0000]),
        ),
        // Shared memory without the memory.
        (
            "invalid arguments for wl_shm#6.create_pool",
            words(SHM, 0, &[13, 100]),
        ),
        // Its own display can't be destroyed twice, and globals that never were can't be bound.
        ("invalid global", {
            let mut out = Outbox::default();
            let start = out.begin(2, 0);
            out.word(4000);
            out.text("wl_seat");
            out.word(1);
            out.word(13);
            out.finish(start);
            out
        }),
        ("invalid global doma_app_proxy_v1", {
            let mut out = Outbox::default();
            let start = out.begin(2, 0);
            out.word(1);
            out.text("doma_app_proxy_v1");
            out.word(1);
            out.word(13);
            out.finish(start);
            out
        }),
        ("invalid version for", {
            let mut out = Outbox::default();
            let start = out.begin(2, 0);
            out.word(2);
            out.text("wl_compositor");
            out.word(60);
            out.word(13);
            out.finish(start);
            out
        }),
    ];
    for (about, mut message) in cases {
        let (mut app, mut compositor) = stage.pair(GLOBALS);
        let surface = app.make("wl_surface");
        app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
        assert_eq!(surface, 12);
        app.push(&mut message);
        refused(&mut app, about);
        // The compositor hears nothing of it and sees an app that has left.
        assert_eq!(
            compositor.end(),
            ["wl_compositor#3.create_surface(new wl_surface#10)"],
            "{about}"
        );
    }
    other.open_window();
    assert_eq!(round(&mut other, &mut its_compositor).0.len(), 4);
}

#[test]
fn an_app_may_send_byte_by_byte() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let window = app.open_window();
    round(&mut app, &mut compositor);
    let mut whole = Vec::new();
    whole.extend_from_slice(&window.toplevel.to_ne_bytes());
    whole.extend_from_slice(&(20u32 << 16 | 2).to_ne_bytes());
    whole.extend_from_slice(&6u32.to_ne_bytes());
    whole.extend_from_slice(b"Notes\0\0\0");
    for byte in whole {
        let mut out = Outbox::default();
        out.raw(&[byte]);
        app.push(&mut out);
        // Whatever arrived so far has been read by now, because another app gets its answer.
        let mut other = UnixStream::connect(stage.path()).expect("the proxy listens");
        other.set_nonblocking(true).expect("a socket");
        assert!(other.read(&mut [0]).is_err());
    }
    compositor.expect(r#"xdg_toplevel#12.set_title("Notes")"#);
}

/// Every request here is allowed, and together they would fill the memory.
#[test]
fn an_app_that_wants_everything_remembered_is_stopped() {
    let stage = Stage::new();
    let (mut other, mut its_compositor) = stage.pair(GLOBALS);
    let before = memory(&stage);

    // Types for the clipboard without end.
    let (mut app, compositor) = stage.pair(GLOBALS);
    let source = app.make("wl_data_source");
    app.say(DATA_DEVICE_MANAGER, "create_data_source", &[A::New(source)]);
    drop(compositor);
    let compositor = stage.accept();
    let long = "x".repeat(4000);
    let mut sent = 0;
    loop {
        let mut out = Outbox::default();
        for _ in 0..16 {
            let start = out.begin(source, 0);
            out.text(&long);
            out.finish(start);
        }
        sent += out.len();
        if !app.try_push(&mut out) {
            break;
        }
        assert!(sent < 2 * MOST_BYTES, "nobody stops it");
    }
    refused(&mut app, "too much to remember");
    drop(compositor);

    // Shared memory without end.
    let (mut app, compositor) = stage.pair(GLOBALS);
    drop(compositor);
    let compositor = stage.accept();
    let memory_file = Rc::new(file("shared"));
    let mut pushed = 0u32;
    loop {
        let mut out = Outbox::default();
        for _ in 0..20 {
            let id = app.make("wl_shm_pool");
            let start = out.begin(SHM, 0);
            out.word(id);
            out.descriptor(start, memory_file.clone());
            out.word(6);
            out.finish(start);
            pushed += 1;
        }
        if !app.try_push(&mut out) {
            break;
        }
        assert!(pushed < 100_000, "nobody stops it");
    }
    refused(&mut app, "too much to remember");
    drop(compositor);

    let after = memory(&stage);
    assert!(
        after < before + 2 * MOST_BYTES,
        "{after} bytes, and {before} before"
    );
    other.open_window();
    assert_eq!(round(&mut other, &mut its_compositor).0.len(), 4);
    drop((other, its_compositor));
    stage.is_at_rest();
}

#[test]
fn an_app_that_hangs_holds_up_nobody() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let (mut other, mut its_compositor) = stage.pair(GLOBALS);
    compositor.say(7, "capabilities", &[A::N(1)]);
    round(&mut app, &mut compositor);
    let (pointer, surface) = (app.make("wl_pointer"), app.make("wl_surface"));
    app.say(SEAT, "get_pointer", &[A::New(pointer)]);
    app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
    round(&mut app, &mut compositor);
    let (there, surface) = (compositor.only("wl_pointer"), compositor.only("wl_surface"));
    compositor.say(there, "enter", &[A::N(1), A::N(surface), A::I(0), A::I(0)]);
    let before = memory(&stage);

    // It doesn't read any more. The pointer moves for as long as the proxy listens, and then for a while.
    let mut moves = Outbox::default();
    for time in 0..1000 {
        moves.message(there, 2, &[time, 0, 0]);
    }
    let bytes = moves.len();
    let mut sent = 0;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match moves.flush(&compositor.socket) {
            Ok(true) => {
                sent += bytes;
                for time in 0..1000 {
                    moves.message(there, 2, &[time, 0, 0]);
                }
            }
            // The proxy has stopped listening. A compositor drops such a client, sooner or later.
            Ok(false) if sent > 4 << 20 => break,
            Ok(false) => std::thread::yield_now(),
            Err(error) => panic!("{error}"),
        }
        assert!(sent < 64 << 20, "the proxy keeps everything");
        assert!(
            Instant::now() < deadline,
            "the proxy listens no more after {sent} bytes"
        );
    }
    assert!(memory(&stage) < before + (32 << 20));
    let window = other.open_window();
    other.say(window.toplevel, "set_title", &[A::S("Still here")]);
    assert_eq!(round(&mut other, &mut its_compositor).0.len(), 5);
    drop(compositor);

    // It wakes up, reads all of it, and finds a compositor.
    let events = std::iter::from_fn(|| app.read()).take_while(|said| said.name != "leave");
    assert!(events.count() > 1000);
    let mut compositor = stage.compositor(GLOBALS);
    app.open_window();
    let (requests, _) = round(&mut app, &mut compositor);
    assert!(
        requests.iter().any(|text| text.contains("get_toplevel")),
        "{requests:#?}"
    );
}

/// It asks and asks and never listens. The proxy has to answer these by itself.
#[test]
fn an_app_that_never_reads_its_answers() {
    let stage = Stage::new();
    let (mut app, compositor) = stage.pair(GLOBALS);
    drop(compositor);
    let _nobody = stage.accept();
    let before = memory(&stage);
    let mut out = Outbox::default();
    let mut asked = 0;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if out.is_empty() {
            for _ in 0..100 {
                out.message(1, 1, &[app.make("wl_registry")]);
            }
            asked += 100;
        }
        match out.flush(&app.socket) {
            Ok(true) => {}
            Ok(false) if waits(&app.socket) => break,
            Ok(false) => {}
            Err(error) => panic!("{error}"),
        }
        assert!(Instant::now() < deadline, "asked {asked} times");
    }
    let now = memory(&stage);
    assert!(
        now < before + (48 << 20),
        "{asked} questions take {} bytes",
        now - before
    );
    // It reads after all, and everything is there.
    let mut answers = 0;
    while answers < (asked - 100) * 8 {
        assert_eq!(app.read().expect("an answer").name, "global");
        answers += 1;
    }
}

/// Whether there is still no room to write after a moment that is long for the proxy.
fn waits(socket: &UnixStream) -> bool {
    let moment = Timespec {
        tv_sec: 0,
        tv_nsec: 300_000_000,
    };
    poll(&mut [PollFd::new(socket, PollFlags::OUT)], Some(&moment)) == Ok(0)
}

/// The compositor hangs. Apps wait, instead of filling the memory of the proxy.
#[test]
fn a_compositor_that_hangs_makes_apps_wait() {
    let stage = Stage::new();
    let (mut app, mut compositor) = stage.pair(GLOBALS);
    let surface = app.make("wl_surface");
    app.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
    round(&mut app, &mut compositor);
    let before = memory(&stage);
    let mut out = Outbox::default();
    let mut commits = 0;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if out.is_empty() {
            for _ in 0..1000 {
                out.message(surface, 6, &[]);
            }
            commits += 1000;
        }
        match out.flush(&app.socket) {
            Ok(true) => {}
            Ok(false) if commits * 8 > 4 << 20 => break,
            Ok(false) => std::thread::yield_now(),
            Err(error) => panic!("{error}"),
        }
        assert!(commits * 8 < 64 << 20, "the proxy keeps everything");
        assert!(Instant::now() < deadline, "{commits} commits");
    }
    assert!(memory(&stage) < before + (32 << 20));
    // It goes on. Nothing is lost, and nothing comes twice.
    for _ in 0..commits - out.len() / 8 {
        compositor.expect("wl_surface#10.commit()");
    }
}

/// An app decides how deep its windows are nested. That must not decide how deep the proxy's own stack gets.
#[test]
fn parts_of_parts_of_parts() {
    const DEEP: u32 = 30_000;
    let stage = Stage::new();
    let (mut app, compositor) = stage.pair(GLOBALS);
    drop(compositor);
    let mut out = Outbox::default();
    let mut parent = app.make("wl_surface");
    out.message(COMPOSITOR, 0, &[parent]);
    for _ in 0..DEEP {
        let (surface, part) = (app.make("wl_surface"), app.make("wl_subsurface"));
        out.message(COMPOSITOR, 0, &[surface]);
        out.message(SUBCOMPOSITOR, 1, &[part, surface, parent]);
        parent = surface;
    }
    app.push(&mut out);
    app.settle_alone();
    let callback = app.sync();
    let mut compositor = stage.accept();
    compositor.announce(GLOBALS);
    assert_eq!(
        compositor.heard().len() as u32,
        GLOBALS.len() as u32 + 1 + 2 * DEEP
    );
    app.until(callback);
}

#[test]
fn an_app_may_leave_in_the_middle_of_everything() {
    let stage = Stage::new();
    for step in 0..15 {
        let (mut app, mut compositor) = stage.pair(GLOBALS);
        let window = app.open_window();
        let (_, buffer) = app.make_buffer("the picture");
        app.show(window.surface, buffer);
        round(&mut app, &mut compositor);
        drop(compositor);
        let mut compositor = stage.compositor(GLOBALS);
        for _ in 0..step {
            compositor.read();
        }
        drop(app);
        compositor.end();
    }
    stage.is_at_rest();
}

fn run(arguments: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_doma-app-proxy"))
        .args(arguments)
        .output()
        .expect("the proxy starts");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn a_wrong_start_is_explained() {
    let (worked, said) = run(&["--listen-fd", "900", "--compositor", "/nowhere"]);
    assert!(!worked);
    assert!(
        said.contains("Descriptor 900 isn't open. The session manager has to pass one that is."),
        "{said}"
    );
    let (worked, said) = run(&["--listen", "/nowhere/at/all", "--compositor", "/nowhere"]);
    assert!(!worked);
    assert!(said.contains("/nowhere/at/all can't be made"), "{said}");
    let (worked, _) = run(&["--compositor", "/nowhere"]);
    assert!(!worked);
}

/// Without a session manager there may be no socket for a while. The app waits.
#[test]
fn it_says_when_it_is_ready_and_waits_for_a_compositor() {
    let folder = tempfile::tempdir().expect("a folder");
    let (apps, direct) = (folder.path().join("apps"), folder.path().join("direct"));
    // Left behind by a proxy that was cut off.
    drop(UnixListener::bind(&apps).expect("a socket"));
    let (mut reads, writes) = std::io::pipe().expect("a pipe");
    fcntl_setfd(&writes, FdFlags::empty()).expect("a descriptor");
    let mut process = Command::new(env!("CARGO_BIN_EXE_doma-app-proxy"))
        .arg("--listen")
        .arg(&apps)
        .arg("--compositor")
        .arg(&direct)
        .args(["--ready-fd", &writes.as_raw_fd().to_string()])
        .stderr(Stdio::null())
        .spawn()
        .expect("the proxy starts");
    drop(writes);
    let mut line = String::new();
    reads.read_to_string(&mut line).expect("a line");
    let expected = format!("{{\"pid\":{},\"retires\":true}}\n", process.id());
    assert_eq!(line, expected);
    let app = UnixStream::connect(&apps).expect("the proxy listens");
    let compositors = UnixListener::bind(&direct).expect("a socket");
    compositors.accept().expect("the proxy finds it");
    drop(app);
    process.kill().expect("a process");
    process.wait().expect("a process");
}
