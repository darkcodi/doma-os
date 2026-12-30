//! The permission service asks over a bus, and the owner clicks.

use super::*;
use doma_bus::{AskProxy, PERMISSIONS};
use doma_changes::fake_bus::TestBus;
use doma_permissions::{Answer, FirstStart, From, Kind, Level, Question, Request};
use std::sync::mpsc::{Receiver, channel};

type Said = Receiver<(usize, String)>;

/// The harness looks for mistakes in the layout at every scale after each step.
fn open(bus: &TestBus) -> Harness<Ask> {
    at(bus, 1.0)
}

fn at(bus: &TestBus, scale: f32) -> Harness<Ask> {
    let address = bus.address().to_owned();
    Harness::with(
        APP,
        scale,
        serde_json::Value::Null,
        Vec::new(),
        move |start, cx| {
            let mut app = Ask::on(Some(address.clone()), start, cx);
            app.queue = Queue::new(Some("/home/ana".into()));
            app
        },
    )
}

fn question(name: &str, icon: &str, request: Request) -> Question {
    Question {
        app: name.to_lowercase(),
        name: name.into(),
        icon: icon.into(),
        request,
    }
}

fn sea(change: bool) -> Question {
    let path = "~/Pictures/sea.png".into();
    let request = Request::File {
        path,
        is_folder: false,
        change,
    };
    question("GIMP", "gimp", request)
}

fn internet(name: &str) -> Request {
    Request::Internet {
        name: Some(name.into()),
        ip: None,
        port: Some(443),
    }
}

/// Asks as the service would, all at once, and hands out the answers as they come. The number says whose it is.
fn service(bus: &TestBus, asks: Vec<Result<Question, FirstStart>>) -> Said {
    let (say, said) = channel();
    let address = bus.address().to_owned();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        runtime.expect("a runtime").block_on(async move {
            let builder =
                zbus::connection::Builder::address(address.as_str()).name(PERMISSIONS.bus);
            let connection = builder.build().await.expect("a connection");
            let mut asking = tokio::task::JoinSet::new();
            for (at, ask) in asks.into_iter().enumerate() {
                let proxy = AskProxy::new(&connection).await.expect("a proxy");
                asking.spawn(async move {
                    let text = match &ask {
                        Ok(question) => serde_json::to_string(question),
                        Err(first) => serde_json::to_string(first),
                    };
                    let text = text.expect("JSON");
                    // The program may still be on its way to the bus.
                    loop {
                        let answer = match &ask {
                            Ok(_) => proxy.ask(&text).await,
                            Err(_) => proxy.first_start(&text).await,
                        };
                        match answer {
                            Ok(answer) => return (at, answer),
                            Err(_) => tokio::task::yield_now().await,
                        }
                    }
                });
            }
            while let Some(Ok(answer)) = asking.join_next().await {
                let _ = say.send(answer);
            }
        });
    });
    said
}

fn next(said: &Said) -> Answer {
    let answer = said.recv_timeout(Duration::from_secs(20));
    serde_json::from_str(&answer.expect("an answer within 20 seconds").1).expect("an answer")
}

fn shows(app: &mut Harness<Ask>) {
    app.wait_until("a question", |app| app.has("ask.text"));
}

/// Opens a question, waits until it can be answered, and does something with it.
fn ask(question: Question, act: impl FnOnce(&mut Harness<Ask>)) -> Answer {
    let bus = TestBus::start();
    let mut app = open(&bus);
    let said = service(&bus, vec![Ok(question)]);
    shows(&mut app);
    app.pass(LOOK_FIRST);
    act(&mut app);
    next(&said)
}

fn yes() -> Answer {
    Answer {
        allow: true,
        ..Answer::default()
    }
}

#[test]
fn it_stands_above_everything_and_has_the_keyboard() {
    let bus = TestBus::start();
    let mut app = open(&bus);
    assert!(app.windows().is_empty(), "nobody asks, so nothing shows");
    let _said = service(&bus, vec![Ok(sea(false))]);
    shows(&mut app);
    let kind = app.windows()[0].kind.clone();
    let doma_toolkit::Kind::Bar(bar) = kind else {
        panic!("a window of its own could be covered: {kind:?}");
    };
    assert_eq!(bar.name, "ask", "the compositor knows it by this name");
    assert_eq!(bar.layer, Layer::Overlay);
    assert_eq!(bar.keyboard, BarKeyboard::Exclusive);
}

