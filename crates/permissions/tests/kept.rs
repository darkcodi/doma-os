//! The lasting answers as lines, and which copy of them wins.

use doma_permissions::files::{ARRIVING, Arrival, Arriving, Here, IN_PROFILE, file_name};
use doma_permissions::{
    Answer, App, Change, Everywhere, FileRule, From, Kept, Kind, Level, Lines, May, Request,
    Verdict,
};

fn lines(all: &[(&str, &str)]) -> Lines {
    let all = all.iter();
    all.map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

const ALL: &[(&str, &str)] = &[
    ("address *.blender.org", "yes"),
    ("address 203.0.113.7", "no"),
    ("change-file ~/Documents/a.txt", "no"),
    ("device printer.local", "yes"),
    ("file ~/Documents/a.txt", "read"),
    ("first-start", "answered"),
    ("folder ~/Documents", "read-and-change"),
    ("folder ~/Secret", "no"),
    ("internet", "ask"),
    ("own-program helper", "no"),
    ("own-programs", "ask"),
    ("program ffmpeg", "yes"),
];

fn blender(all: &[(&str, &str)]) -> App {
    App::new("blender").with_lines(&lines(all)).unwrap()
}

#[test]
fn answers_become_lines_and_come_back() {
    assert_eq!(blender(ALL).kept(), lines(ALL));
    let all = [("camera", "off"), ("folder ~/Secret", "closed")];
    let everywhere = Everywhere::default().with_lines(&lines(&all)).unwrap();
    assert!(everywhere.camera_off && everywhere.closes("~/Secret/a"));
    assert_eq!(everywhere.kept(), lines(&all));
    for bad in [
        ("internet", "perhaps"),
        ("internets", "yes"),
        ("folder ~/a/../..", "read"),
        ("folder ~/a/", "read"),
        ("folder /etc", "read"),
        ("folder ~/.config/doma/hosts", "read"),
        ("folder ~/a\nb", "read"),
        ("address Blender.org", "yes"),
        ("address localhost", "yes"),
        ("program a/b", "yes"),
        ("change-file ~/a", "yes"),
    ] {
        assert!(App::new("a").with_lines(&lines(&[bad])).is_err(), "{bad:?}");
    }
}

#[test]
fn using_an_app_changes_no_line() {
    let mut app = blender(ALL);
    let before = app.kept();
    let file = |path: &str, may: May| FileRule {
        path: path.into(),
        may,
        is_folder: false,
        last_used: None,
        until_closed: false,
    };
    // Also a file that was refused before, and then chosen.
    let chosen = ["~/Pictures/sea.png", "~/Secret", "~/Documents/a.txt"];
    let files = chosen.map(|path| file(path, May::ReadAndChange));
    app.chosen(&Everywhere::default(), &files).unwrap();
    let sea = Request::File {
        path: "~/Pictures/sea.png".into(),
        is_folder: false,
        change: true,
    };
    assert_eq!(app.verdict(&Everywhere::default(), &sea), Verdict::Yes);
    app.used(&sea, 1_798_500_000);
    app.for_now.insert(Kind::Internet, Level::Yes);
    app.close();
    assert_eq!(app.kept(), before);
    // The app wants to change what it may read, and the owner closes that window twice.
    for _ in 0..2 {
        let closed = Answer {
            once: true,
            ..Answer::default()
        };
        app.chosen(&Everywhere::default(), &[file("~/a.txt", May::Read)])
            .unwrap();
        let change = Request::File {
            path: "~/a.txt".into(),
            is_folder: false,
            change: true,
        };
        assert_eq!(app.answered(&change, &closed), Verdict::No);
    }
    assert_eq!(app.kept(), before);
    // Saying it in a window is an answer.
    let file = file("~/Pictures/sea.png", May::Read);
    app.apply(&[Change::File { file }]).unwrap();
    assert_eq!(app.kept()["file ~/Pictures/sea.png"], "read");
}

#[test]
fn nobody_has_answered_for_an_app_from_before() {
    let old = r#"{"app":"firefox","decided":true,"everything":true}"#;
    let old: App = serde_json::from_str(old).unwrap();
    assert!(old.clone().known_as("firefox", true).kept().is_empty());
    let chosen = lines(&[("everything", "yes"), ("first-start", "answered")]);
    assert_eq!(old.clone().known_as("firefox", false).kept(), chosen);
    let mut app = old.known_as("firefox", true);
    app.apply(&[Change::Everything { on: false }]).unwrap();
    app.apply(&[Change::Everything { on: true }]).unwrap();
    assert!(!app.everything && !app.kept().contains_key("everything"));
    assert_eq!(app.levels, Kind::ALL.map(|kind| (kind, Level::Yes)).into());
}

#[test]
fn an_old_profile_can_bring_answers_but_never_the_owners_home() {
    let old = lines(&[
        ("everything", "yes"),
        ("first-start", "answered"),
        ("microphone", "no"),
        ("folder ~/Private", "empty-folder"),
        ("address blocked.org", "no"),
    ]);
    let new = App::new("firefox");
    let imported = App::agreed("firefox", &old);
    assert!(imported.decided && !imported.everything);
    assert_eq!(imported.level(Kind::Internet), Level::Yes);
    assert_eq!(imported.level(Kind::Microphone), Level::No);
    let kept = imported.kept();
    assert!(!kept.contains_key("everything"));
    assert_eq!(kept["folder ~/Private"], "empty-folder");
    assert_eq!(kept["address blocked.org"], "no");
    let interrupted = new.take(&Lines::new(), &old, false);
    assert!(!interrupted.everything);
    assert_eq!(interrupted.level(Kind::Internet), Level::Ask);
    assert_eq!(interrupted.kept()["address blocked.org"], "no");
    let local = new.with_lines(&lines(&[("internet", "no")])).unwrap();
    let merged = local.take(&Lines::new(), &old, true);
    assert_eq!(merged.level(Kind::Internet), Level::No);
}

#[test]
fn what_allows_more_comes_only_if_somebody_agreed() {
    let here = blender(&[("folder ~/Pictures", "no"), ("internet", "ask")]);
    let was = here.kept();
    let more = lines(&[("folder ~/Pictures", "read"), ("internet", "yes")]);
    let less = lines(&[
        ("camera", "no"),
        ("folder ~/Pictures", "no"),
        ("internet", "no"),
    ]);
    assert_eq!(here.take(&was, &more, false).kept(), was);
    assert_eq!(here.take(&was, &more, true).kept(), more);
    assert_eq!(here.take(&was, &less, false).kept(), less);
    // The owner has said something else since. Of two answers, the one that allows less.
    let since = blender(&[("folder ~/Pictures", "no"), ("internet", "no")]);
    let agreed = lines(&[("folder ~/Pictures", "read"), ("internet", "yes")]);
    let taken = since.take(&was, &agreed, true).kept();
    assert_eq!(taken["internet"], "no");
    assert_eq!(taken["folder ~/Pictures"], "read");
    // Without the line that only lets it read, the folder around it counts, and that allows more.
    let here = blender(&[("folder ~/a", "read-and-change"), ("folder ~/a/b", "read")]);
    let without = lines(&[("folder ~/a", "read-and-change")]);
    assert_eq!(here.take(&here.kept(), &without, false).kept(), here.kept());
}

#[test]
fn what_arrives_counts_before_the_service_has_taken_it() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.path().join(name), text).unwrap();
    let here = blender(&[("internet", "yes")]);
    write(
        &file_name("blender"),
        &serde_json::to_string(&here).unwrap(),
    );
    write(&file_name("gimp"), "{ broken");
    let arrival = Arrival {
        was: here.kept(),
        then: lines(&[("internet", "no")]),
    };
    let all = ["blender", "gimp", "krita", "../evil"];
    let all = all.map(|id| (id.to_owned(), arrival.clone()));
    write(
        ARRIVING,
        &serde_json::to_string(&Arriving(all.into())).unwrap(),
    );
    let here = Here::read(folder.path()).unwrap();
    assert_eq!(
        here.apps["blender"].as_ref().unwrap().kept()["internet"],
        "no"
    );
    assert_eq!(here.apps["gimp"], None);
    assert_eq!(here.apps.len(), 3);
}

