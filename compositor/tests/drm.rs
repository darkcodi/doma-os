//! The compositor on displays that a driver of the kernel shows.
//!
//! These tests take over the displays, so **they run only in a virtual machine**: `doma-small-vm` starts one, and so can the
//! VM test of Nix. Anywhere else they do nothing. What is on the display is checked in the picture that the machine's own
//! display shows, seen from outside.

mod common;
#[path = "vm/lid.rs"]
mod lid;
#[path = "vm/touchpad.rs"]
mod touchpad;

use std::{
    path::Path,
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use common::{app::Seen, *};
use doma_compositor::{
    input::devices::Settings,
    options::{Mode, Options, Renderer},
    seat::{LEFT, RIGHT},
    state::State,
};
use doma_screens::protocol::Display;
use lid::Lid;
use touchpad::{MIDDLE, Mouse, Touchpad};

/// Only a machine that exists for this has this folder.
const OUT: &str = "/out";

/// Everything the compositor has written down, for what nobody can see from outside.
static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Log;

impl std::io::Write for Log {
    fn write(&mut self, words: &[u8]) -> std::io::Result<usize> {
        LOG.lock().unwrap().extend_from_slice(words);
        std::io::stderr().write(words)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How often it has written this.
fn written(words: &str) -> usize {
    let log = LOG.lock().unwrap();
    String::from_utf8_lossy(&log).matches(words).count()
}

/// A session on the displays, or nothing if this isn't the place for it.
fn session(change: impl FnOnce(&mut Options)) -> Option<Session> {
    if std::env::var_os("DOMA_TEST_DISPLAYS").is_none() || !Path::new(OUT).exists() {
        eprintln!("This test needs a virtual machine. Start it with doma-small-vm.");
        return None;
    }
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(|| Log)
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

/// A sum of all colors that leave a pretended card, after everything that the card does to them.
fn sent() -> String {
    use std::io::{BufRead, BufReader};

    let folder = std::fs::read_dir("/sys/kernel/debug/dri").expect("the kernel's own view");
    for card in folder.flatten() {
        let crc = card.path().join("crtc-0/crc");
        // Only pretended cards can do this.
        if std::fs::write(crc.join("control"), "auto").is_err() {
            continue;
        }
        let Ok(file) = std::fs::File::open(crc.join("data")) else {
            continue;
        };
        let line = BufReader::new(file)
            .lines()
            .nth(2)
            .expect("a sum")
            .expect("a sum");
        return line.split_whitespace().last().unwrap().to_owned();
    }
    panic!("no pretended card is on");
}

fn until_sent(wanted: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let now = sent();
        if wanted(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "the colors stay {now}");
    }
}

fn wait(session: &Session, what: &str, mut done: impl FnMut(&Session) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done(session) {
        assert!(Instant::now() < deadline, "waited in vain until {what}");
        std::thread::park_timeout(Duration::from_millis(5));
    }
}

/// Devices come in one after another.
fn settle(session: &Session) {
    let mut before = 0;
    wait(session, "all is settled", |session| {
        session.quiet(Duration::from_millis(500));
        let now = session.sleeps();
        let settled = now <= before + 1;
        before = now;
        settled
    });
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
    assert_eq!(photo.pixel(x + 310, y + 50), DESK);
    // Only what changed is drawn again, so everything has to be right in every buffer.
    for step in 0..12 {
        session.put("One", 20 * step, 10 * step);
        session.rest();
    }
    Photo::until(0, "the window has moved", |photo| {
        photo.pixel(225, 115) == RED
            && (0..11).all(|step| photo.pixel(20 * step + 2, 10 * step + 2) == DESK)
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
    settle(&session);
    let stats = session.stats();
    // It goes back to sleep after it has answered.
    session.quiet(Duration::from_millis(100));
    let sleeps = session.sleeps();
    session.quiet(Duration::from_secs(2));
    assert_eq!(session.sleeps(), sleeps, "something woke it up");
    assert_eq!(session.stats().frames, stats.frames);

    // As fast as it can, for a second. The driver of a virtual display says at once that a picture shows.
    let start = Instant::now();
    let mut color = 0_u8;
    while start.elapsed() < Duration::from_secs(1) {
        let seen = app.count(|seen| matches!(seen, Seen::Frame(_)));
        app.ask_for_frame("One");
        color = color.wrapping_add(1);
        app.paint("One", [color, 0, 0, 255]);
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

/// Of all scrolling that has arrived, how far down it goes.
fn scrolled(app: &app::App) -> f64 {
    let all = std::cell::Cell::new(0.0);
    app.count(|seen| {
        if let Seen::Scroll(_, down) = seen {
            all.set(all.get() + down);
        }
        false
    });
    all.get()
}

#[test]
#[ignore = "takes over the displays"]
fn a_touchpad_scrolls_like_paper_and_takes_taps_unless_somebody_wants_it_otherwise() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let mut touchpad = Touchpad::plug_in();
    wait(&session, "the touchpad is there", |_| {
        written(&format!("{} is there", touchpad::NAME)) > 0
    });
    let (x, y, ..) = session.place("One");
    session.call(move |state| state.input(motion(f64::from(x + 100), f64::from(y + 100))));

    touchpad.tap();
    app.until("the tap is a click", |app| {
        app.saw(&Seen::Button(LEFT, true)) && app.saw(&Seen::Button(LEFT, false))
    });
    touchpad.push_up();
    app.until("the paper moves up", |app| scrolled(app) > 20.0);

    let settings = Settings {
        tap: false,
        page_follows_fingers: false,
        ..Settings::default()
    };
    session.call(move |state| state.set_devices(&settings));
    session.rest();
    app.take();
    touchpad.tap();
    touchpad.push_up();
    app.until("the view moves up", |app| scrolled(app) < -20.0);
    assert!(!app.saw(&Seen::Button(LEFT, true)), "a tap still clicks");
}

#[test]
#[ignore = "takes over the displays"]
fn a_trackpoint_has_its_own_speed_and_a_middle_button_that_scrolls() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let stick = Mouse::stick();
    wait(&session, "the TrackPoint is there", |_| {
        written(&format!("{} is there", Mouse::STICK)) > 0
    });
    let (x, y, ..) = session.place("One");
    let middle = (f64::from(x + 100), f64::from(y + 100));
    session.call(move |state| state.input(motion(middle.0, middle.1)));
    session.rest();
    app.take();

    // Held, the middle button scrolls. Pressed for a moment, it is a button.
    stick.press(MIDDLE, true);
    stick.push(0, 200);
    app.until("holding and pushing scrolls", |app| scrolled(app) > 20.0);
    stick.press(MIDDLE, false);
    assert!(!app.saw(&Seen::Button(MIDDLE.into(), true)));
    stick.press(MIDDLE, true);
    stick.press(MIDDLE, false);
    app.until("a short press is a click", |app| {
        app.saw(&Seen::Button(MIDDLE.into(), true))
    });

    let only_a_button = Settings {
        trackpoint_scrolls: false,
        ..Settings::default()
    };
    session.call(move |state| state.set_devices(&only_a_button));
    app.take();
    stick.press(MIDDLE, true);
    app.until("it is a button at once", |app| {
        app.saw(&Seen::Button(MIDDLE.into(), true))
    });
    stick.press(MIDDLE, false);

    // The same push goes further, and the speed of the mouse has nothing to do with it.
    let mut pushed = |settings: Settings| {
        session.call(move |state| {
            state.set_devices(&settings);
            state.input(motion(middle.0, middle.1));
        });
        session.rest();
        app.take();
        stick.push(40, 0);
        app.roundtrip();
        let mut far = middle.0;
        app.take().into_iter().for_each(|seen| {
            if let Seen::PointerMove(x, _) = seen {
                far = x;
            }
        });
        far
    };
    let speed = |trackpoint_speed, mouse_speed| Settings {
        trackpoint_speed,
        mouse_speed,
        ..Settings::default()
    };
    let (slow, fast) = (pushed(speed(-10, 10)), pushed(speed(10, -10)));
    assert!(fast > slow + 10.0, "slow {slow}, fast {fast}");
    let off = Settings {
        trackpoint: false,
        ..Settings::default()
    };
    session.call(move |state| state.set_devices(&off));
    app.take();
    stick.press(touchpad::LEFT, true);
    stick.press(touchpad::LEFT, false);
    let quiet = app.hears_nothing_for(Duration::from_millis(300));
    assert!(quiet, "it still clicks");
}

/// With `/dev/uinput`, a program could click by itself where a click signs somebody in.
#[test]
#[ignore = "takes over the displays"]
fn a_mouse_that_a_program_has_made_answers_no_question_about_a_passkey() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let mut part = app::App::connect(&session.shell_socket());
    part.window("keys-desk", (300, 200), RED);
    session.rest();
    session.put("One", 0, 0);
    session.put("keys-desk", 400, 0);
    let mouse = Mouse::plug_in();
    wait(&session, "the mouse is there", |_| {
        written(&format!("{} is there", Mouse::NAME)) > 0
    });
    let click = |name: &str| {
        let (x, y, ..) = session.place(name);
        let middle = (f64::from(x + 100), f64::from(y + 100));
        session.call(move |state| state.input(motion(middle.0, middle.1)));
        session.rest();
        mouse.press(touchpad::LEFT, true);
        mouse.press(touchpad::LEFT, false);
    };
    click("keys-desk");
    click("One");
    let pressed = Seen::Button(touchpad::LEFT.into(), true);
    app.until("it clicks everywhere else", |app| app.saw(&pressed));
    part.roundtrip();
    assert!(!part.saw(&pressed), "a program has said yes");
}

#[test]
#[ignore = "takes over the displays"]
fn a_touchpad_rests_beside_a_mouse_and_not_beside_a_trackpoint() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let mut touchpad = Touchpad::plug_in();
    let _stick = Mouse::stick();
    let there = |name: &str| written(&format!("{name} is there"));
    wait(&session, "both are there", |_| {
        there(touchpad::NAME) > 0 && there(Mouse::STICK) > 0
    });
    let (x, y, ..) = session.place("One");
    session.call(move |state| state.input(motion(f64::from(x + 100), f64::from(y + 100))));
    let settings = Settings {
        touchpad_off_with_mouse: true,
        two_finger_press: true,
        left_handed: true,
        ..Settings::default()
    };
    session.call(move |state| state.set_devices(&settings));
    session.rest();
    app.take();
    touchpad.tap();
    app.until("a TrackPoint is no mouse", |app| {
        app.saw(&Seen::Button(LEFT, true))
    });
    // It has no buttons that could change places, so that is the same for somebody who is left-handed.
    app.take();
    touchpad.click(&[(40, 25), (60, 25)]);
    app.until("two fingers press it", |app| {
        app.saw(&Seen::Button(RIGHT, true)) && app.saw(&Seen::Button(RIGHT, false))
    });
    touchpad.click(&[(80, 55)]);
    app.until("one finger presses the corner", |app| {
        app.saw(&Seen::Button(LEFT, true))
    });

    let mouse = Mouse::plug_in();
    wait(&session, "the mouse is there", |_| there(Mouse::NAME) > 0);
    session.rest();
    app.take();
    // A keyboard that says it is a mouse, too, never does that.
    touchpad.tap();
    app.until("nobody has used the mouse yet", |app| {
        app.saw(&Seen::Button(LEFT, true))
    });
    mouse.press(touchpad::LEFT, true);
    mouse.press(touchpad::LEFT, false);
    app.until("the mouse is left-handed", |app| {
        app.saw(&Seen::Button(RIGHT, true))
    });
    session.rest();
    app.take();
    touchpad.tap();
    mouse.turn_wheel(-1);
    app.until("the wheel turns", |app| scrolled(app) > 0.0);
    assert!(!app.saw(&Seen::Button(LEFT, true)), "the touchpad taps");

    drop(mouse);
    wait(&session, "the mouse is gone", |_| {
        written(&format!("{} is gone", Mouse::NAME)) > 0
    });
    session.rest();
    app.take();
    touchpad.tap();
    app.until("it is needed again", |app| {
        app.saw(&Seen::Button(LEFT, true))
    });

    // Both are turned off, and nothing else moves the pointer.
    let nothing = Settings {
        touchpad: false,
        trackpoint: false,
        ..Settings::default()
    };
    session.call(move |state| state.set_devices(&nothing));
    session.rest();
    app.take();
    touchpad.tap();
    app.until("the last one stays on", |app| {
        app.saw(&Seen::Button(LEFT, true))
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

/// The greeter goes and the session comes. In between, nobody draws.
#[test]
#[ignore = "takes over the displays"]
fn no_display_goes_dark_between_two_programs() {
    let ground = |color: [u8; 4]| {
        let [red, green, blue, _] = color.map(|part| f32::from(part) / 255.0);
        move |options: &mut Options| {
            options.backdrop = [red, green, blue];
            options.whole_within = Duration::from_secs(2);
        }
    };
    // Somebody has to keep the card open, or the kernel shows its console (`nix/modules/splash.nix`).
    let _open = std::fs::File::open("/dev/dri/renderD128");
    let Some(first) = session(ground(RED)) else {
        return;
    };
    let is =
        |color| move |photo: &Photo| photo.pixel(5, 5) == color && photo.pixel(900, 700) == color;
    Photo::until(0, "the first one shows its ground", is(RED));
    drop(first);
    let photo = Photo::take(0);
    assert_eq!(photo.pixel(900, 700), RED, "its picture went with it");

    let begin = Instant::now();
    let second = session(ground(GREEN)).unwrap();
    // Nothing of its desktop is there, so it waits. That it waits for a while only is what the next picture shows.
    let photo = Photo::take(0);
    if begin.elapsed() < Duration::from_secs(2) {
        assert_eq!(photo.pixel(900, 700), RED, "it shows an empty desktop");
    }
    Photo::until(0, "the second one shows what it has", is(GREEN));
    assert_eq!(written("The displays are set up from nothing"), 0);
    drop(second);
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

/// The machine goes to sleep as deeply as it can without being switched off, and the kernel wakes it after a second.
fn sleep() {
    sleep_until("core");
}

/// As when a driver refuses: all devices go to sleep and come back, but the machine itself never slept.
fn sleep_in_vain() {
    sleep_until("devices");
}

/// The kernel goes that far and then back.
fn sleep_until(step: &str) {
    let write = |path: &str, words: &str| std::fs::write(path, words).expect(path);
    write("/sys/module/suspend/parameters/pm_test_delay", "1");
    write("/sys/power/pm_test", step);
    write("/sys/power/mem_sleep", "deep");
    // Returns when the machine is awake again.
    write("/sys/power/state", "mem");
}

#[test]
#[ignore = "takes over the displays"]
fn after_sleeping_everything_is_there_and_nothing_stays_busy() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let before = displays(&session);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 10, 10);
    Photo::until(0, "the window shows", |photo| photo.pixel(100, 100) == RED);
    for (night, color) in [(1, GREEN), (2, RED)] {
        // Asleep in the middle of drawing, as when somebody closes the lid while a video plays.
        app.paint("One", BLUE);
        sleep();
        wait(&session, "it knows that it has slept", |_| {
            written("The computer is awake again") == night
        });
        assert_eq!(displays(&session), before);
        app.paint("One", color);
        Photo::until(0, "windows go on", |photo| photo.pixel(100, 100) == color);
        app.take();
        let deadline = Instant::now() + PATIENCE;
        while !app.saw(&Seen::Key(keys::B, true)) {
            assert!(Instant::now() < deadline, "the keyboard isn't back");
            send(&[key("b", true), key("b", false)].join(","));
            app.roundtrip();
        }
    }
    session.rest();
    session.quiet(Duration::from_millis(500));
    let sleeps = session.sleeps();
    session.quiet(Duration::from_secs(1));
    assert_eq!(session.sleeps(), sleeps, "something keeps it awake");

    // Nobody has locked it before. So it is the first thing that happens after waking up.
    session.call(|state| state.lock_after_sleep(true));
    assert!(!session.call(|state| state.is_covered()));
    sleep();
    wait(&session, "it is locked", |session| {
        session.call(|state| state.is_covered())
    });
    Photo::until(0, "nothing of it shows", |photo| {
        photo.pixel(100, 100) == DESK
    });
}

/// The power button says `KEY_WAKEUP` then, although nobody has touched it.
#[test]
#[ignore = "takes over the displays"]
fn after_a_sleep_that_failed_it_stays_locked_and_the_displays_stay_off() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    wait(&session, "there is a power button", |_| {
        written("Power Button is there") == 1
    });
    let minutes = |minutes: u64| Duration::from_secs(60 * minutes);
    session.call(move |state| {
        state.set_away_times(doma_compositor::away::Times {
            password: Some(minutes(10)),
            displays_off: Some(minutes(15)),
            ..Default::default()
        });
        state.pass_time(minutes(15));
    });
    wait(&session, "no display has a signal", |_| lit() == 0);
    for _ in 0..2 {
        sleep_in_vain();
        session.rest();
        session.quiet(Duration::from_millis(500));
        assert_eq!(written("The computer is awake again"), 0, "it has slept");
        assert!(session.call(|state| state.displays_are_off()));
        assert_eq!(lit(), 0);
        assert!(session.call(|state| state.is_covered()));
    }
    // A real key still does it.
    send(&[key("b", true), key("b", false)].join(","));
    wait(&session, "every display has a signal again", |_| lit() == 1);
    assert!(session.call(|state| state.is_covered()));
}

/// How many displays get a signal, as the kernel says.
fn lit() -> usize {
    let all = std::fs::read_dir("/sys/class/drm").expect("the kernel's own view");
    let is_lit = |connector: &std::fs::DirEntry| {
        let enabled = std::fs::read_to_string(connector.path().join("enabled"));
        enabled.is_ok_and(|enabled| enabled.trim() == "enabled")
    };
    all.flatten().filter(is_lit).count()
}

/// Off means that the kernel sends nothing any more, on every card. Everything is back with the first key, which does nothing
/// else, also if somebody has plugged in a display or the computer has slept in between.
#[test]
#[ignore = "takes over the displays"]
fn displays_go_off_when_nobody_is_there_and_come_back_with_a_key() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let second = Pretended::card("beside", 1);
    wait(&session, "there are two displays", |session| {
        displays(session).len() == 2
    });
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    session.put("One", 10, 10);
    session.click(60.0, 60.0);
    Photo::until(0, "the window shows", |photo| photo.pixel(100, 100) == RED);
    wait(&session, "both have a signal", |_| lit() == 2);
    let before = displays(&session);
    let place = session.place("One");
    let leave_alone = |minutes: u64| {
        session.call(move |state| {
            state.set_away_times(doma_compositor::away::Times {
                displays_off: Some(Duration::from_secs(15 * 60)),
                ..Default::default()
            });
            state.pass_time(Duration::from_secs(60 * minutes));
        });
    };
    let comes_back = |session: &Session, app: &mut app::App, displays: usize| {
        app.take();
        let begun = Instant::now();
        send(&[key("b", true), key("b", false)].join(","));
        wait(session, "every display has a signal again", |_| {
            lit() == displays
        });
        eprintln!("They came back after {:?}", begun.elapsed());
        app.roundtrip();
        assert!(!app.saw(&Seen::Key(keys::B, true)), "an app got the key");
    };

    leave_alone(14);
    assert_eq!(lit(), 2);
    leave_alone(1);
    wait(&session, "no display has a signal", |_| lit() == 0);
    assert_eq!(displays(&session), before, "the layout stays");
    // An app that goes on drawing wakes nothing, and the thread sleeps.
    app.paint("One", GREEN);
    session.rest();
    session.quiet(Duration::from_millis(500));
    let sleeps = session.sleeps();
    session.quiet(Duration::from_secs(1));
    assert_eq!(session.sleeps(), sleeps, "something keeps it awake");
    assert_eq!(lit(), 0);
    comes_back(&session, &mut app, 2);
    Photo::until(0, "what was drawn meanwhile shows", |photo| {
        photo.pixel(100, 100) == GREEN
    });
    app.roundtrip();
    assert_eq!(session.place("One"), place);

    // A display is pulled out and plugged in while they are off, as some do by themselves when they get no signal.
    leave_alone(15);
    wait(&session, "no display has a signal", |_| lit() == 0);
    second.plug(0, false);
    wait(&session, "it is gone", |session| {
        displays(session).len() == 1
    });
    second.plug(0, true);
    wait(&session, "it is back", |session| {
        displays(session).len() == 2
    });
    session.rest();
    assert_eq!(lit(), 0, "nobody has touched anything");
    comes_back(&session, &mut app, 2);
    assert_eq!(displays(&session), before);

    // The computer sleeps meanwhile. Whoever wakes it wants to see something.
    leave_alone(15);
    wait(&session, "no display has a signal", |_| lit() == 0);
    sleep();
    wait(&session, "they are on after sleeping", |_| lit() == 2);
    app.paint("One", BLUE);
    Photo::until(0, "windows go on", |photo| photo.pixel(100, 100) == BLUE);
}

/// In its dock, a laptop goes on with a closed lid, whatever is plugged in and out then.
#[test]
#[ignore = "takes over the displays"]
fn a_closed_lid_leaves_the_other_displays_as_they_are() {
    let Some(session) = session(|_| {}) else {
        return;
    };
    let mut lid = Lid::plug_in();
    wait(&session, "the lid is there", |_| {
        written(&format!("{} is there", lid::NAME)) > 0
    });
    let first = displays(&session);
    let card = Pretended::card("dock", 1);
    let count = |session: &Session| displays(session).len();
    wait(&session, "the dock is there", |it| count(it) > first.len());
    let docked = displays(&session);
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    let x = docked.last().unwrap().x + 40;
    session.put("One", x, 40);

    lid.close(true);
    wait(&session, "somebody hears of the lid", |_| {
        written("The lid is closed") > 0
    });
    session.rest();
    assert_eq!(displays(&session), docked);
    assert!(!session.call(|state| state.displays_are_off()));
    card.plug(0, false);
    wait(&session, "the dock is gone", |it| count(it) == first.len());
    card.plug(0, true);
    wait(&session, "the dock is back", |it| *displays(it) == docked);
    assert_eq!(session.place("One"), (x, 40, 300, 200));

    lid.close(false);
    wait(&session, "it is open again", |_| {
        written("The lid is open") > 0
    });
    assert_eq!(displays(&session), docked);
    drop(card);
    wait(&session, "the dock is gone for good", |it| {
        displays(it) == first
    });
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
    // The night light changes what the card sends out, and nothing else.
    let picture = session.picture(&on[1].name);
    let ordinary = sent();
    session.call(|state| state.set_warmth(Some(3400)));
    let warm = until_sent(|now| now != ordinary);
    assert_eq!(session.picture(&on[1].name), picture);
    session.call(|state| state.set_warmth(None));
    let after = until_sent(|now| now != warm);
    assert_eq!(after, ordinary);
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
        let file = format!("{OUT}/{}.png", display.name);
        picture.save(Path::new(&file)).unwrap();
        let photo = format!("{file}.ppm");
        ask(&format!(
            r#"{{"execute":"screendump","arguments":{{"filename":"{photo}","device":"card0","head":0}}}}"#
        ));
        assert_eq!(picture.pixel(100, 100), Some(RED));
        assert_eq!(picture.pixel(25, 100), Some(DESK));
        assert_eq!(picture.pixel(100, 35), Some(DESK));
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
        at(100, 100) == Some(GREEN) && at(20, 20) == Some(DESK)
    });
}

/// Needs `--cards 2`, and does nothing with one.
#[test]
#[ignore = "takes over the displays"]
fn two_cards_show_one_desktop() {
    for renderer in [Renderer::Pixman, Renderer::Gles] {
        let Some(session) = session(|options| options.renderer = renderer) else {
            return;
        };
        let on = displays(&session);
        if on.len() < 2 {
            eprintln!("There is only one display.");
            return;
        }
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        // Half of it on each display.
        let edge = on[1].x;
        assert_eq!((on[0].x, on[0].y, on[1].y), (0, 0, 0), "{on:?}");
        session.put("One", edge - 150, 100);
        let (left, right) = ((edge - 100) as usize, 100);
        Photo::until(0, "the left half shows", |photo| {
            photo.pixel(left, 200) == RED && photo.pixel(left - 100, 200) == DESK
        });
        Photo::until(1, "the right half shows", |photo| {
            photo.pixel(right, 200) == RED && photo.pixel(right + 100, 200) == DESK
        });
        app.paint("One", GREEN);
        Photo::until(0, "the left half changes", |photo| {
            photo.pixel(left, 200) == GREEN
        });
        Photo::until(1, "the right half changes", |photo| {
            photo.pixel(right, 200) == GREEN
        });
    }
}

/// Needs `--cards 2`, and does nothing with one.
#[test]
#[ignore = "takes over the displays"]
fn two_cards_show_the_same_picture() {
    use doma_profile::Projection::*;

    for renderer in [Renderer::Pixman, Renderer::Gles] {
        let Some(session) = session(|options| options.renderer = renderer) else {
            return;
        };
        let before = displays(&session);
        if before.len() < 2 {
            eprintln!("There is only one display.");
            return;
        }
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 100, 100);
        session.call(|state| state.project(Duplicate)).unwrap();
        assert_eq!(displays(&session), before[..1]);
        for card in [0, 1] {
            Photo::until(card, "both show the window", |photo| {
                photo.pixel(110, 200) == RED && photo.pixel(90, 200) == DESK
            });
        }
        app.paint("One", GREEN);
        for card in [0, 1] {
            Photo::until(card, "both show what is new", |photo| {
                photo.pixel(110, 200) == GREEN
            });
        }
        session.rest();
        settle(&session);
        let frames = session.stats().frames;
        // It goes back to sleep after it has answered.
        session.quiet(Duration::from_millis(100));
        let sleeps = session.sleeps();
        session.quiet(Duration::from_secs(1));
        assert_eq!(session.sleeps(), sleeps, "something woke it up");
        assert_eq!(session.stats().frames, frames);

        // The second one stands upright, so the picture has to fit: 800 of 1280 pixels, with black above and below.
        let upright: Vec<Display> = before.clone();
        session
            .call(move |state| {
                let displays = upright.into_iter().enumerate();
                let displays = displays.map(|(index, display)| Display {
                    rotation: if index == 1 { 90 } else { 0 },
                    ..display
                });
                state.prefer_displays(displays.collect(), vec![], None)
            })
            .unwrap();
        // Turned right, what is left on the desktop is above on the panel.
        let photo = Photo::until(1, "it shows upright", |photo| {
            photo.pixel(100, 400) == [0, 0, 0, 255] && photo.pixel(1180, 400) == [0, 0, 0, 255]
        });
        let green = |photo: &Photo| {
            let all = photo.pixels.as_chunks::<3>().0.iter();
            all.filter(|pixel| **pixel == GREEN[..3]).count()
        };
        let (shown, whole) = (green(&photo), 300 * 200 * 25 / 64);
        assert!(shown.abs_diff(whole) < whole / 10, "{shown} of {whole}");

        session.call(|state| state.project(OnlySecond)).unwrap();
        assert_eq!(displays(&session).len(), 1);
        assert_eq!(displays(&session)[0].name, before[1].name);
        session.call(|state| state.project(Extend)).unwrap();
        assert_eq!(displays(&session).len(), 2);
        assert_eq!(displays(&session)[0].name, before[0].name);
    }
}