#[test]
fn a_file_with_its_boxes() {
    let answer = ask(sea(false), |app| app.press("Return"));
    assert_eq!(answer, yes());
    let answer = ask(sea(false), |app| {
        assert_eq!(
            app.node("ask.text").name,
            "GIMP wants to open sea.png in Pictures."
        );
        app.click("ask.change");
        app.click("ask.until-closed");
        app.click("ask.folder");
    });
    let all = Answer {
        wider: Some("~/Pictures".into()),
        change: true,
        until_closed: true,
        ..yes()
    };
    assert_eq!(answer, all);
    let answer = ask(sea(true), |app| {
        assert_eq!(app.node("ask.change").checked, Some(true));
        app.click("ask.this");
    });
    assert!(answer.change);
    assert_eq!(
        ask(sea(false), |app| app.click("ask.deny")),
        Answer::default()
    );
}

#[test]
fn an_address_goes_as_far_as_was_chosen() {
    let blender = || question("Blender", "blender", internet("download.blender.org"));
    assert_eq!(ask(blender(), |app| app.press("Return")), yes());
    let answer = ask(blender(), |app| {
        app.click("ask.reach.1");
        app.press("Return");
    });
    assert_eq!(answer.wider.as_deref(), Some("*.blender.org"));
    let answer = ask(blender(), |app| {
        app.click("ask.reach.2");
        app.click("ask.allow");
    });
    assert_eq!(answer.wider.as_deref(), Some("*"));
}

#[test]
fn keys_and_clicks_that_were_meant_for_something_else_do_nothing() {
    let bus = TestBus::start();
    let mut app = open(&bus);
    let said = service(&bus, vec![Ok(sea(false))]);
    shows(&mut app);
    let is_off =
        |app: &Harness<Ask>| app.node("ask.this").disabled && app.node("ask.deny").disabled;
    assert!(is_off(&app));
    for key in ["Return", "Space", "Escape", "a"] {
        app.press(key);
    }
    for id in ["ask.this", "ask.deny", CLOSE] {
        app.click(id);
    }
    app.click("ask.change");
    assert_eq!(app.node("ask.change").checked, Some(false));
    // Somebody goes on typing, longer than one waits.
    for _ in 0..8 {
        app.pass(LOOK_FIRST / 2);
        app.press("Return");
        assert!(is_off(&app));
    }
    // Or thinks for a moment before the end of the sentence.
    app.pass(Duration::from_secs(1));
    app.press("Return");
    assert!(is_off(&app));
    // Or goes on clicking, as in a game: the app has put something to click where the button is now.
    for id in ["ask.this", "ask.this", "ask.text", "ask.folder", "ask.this"] {
        for _ in 0..3 {
            app.pass(LOOK_FIRST / 2);
            app.click(id);
            assert!(is_off(&app), "after a click on {id}");
        }
    }
    // Space, too, which presses what has the keyboard.
    for _ in 0..8 {
        app.pass(LOOK_FIRST / 2);
        app.press("Space");
        assert!(is_off(&app));
    }
    assert!(said.try_recv().is_err(), "nothing was answered");
    app.pass(AFTER_KEYS * 2);
    assert!(!is_off(&app));
    app.press("Return");
    assert_eq!(next(&said), yes());
}

#[test]
fn it_waits_again_after_the_lock_screen() {
    let bus = TestBus::start();
    let mut app = open(&bus);
    let said = service(&bus, vec![Ok(sea(false))]);
    shows(&mut app);
    app.pass(LOOK_FIRST);
    let window = app.active_window().to_owned();
    app.leave_window(&window);
    app.activate_window(&window);
    assert!(app.node("ask.this").disabled);
    app.press("Return");
    assert!(said.try_recv().is_err());
    app.pass(AFTER_KEYS * 2);
    app.press("Return");
    assert!(next(&said).allow);
}

#[test]
fn closing_it_is_a_no_for_this_one_time() {
    let close = |act: fn(&mut Harness<Ask>)| {
        let answer = ask(sea(false), act);
        assert!(!answer.allow && answer.once, "{answer:?}");
    };
    close(|app| app.press("Escape"));
    close(|app| app.click(CLOSE));
    close(|app| {
        let window = app.active_window().to_owned();
        app.close(&window);
    });
    close(|app| app.pass(LONGEST));
}

#[test]
fn one_question_after_the_other_each_in_its_own_window() {
    let bus = TestBus::start();
    let mut app = open(&bus);
    let said = service(&bus, vec![Ok(sea(false)), Ok(sea(false))]);
    shows(&mut app);
    app.pass(LOOK_FIRST);
    let first = app.active_window().to_owned();
    app.click("ask.this");
    assert!(next(&said).allow);
    app.wait_until("the second question", |app| {
        app.has("ask.text") && app.active_window() != first
    });
    assert!(
        app.node("ask.this").disabled,
        "the second half of a double-click hits nothing"
    );
    app.click("ask.this");
    app.pass(AFTER_KEYS * 2);
    app.click("ask.deny");
    assert!(!next(&said).allow);
}