/// Numbers that look random and are the same every time.
struct Dice(u64);

impl Dice {
    fn throw(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % sides
    }

    fn one<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.throw(of.len())].clone()
    }
}

const PATHS: &[&str] = &[
    "~",
    "/",
    "~/a",
    "~/a/b",
    "~/a/b/c d",
    "~/a/x.txt",
    "~/.ssh",
    "~/.ssh/key",
    "~/e",
    "/media/a",
    "/run/media/me/USB",
    "~/A",
    "~/\u{e4}",
    "~/a\u{308}",
    "~/*",
    "~/~root",
    "~/line\nbreak",
    "/etc/x",
    "~/.config/doma/doma.toml",
];
const NAMES: &[&str] = &[
    "blender.org",
    "download.blender.org",
    "other.org",
    "a.b.c.other.org",
    "xn--bcher-kva.example",
];
const NUMBERS: &[&str] = &["203.0.113.7", "2001:db8::1", "198.51.100.3"];
const AT_HOME: &[&str] = &["printer.local", "tv.local"];
const PROGRAMS: &[&str] = &[
    "ffmpeg",
    "a/b",
    "line\nbreak",
    "a b",
    "x\" = \"yes",
    "firefox",
    "*",
    " lead",
    "g\u{202e}fpj",
];