#[test]
#[ignore = "takes over the displays"]
fn whoever_unplugs_the_only_display_that_is_on_goes_on_with_the_other_one() {
    use doma_profile::Projection::*;

    let Some(session) = session(|_| {}) else {
        return;
    };
    let first = displays(&session);
    let card = Pretended::card("beam", 1);
    wait(&session, "the projector is there", |it| {
        displays(it).len() == first.len() + 1
    });
    let mut app = session.app();
    app.window("One", (300, 200), RED);
    for show in [OnlySecond, Duplicate] {
        session.call(move |state| state.project(show)).unwrap();
        let now = displays(&session);
        session.rest();
        card.plug(0, false);
        wait(&session, "the first one goes on alone", |it| {
            displays(it) == first && it.call(|state| state.displays.copies().count()) == 0
        });
        Photo::until(0, "it shows the window", |photo| {
            photo
                .pixels
                .as_chunks::<3>()
                .0
                .contains(&[RED[0], RED[1], RED[2]])
        });
        card.plug(0, true);
        wait(&session, "all is as before", |it| {
            it.call(State::projection) == Some(show) && displays(it) == now
        });
    }
    // The same while somebody is asked whether it stays, on the display that they pull out.
    let minute = Duration::from_secs(60);
    session
        .call(move |state| state.try_projection(OnlySecond, minute))
        .unwrap();
    card.plug(0, false);
    wait(&session, "the first one is on again", |it| {
        displays(it) == first
    });
    session.call(State::drop_displays).unwrap();
    assert_eq!(displays(&session), first);
    card.plug(0, true);
    wait(&session, "what was tried is forgotten", |it| {
        it.call(State::projection) == Some(Duplicate) && displays(it) == first
    });
}