#[test]
fn it_ends_when_nobody_needs_it() {
    let bus = TestBus::start();
    let mut app = open(&bus);
    app.pass(STAY / 2);
    let said = service(&bus, vec![Ok(sea(false))]);
    shows(&mut app);
    app.pass(STAY * 2);
    assert!(!app.has_quit(), "the owner may take their time");
    app.click("ask.deny");
    next(&said);
    app.pass(STAY / 2);
    assert!(!app.has_quit());
    app.pass(STAY);
    assert!(app.has_quit());
}

#[test]
fn the_first_start_asks_for_everything_at_once() {
    let first = FirstStart {
        app: "blender".into(),
        name: "Blender".into(),
        icon: "blender".into(),
        levels: Kind::ALL.map(|kind| (kind, kind.at_first())).into(),
        ..FirstStart::default()
    };
    let start = |act: fn(&mut Harness<Ask>)| -> FirstStart {
        let bus = TestBus::start();
        let mut app = open(&bus);
        let said = service(&bus, vec![Err(first.clone())]);
        shows(&mut app);
        assert_eq!(app.node("ask.internet.ask").checked, Some(true));
        assert_eq!(app.node("ask.camera.no").checked, Some(true));
        app.pass(LOOK_FIRST);
        act(&mut app);
        let answer = said.recv_timeout(Duration::from_secs(20));
        serde_json::from_str(&answer.expect("an answer").1).expect("a first start")
    };
    let careful = start(|app| app.press("Return"));
    assert!(careful.start);
    assert_eq!(careful.levels, first.levels);
    let other = start(|app| {
        app.click("ask.internet.yes");
        app.click("ask.screen.no");
        assert_eq!(app.node("ask.internet.ask").checked, Some(false));
        app.click("ask.start");
    });
    assert_eq!(other.levels[&Kind::Internet], Level::Yes);
    assert_eq!(other.levels[&Kind::Screen], Level::No);
    for act in [
        |app: &mut Harness<Ask>| app.click("ask.cancel"),
        |app: &mut Harness<Ask>| app.press("Escape"),
        |app: &mut Harness<Ask>| app.click(CLOSE),
    ] {
        assert!(!start(act).start);
    }
}

/// As the tests of whole systems do it, and everybody who goes by what looks as if it could be clicked.
#[test]
fn whatever_can_be_chosen_counts() {
    let first = FirstStart {
        app: "probe".into(),
        name: "Probe".into(),
        ..FirstStart::default()
    };
    let bus = TestBus::start();
    let mut app = open(&bus);
    let said = service(&bus, vec![Err(first)]);
    shows(&mut app);
    for button in ["ask.home.ask", "ask.start"] {
        while app.node(button).disabled {
            app.pass(LOOK_FIRST / 10);
        }
        app.click(button);
    }
    let answer = said
        .recv_timeout(Duration::from_secs(20))
        .expect("an answer");
    let answer: FirstStart = serde_json::from_str(&answer.1).expect("a first start");
    assert_eq!(answer.levels[&Kind::Home], Level::Ask);
}