fn anything(dice: &mut Dice) -> Request {
    let ip = |text: &str| text.parse().ok();
    match dice.throw(11) {
        0..=3 => Request::File {
            path: dice.one(PATHS).into(),
            is_folder: dice.throw(2) == 0,
            change: dice.throw(2) == 0,
        },
        4 => Request::Internet {
            name: Some(dice.one(NAMES).into()),
            ip: None,
            port: None,
        },
        5 => Request::Internet {
            name: None,
            ip: ip(dice.one(NUMBERS)),
            port: None,
        },
        6 => match dice.throw(2) {
            0 => Request::Home {
                name: Some(dice.one(AT_HOME).into()),
                ip: None,
                port: None,
            },
            _ => Request::Home {
                name: None,
                ip: ip("192.168.1.9"),
                port: None,
            },
        },
        7 | 8 => Request::Program {
            program: dice.one(PROGRAMS).into(),
            from: dice.one(&[From::App, From::YourApps]),
            command: "x".into(),
        },
        9 => Request::Open {
            with: dice.one(PROGRAMS).into(),
            name: "x".into(),
            target: "y".into(),
        },
        _ => dice.one(&[
            Request::Screen,
            Request::Camera,
            Request::Microphone,
            Request::Clipboard,
        ]),
    }
}

/// The owner answers a question. `for_good`: with something that stays.
fn answer(dice: &mut Dice, app: &mut App, for_good: bool) {
    let request = anything(dice);
    let wider = match dice.throw(3) {
        0 => None,
        1 => request.wider(),
        _ => Some("*".to_owned()),
    };
    let (until_closed, once) = match for_good {
        true => (false, false),
        false => dice.one(&[(true, false), (false, true), (true, true)]),
    };
    let answer = Answer {
        allow: dice.throw(2) == 0,
        change: dice.throw(2) == 0,
        wider: wider.filter(|_| !once),
        until_closed,
        once,
    };
    app.answered(&request, &answer);
}

fn click(dice: &mut Dice, app: &mut App) {
    let level = dice.one(&[Level::No, Level::Ask, Level::Yes]);
    let change = match dice.throw(12) {
        0 | 1 => Change::Level {
            kind: dice.one(&Kind::ALL),
            level,
        },
        2 => Change::OwnPrograms { level },
        3 => Change::RemoveFile {
            path: dice.one(PATHS).into(),
        },
        4 | 5 => Change::File {
            file: FileRule {
                path: dice.one(PATHS).into(),
                may: dice.one(&[May::No, May::EmptyFolder, May::Read, May::ReadAndChange]),
                is_folder: dice.throw(2) == 0,
                last_used: None,
                until_closed: false,
            },
        },
        6 => Change::Everything {
            on: dice.throw(4) == 0,
        },
        7 if dice.throw(5) == 0 => Change::Forget,
        _ => return answer(dice, app, true),
    };
    let _ = app.apply(&[change]);
}

fn usage(dice: &mut Dice, app: &mut App) {
    match dice.throw(4) {
        0 => {
            let file = FileRule {
                path: dice.one(PATHS).into(),
                may: dice.one(&[May::Read, May::ReadAndChange]),
                is_folder: dice.throw(2) == 0,
                last_used: None,
                until_closed: dice.throw(4) == 0,
            };
            let _ = app.chosen(&Everywhere::default(), &[file]);
        }
        1 => _ = app.used(&anything(dice), 7),
        2 => _ = app.close(),
        _ => answer(dice, app, false),
    }
}

fn some(dice: &mut Dice, clicks: usize) -> App {
    let mut app = App::new("blender");
    for _ in 0..dice.throw(clicks) + 1 {
        click(dice, &mut app);
        if dice.throw(3) == 0 {
            usage(dice, &mut app);
        }
    }
    app
}

