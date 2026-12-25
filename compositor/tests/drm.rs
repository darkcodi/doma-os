//! The compositor on displays that a driver of the kernel shows.
//!
//! These tests take over the displays, so **they run only in a virtual machine**: `tests/vm/run.py` starts one, and so can the
//! VM test of Nix. Anywhere else they do nothing. What is on the display is checked in the picture that the machine's own
//! display shows, seen from outside.

mod common;

use std::{
    path::Path,
    process::Command,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

use common::{app::Seen, *};
use doma_compositor::{
    options::{Mode, Options, Renderer},
    seat::LEFT,
};
use doma_screens::protocol::Display;

/// Only a machine that exists for this has this folder.
const OUT: &str = "/out";

/// A session on the displays, or nothing if this isn't the place for it.
fn session(change: impl FnOnce(&mut Options)) -> Option<Session> {
    if std::env::var_os("DOMA_TEST_DISPLAYS").is_none() || !Path::new(OUT).exists() {
        eprintln!("This test needs a virtual machine. Start it with compositor/tests/vm/run.py.");
        return None;
    }
    let _ = tracing_subscriber::fmt()
        .with_env_filter("info,smithay=warn")
        .with_ansi(false)
        .with_test_writer()
        .try_init();
    Some(Session::with(&[], |options| {
        options.mode = Mode::Drm;
        change(options);
    }))
}

/// Asks the machine from outside.
fn ask(request: &str) -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let number = COUNT.fetch_add(1, Ordering::Relaxed);
    let name = format!("{OUT}/ask-{number}");
    std::fs::write(format!("{name}.new"), request).unwrap();
    std::fs::rename(format!("{name}.new"), &name).unwrap();
    let answer = format!("{OUT}/answer-{number}");
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Ok(answer) = std::fs::read_to_string(&answer) {
            return answer;
        }
        assert!(Instant::now() < deadline, "nobody answers {request}");
        std::thread::park_timeout(Duration::from_millis(5));
    }
}

/// What a display really shows.
struct Photo {
    width: usize,
    pixels: Vec<u8>,
}

impl Photo {
    fn take(card: u32) -> Photo {
        let request = format!(
            r#"{{"execute":"screendump","arguments":{{"filename":"photo.ppm","device":"card{card}","head":0}}}}"#
        );
        let answer = ask(&request);
        assert!(answer.contains("return"), "{answer}");
        let bytes = std::fs::read(format!("{OUT}/photo.ppm")).unwrap();
        // P6, the size, the largest value, and then the pixels.
        let mut words = bytes.split(|byte| byte.is_ascii_whitespace());
        let head: Vec<&[u8]> = words.by_ref().take(4).collect();
        let start: usize = head.iter().map(|word| word.len() + 1).sum();
        let width = std::str::from_utf8(head[1]).unwrap().parse().unwrap();
        Photo {
            width,
            pixels: bytes[start..].to_vec(),
        }
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let start = (y * self.width + x) * 3;
        let color = &self.pixels[start..start + 3];
        [color[0], color[1], color[2], 255]
    }

    /// Looks again until this is true, because a picture needs a moment to get there.
    fn until(card: u32, what: &str, wanted: impl Fn(&Photo) -> bool) -> Photo {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let photo = Photo::take(card);
            if wanted(&photo) {
                return photo;
            }
            assert!(Instant::now() < deadline, "waited in vain until {what}");
            std::thread::park_timeout(Duration::from_millis(20));
        }
    }
}

/// Something the machine can plug in and out.
struct Pretended {
    folder: String,
}

impl Pretended {
    /// A graphics card of the driver `vkms` with this many displays. The kernel makes one from folders and links.
    fn card(name: &str, displays: usize) -> Pretended {
        let folder = format!("/sys/kernel/config/vkms/{name}");
        let make = |path: String| std::fs::create_dir(format!("{folder}/{path}")).expect(&path);
        std::fs::create_dir(&folder).expect("the driver vkms");
        for number in 0..displays {
            make(format!("crtcs/crtc{number}"));
            make(format!("encoders/encoder{number}"));
            make(format!("connectors/connector{number}"));
            for (kind, plane) in [(1, "primary"), (2, "cursor")] {
                make(format!("planes/{plane}{number}"));
                let kind_of = format!("{folder}/planes/{plane}{number}/type");
                std::fs::write(kind_of, kind.to_string()).unwrap();
                Self::link(
                    &folder,
                    &format!("crtcs/crtc{number}"),
                    &format!("planes/{plane}{number}/possible_crtcs/crtc{number}"),
                );
            }
            Self::link(
                &folder,
                &format!("crtcs/crtc{number}"),
                &format!("encoders/encoder{number}/possible_crtcs/crtc{number}"),
            );
            Self::link(
                &folder,
                &format!("encoders/encoder{number}"),
                &format!("connectors/connector{number}/possible_encoders/encoder{number}"),
            );
        }
        let card = Pretended { folder };
        for number in 0..displays {
            card.plug(number, true);
        }
        std::fs::write(format!("{}/enabled", card.folder), "1").expect("a card");
        card
    }