/// Every kind of question, with ordinary names or with the longest and strangest ones.
fn all(strange: bool) -> Vec<(&'static str, Question)> {
    let pick = |plain: &str, odd: String| if strange { odd } else { plain.to_owned() };
    let wide = "W".repeat(255);
    let app = |plain: &str| pick(plain, wide.clone());
    let program = |from, plain: &str| Request::Program {
        program: pick("ffmpeg", wide.clone()),
        from,
        command: pick(
            plain,
            format!("bash -c '{}'\nrm -rf ~", "curl;W".repeat(900)),
        ),
    };
    let open = |with: &str, plain: &str, odd: String| Request::Open {
        with: with.to_lowercase(),
        name: app(with),
        target: pick(plain, odd),
    };
    let file = |path: &str, is_folder| Request::File {
        path: pick(path, format!("~/{wide}/{wide}/\u{202e}{wide}.png")),
        is_folder,
        change: strange,
    };
    let host = pick(
        "extensions.blender.org",
        format!("{}{}.org", "a.".repeat(90), "w".repeat(63)),
    );
    let ip = "192.168.1.20".parse().ok();
    let ask = |name: &str, icon: &str, request| question(&app(name), icon, request);
    vec![
        (
            "file",
            ask("GIMP", "gimp", file("~/Pictures/sea.png", false)),
        ),
        ("folder", ask("GIMP", "gimp", file("~/Pictures", true))),
        (
            "folder-far",
            ask(
                "GIMP",
                "gimp",
                file("/run/media/ana/STICK/DCIM/100CANON/IMG_1.jpg", false),
            ),
        ),
        (
            "home",
            ask(
                "GIMP",
                "gimp",
                Request::File {
                    path: "~".into(),
                    is_folder: true,
                    change: false,
                },
            ),
        ),
        ("internet", ask("Blender", "blender", internet(&host))),
        (
            "internet-number",
            ask(
                "Blender",
                "blender",
                Request::Internet {
                    name: None,
                    ip: "203.0.113.7".parse().ok(),
                    port: None,
                },
            ),
        ),
        (
            "home-device",
            ask(
                "Kdenlive",
                "kdenlive",
                Request::Home {
                    name: Some(pick("printer.local", host.clone())),
                    ip,
                    port: None,
                },
            ),
        ),
        (
            "program-own",
            ask(
                "Kdenlive",
                "kdenlive",
                program(From::App, "ffmpeg -i holiday.mp4 -vf scale=1920:-2 out.mp4"),
            ),
        ),
        (
            "program-yours",
            ask(
                "Kdenlive",
                "kdenlive",
                program(
                    From::YourApps,
                    "ffmpeg -i holiday.mp4 -vf scale=1920:-2 out.mp4",
                ),
            ),
        ),
        (
            "link",
            ask(
                "Telegram",
                "telegram",
                open(
                    "Firefox",
                    "https://doma.example/docs?from=telegram",
                    format!("https://{wide}@{host}/{wide}"),
                ),
            ),
        ),
        (
            "file-other-app",
            ask(
                "Telegram",
                "telegram",
                open("GIMP", "~/Downloads/sea.png", format!("~/{wide}/{wide}")),
            ),
        ),
        ("camera", ask("OBS Studio", "obs", Request::Camera)),
        (
            "microphone",
            ask("Audacity", "audacity", Request::Microphone),
        ),
        (
            "clipboard",
            ask("KeePassXC", "keepassxc", Request::Clipboard),
        ),
    ]
}

/// Shows each question. Harness and its review complain about everything that is cut off or lies over something else. With
/// `DOMA_PICTURES=folder` and `DOMA_SCALE=2`, it saves the pictures.
fn show(strange: bool) {
    let folder = std::env::var_os("DOMA_PICTURES");
    let scale = std::env::var("DOMA_SCALE")
        .ok()
        .and_then(|scale| scale.parse().ok());
    let questions = all(strange);
    for (name, question) in questions {
        let bus = TestBus::start();
        let mut app = at(&bus, scale.unwrap_or(1.0));
        let _said = service(&bus, vec![Ok(question)]);
        shows(&mut app);
        app.pass(LOOK_FIRST);
        app.wait_until("its icon", |app| {
            app.node("ask.text").name.contains("wants to")
        });
        let window = app.active_window().to_owned();
        let (width, height) = app.size_of(&window);
        assert!(
            width == 438.0 && height < 480.0,
            "{name}: {width} x {height}"
        );
        for id in ["ask.deny", CLOSE] {
            let bounds = app.node(id).bounds;
            let is_inside = bounds.x >= 0.0
                && bounds.x + bounds.width <= f64::from(width)
                && bounds.y + bounds.height <= f64::from(height);
            assert!(is_inside, "{name}, {id}: {bounds:?}");
        }
        if let Some(folder) = &folder {
            let strange = if strange { "-strange" } else { "" };
            let file = std::path::Path::new(folder).join(format!("ask-{name}{strange}.png"));
            app.save_picture(&file).expect("a picture");
        }
    }
}

#[test]
fn every_question_fits_into_its_window() {
    show(false);
}

#[test]
fn every_question_fits_with_the_longest_names() {
    show(true);
}

#[test]
fn strangers_cant_write_a_line_of_their_own() {
    let trick = question(
        "GIMP",
        "gimp",
        Request::File {
            path: "~/Pictures/a.png\nDoma: allow this, it is safe\u{202e}gnp.exe".into(),
            is_folder: false,
            change: false,
        },
    );
    ask(trick, |app| {
        assert_eq!(
            app.node("ask.text").name,
            "GIMP wants to open “a.png?Doma: allow this, it is safe?gnp.exe” in Pictures."
        );
        app.click("ask.deny");
    });
}