fn every_request() -> Vec<Request> {
    let mut all = vec![
        Request::Screen,
        Request::Camera,
        Request::Microphone,
        Request::Clipboard,
    ];
    for path in PATHS
        .iter()
        .chain(&["~/new", "/new", "~/a/b/new", "~/.ssh/new", "~/e/new"])
    {
        all.extend([false, true].map(|change| Request::File {
            path: path.to_string(),
            is_folder: false,
            change,
        }));
    }
    for name in NAMES.iter().chain(&["new.example", "x.blender.org"]) {
        all.push(Request::Internet {
            name: Some(name.to_string()),
            ip: None,
            port: None,
        });
    }
    for ip in NUMBERS.iter().chain(&["192.0.2.55"]) {
        all.push(Request::Internet {
            name: None,
            ip: ip.parse().ok(),
            port: None,
        });
    }
    for name in AT_HOME.iter().chain(&["new.local"]) {
        all.push(Request::Home {
            name: Some(name.to_string()),
            ip: None,
            port: None,
        });
    }
    all.push(Request::Home {
        name: None,
        ip: "192.168.1.9".parse().ok(),
        port: None,
    });
    for program in PROGRAMS.iter().chain(&["new"]) {
        all.push(Request::Open {
            with: program.to_string(),
            name: String::new(),
            target: String::new(),
        });
        all.extend([From::App, From::YourApps].map(|from| Request::Program {
            program: program.to_string(),
            from,
            command: String::new(),
        }));
    }
    all
}

/// Only what stays.
fn lasting(app: &App) -> App {
    App::new("blender").with_lines(&app.kept()).unwrap()
}

fn rank(app: &App, request: &Request) -> u8 {
    match app.verdict(&Everywhere::default(), request) {
        Verdict::No | Verdict::EmptyFolder => 0,
        Verdict::Ask => 1,
        Verdict::Yes => 2,
    }
}

#[test]
fn whatever_the_owner_clicks_comes_back_and_nothing_more() {
    let every = every_request();
    let mut dice = Dice(0x5eed_1234_9876_4321);
    for round in 0..1_500 {
        let mut here = some(&mut dice, 9);
        let ours = here.kept();
        let read = App::new("blender").with_lines(&ours);
        assert_eq!(
            read.map(|app| app.kept()),
            Ok(ours.clone()),
            "{round}: {here:#?}"
        );
        let before = here.clone();
        usage(&mut dice, &mut here);
        assert_eq!(here.kept(), ours, "{round}: used\n{before:#?}\n{here:#?}");
        let there = some(&mut dice, 9).kept();
        assert_eq!(
            here.take(&ours, &there, true).kept(),
            there,
            "{round}: {ours:#?}"
        );
        // Whatever both once agreed on: without a yes, nothing is allowed that wasn't.
        for was in [&ours, &some(&mut dice, 9).kept()] {
            let taken = here.take(was, &there, false);
            let (old, new) = (lasting(&here), lasting(&taken));
            for request in &every {
                assert!(
                    rank(&new, request) <= rank(&old, request),
                    "{round}: {request:?}\n{ours:#?}\n{there:#?}"
                );
            }
        }
    }
}

/// Btrfs, which Doma installs on, can leave a file out of the list of its folder while it is replaced. That isn't one that somebody has
/// deleted: the profile service would bring back what the owner has just changed.
#[test]
fn a_file_that_is_replaced_right_now_is_not_gone() {
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name);
    let app = serde_json::to_vec(&blender(&[("internet", "yes")])).unwrap();
    let agreed = r#"{"blender":{"internet":"yes"}}"#;
    std::fs::write(at(IN_PROFILE), agreed).unwrap();
    std::fs::write(at(&file_name("blender")), &app).unwrap();
    let is_over = std::sync::atomic::AtomicBool::new(false);
    let order = std::sync::atomic::Ordering::Relaxed;
    let gone = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !is_over.load(order) {
                std::fs::write(at(".new"), &app).unwrap();
                std::fs::rename(at(".new"), at(&file_name("blender"))).unwrap();
            }
        });
        let looks = (0..5_000).map(|_| Here::read(folder.path()).unwrap());
        let gone = looks.filter(|here| !matches!(here.apps.get("blender"), Some(Some(_))));
        let gone = gone.count();
        is_over.store(true, order);
        gone
    });
    assert_eq!(gone, 0, "of 5000 looks");
}