    fn link(folder: &str, from: &str, to: &str) {
        std::os::unix::fs::symlink(format!("{folder}/{from}"), format!("{folder}/{to}")).expect(to);
    }

    fn plug(&self, number: usize, on: bool) {
        let path = format!("{}/connectors/connector{number}/status", self.folder);
        std::fs::write(path, if on { "1" } else { "2" }).unwrap();
    }
}

impl Drop for Pretended {
    fn drop(&mut self) {
        // A card that is off can't be in the way of the next test. The folders may stay.
        let _ = std::fs::write(format!("{}/enabled", self.folder), "0");
    }
}

fn wait(session: &Session, what: &str, mut done: impl FnMut(&Session) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done(session) {
        assert!(Instant::now() < deadline, "waited in vain until {what}");
        std::thread::park_timeout(Duration::from_millis(5));
    }
}

fn displays(session: &Session) -> Vec<Display> {
    session.call(|state| state.displays.described())
}

fn send(events: &str) {
    let answer = ask(&format!(
        r#"{{"execute":"input-send-event","arguments":{{"events":[{events}]}}}}"#
    ));
    assert!(answer.contains("return"), "{answer}");
}

fn key(name: &str, down: bool) -> String {
    format!(r#"{{"type":"key","data":{{"down":{down},"key":{{"type":"qcode","data":"{name}"}}}}}}"#)
}

fn run(program: &str, arguments: &[&str]) {
    let done = Command::new(program).args(arguments).status();
    assert!(
        done.is_ok_and(|status| status.success()),
        "{program} {arguments:?}"
    );
}

#[test]
#[ignore = "takes over the displays"]
fn a_window_shows_on_a_display_without_a_graphics_card() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let on = displays(&session);
    assert!(!on.is_empty(), "no display is on");
    let screens = session.call(|state| state.screens());
    eprintln!("{on:?}\n{screens:?}");
    assert!(screens[0].modes.len() > 3);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let (x, y, ..) = session.place("One");
    let (x, y) = (x as usize, y as usize);
    let photo = Photo::until(0, "the window shows", |photo| {
        photo.pixel(x + 50, y + 50) == RED
    });
    assert_eq!(photo.width as u32, on[0].width);
    assert_eq!(photo.pixel(x + 310, y + 50), BLACK);
    // Only what changed is drawn again, so everything has to be right in every buffer.
    for step in 0..12 {
        session.put("One", 20 * step, 10 * step);
        session.rest();
    }
    Photo::until(0, "the window has moved", |photo| {
        photo.pixel(225, 115) == RED
            && (0..11).all(|step| photo.pixel(20 * step + 2, 10 * step + 2) == BLACK)
    });
    let picture = session.picture(&on[0].name);
    assert_eq!(picture.pixel(225, 115), Some(RED));
}

#[test]
#[ignore = "takes over the displays"]
fn at_rest_the_displays_do_nothing_and_apps_draw_at_the_rate_of_the_display() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.rest();
    app.roundtrip();
    session.quiet(Duration::from_millis(500));
    let (sleeps, stats) = (session.sleeps(), session.stats());
    session.quiet(Duration::from_secs(2));
    assert_eq!(session.sleeps(), sleeps, "something woke it up");
    assert_eq!(session.stats().frames, stats.frames);

    // As fast as it can, for a second. The driver of a virtual display says at once that a picture shows.
    let start = Instant::now();
    let mut color = 0_u8;
    while start.elapsed() < Duration::from_secs(1) {
        app.ask_for_frame("One");
        color = color.wrapping_add(1);
        app.paint("One", [color, 0, 0, 255]);
        let seen = app.count(|seen| matches!(seen, Seen::Frame(_)));
        app.until("the next frame", |app| {
            app.count(|seen| matches!(seen, Seen::Frame(_))) > seen
        });
    }
    let frames = session.stats().frames - stats.frames;
    let rate = u64::from(displays(&session)[0].refresh / 1000);
    eprintln!("{frames} pictures in a second at {rate} Hz");
    assert!(
        frames <= rate + 5 && frames > rate / 3,
        "{frames} pictures at {rate} Hz"
    );
}

#[test]
#[ignore = "takes over the displays"]
fn keys_and_the_mouse_reach_an_app() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    // Devices are found a moment after the start.
    let deadline = Instant::now() + PATIENCE;
    while !app.saw(&Seen::Key(keys::A, true)) {
        assert!(Instant::now() < deadline, "no key arrives");
        send(&[key("a", true), key("a", false)].join(","));
        app.roundtrip();
    }
    app.until("the key comes up", |app| {
        app.saw(&Seen::Key(keys::A, false))
    });
    let before = session.call(|state| state.seat.pointer_location());
    // Not in a corner.
    assert!(before.x > 100.0 && before.y > 100.0, "{before:?}");
    send(
        r#"{"type":"rel","data":{"axis":"x","value":-30}},{"type":"rel","data":{"axis":"y","value":20}}"#,
    );
    wait(&session, "the pointer moves", |session| {
        let now = session.call(|state| state.seat.pointer_location());
        now.x < before.x && now.y > before.y
    });
    let (x, y, ..) = session.place("One");
    // To the window, with the mouse alone.
    wait(&session, "the pointer is over the window", |session| {
        let at = session.call(|state| state.seat.pointer_location());
        let (dx, dy) = (f64::from(x + 50) - at.x, f64::from(y + 50) - at.y);
        if dx.abs() < 40.0 && dy.abs() < 40.0 {
            return true;
        }
        let step = |way: f64| (way / 3.0).clamp(-40.0, 40.0) as i32;
        send(&format!(
            r#"{{"type":"rel","data":{{"axis":"x","value":{}}}}},{{"type":"rel","data":{{"axis":"y","value":{}}}}}"#,
            step(dx),
            step(dy)
        ));
        false
    });
    app.take();
    for down in [true, false] {
        send(&format!(
            r#"{{"type":"btn","data":{{"down":{down},"button":"left"}}}}"#
        ));
    }
    app.until("the click arrives", |app| {
        app.saw(&Seen::Button(LEFT, true)) && app.saw(&Seen::Button(LEFT, false))
    });
}

#[test]
#[ignore = "takes over the displays"]
fn a_layout_that_nobody_confirms_goes_back() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let before = displays(&session);
    let screens = session.call(|state| state.screens());
    let other = *screens[0]
        .modes
        .iter()
        .find(|mode| (mode.width, mode.height) == (1024, 768))
        .expect("another size");
    let mut wanted = before.clone();
    (wanted[0].width, wanted[0].height, wanted[0].refresh) =
        (other.width, other.height, other.refresh);
    let layout = wanted.clone();
    session
        .call(move |state| state.try_displays(layout, Duration::from_secs(2)))
        .unwrap();
    Photo::until(0, "the size changes", |photo| photo.width == 1024);
    assert_eq!(displays(&session), wanted);
    let wide = before[0].width as usize;
    Photo::until(0, "the size is back", |photo| photo.width == wide);
    assert_eq!(displays(&session), before);

    // Nothing at all, which only a trial may do.
    session
        .call(|state| state.try_displays(vec![], Duration::from_secs(2)))
        .unwrap();
    assert!(displays(&session).is_empty());
    wait(&session, "the display is back", |session| {
        displays(session) == before
    });
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 10, 10);
    Photo::until(0, "and works", |photo| photo.pixel(100, 100) == RED);

    // A mode that the display hasn't got is refused, and nothing changes.
    let mut impossible = before.clone();
    impossible[0].width = 1023;
    let error = session
        .call(move |state| state.try_displays(impossible, Duration::from_secs(2)))
        .unwrap_err()
        .to_string();
    assert!(error.contains("can't show 1023"), "{error}");
    assert_eq!(displays(&session), before);
}

#[test]
#[ignore = "takes over the displays"]
fn another_console_and_back() {
    if std::env::var("LIBSEAT_BACKEND").as_deref() != Ok("seatd") {
        eprintln!("Consoles need seatd. Start the machine with --seatd.");
        return;
    }
    let Some(session) = session(|_| {}) else {
        return;
    };
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 10, 10);
    Photo::until(0, "the window shows", |photo| photo.pixel(100, 100) == RED);
    let mine = std::fs::read_to_string("/sys/class/tty/tty0/active").unwrap();
    let console = |number: &str| run("/usr/bin/chvt", &[number]);
    console("5");
    let frames = session.stats().frames;
    // Whoever draws meanwhile gets no answer, and nothing breaks.
    app.paint("One", GREEN);
    app.roundtrip();
    session.quiet(Duration::from_millis(300));
    assert_eq!(session.stats().frames, frames, "it draws for nobody");
    console(mine.trim().trim_start_matches("tty"));
    Photo::until(0, "the session is back", |photo| {
        photo.pixel(100, 100) == GREEN
    });
    let deadline = Instant::now() + PATIENCE;
    while !app.saw(&Seen::Key(keys::B, true)) {
        assert!(Instant::now() < deadline, "the keyboard isn't back");
        send(&[key("b", true), key("b", false)].join(","));
        app.roundtrip();
    }
}

#[test]
#[ignore = "takes over the displays"]
fn displays_of_another_card_come_and_go() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let before = displays(&session);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let card = Pretended::card("second", 2);
    wait(&session, "two more displays are there", |session| {
        displays(session).len() == before.len() + 2
    });
    let on = displays(&session);
    eprintln!("{on:?}");
    assert_eq!(on[0], before[0], "what was there stays where it is");
    // Side by side, and none on top of another.
    let areas = session.call(|state| {
        let outputs = state.displays.outputs();
        outputs
            .map(doma_compositor::displays::geometry)
            .collect::<Vec<_>>()
    });
    for (index, area) in areas.iter().enumerate() {
        assert!(
            areas[..index].iter().all(|other| !area.overlaps(*other)),
            "{areas:?}"
        );
    }
    // Put the window there, and pull the plug.
    let (x, y) = (areas[1].loc.x + 40, areas[1].loc.y + 40);
    session.put("One", x, y);
    session.rest();
    assert_eq!(session.picture(&on[1].name).pixel(100, 100), Some(RED));
    let connector = session
        .call(|state| state.screens())
        .iter()
        .position(|screen| screen.name == on[1].name);
    assert!(connector.is_some());
    // Which of the two it is depends on the kernel's order.
    card.plug(0, false);
    wait(&session, "a display is gone", |session| {
        displays(session).len() == before.len() + 1
    });
    card.plug(0, true);
    wait(&session, "it is back", |session| {
        displays(session).len() == before.len() + 2
    });
    assert_eq!(
        session.place("One"),
        (x, y, 300, 200),
        "the window is back, too"
    );
    // The night light works where the card can do it.
    session.call(|state| state.set_warmth(Some(3400)));
    session.call(|state| state.set_warmth(None));
    drop(card);
    wait(&session, "the card is gone", |session| {
        displays(session).len() == before.len()
    });
    let (x, y, ..) = session.place("One");
    Photo::until(0, "the window is on the first display", |photo| {
        photo.pixel(x as usize + 50, y as usize + 50) == RED
    });
}

#[test]
#[ignore = "takes over the displays"]
fn opengl_shows_the_same_picture() {
    let _card = Pretended::card("drawing", 1);
    let Some(session) = session(|options| options.renderer = Renderer::Gles) else {
        return;
    };
    let gpu = session.call(|state| {
        let backend = state.backend.as_mut().unwrap();
        backend.gpu().map(|gpu| gpu.formats.iter().count())
    });
    eprintln!("Formats for apps: {gpu:?}");
    assert!(
        gpu.is_some_and(|formats| formats > 0),
        "it doesn't draw with OpenGL"
    );
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    for display in displays(&session) {
        session.put("One", display.x + 30, display.y + 40);
        session.rest();
        let picture = session.picture(&display.name);
        assert_eq!(picture.pixel(100, 100), Some(RED));
        assert_eq!(picture.pixel(25, 100), Some(BLACK));
        assert_eq!(picture.pixel(100, 35), Some(BLACK));
    }
    let first = displays(&session).remove(0);
    session.put("One", first.x + 30, first.y + 40);
    session.rest();
    eprintln!("{:?}", session.stats());

    // A window of a desktop inside, drawn by the same kind of renderer.
    let socket = session.socket();
    let inner = Session::with(&["400x300"], |options| {
        options.mode = Mode::Nested;
        options.outer = Some(socket);
    });
    let mut app = inner.app();
    app.window("Inside", (200, 100), GREEN);
    inner.put("Inside", 50, 50);
    wait(&session, "the window inside shows", |session| {
        let found = session.call(|state| {
            let mut windows = state.windows.wm.windows();
            windows
                .find(|info| info.title.starts_with("Doma"))
                .map(|info| info.content)
        });
        let Some(content) = found else {
            return false;
        };
        let picture = session.picture(&first.name);
        let at = |x: i32, y: i32| {
            picture.pixel(
                (content.x - first.x + x) as u32,
                (content.y - first.y + y) as u32,
            )
        };
        at(100, 100) == Some(GREEN) && at(20, 20) == Some(BLACK)
    });
}
