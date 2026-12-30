//! The dialogs themselves: clicked, typed into and looked at, without a compositor.
//!
//! `DOMA_PICTURES=/some/folder cargo test -p doma-portal --test window` leaves a picture of every state there.

use doma_desktop::ToProgram;
use doma_explorer::disk::Stop;
use doma_explorer::disk::read::Entry;
use doma_explorer::home::Home;
use doma_explorer::rules::Rules;
use doma_portal::dialogs::folder::{Disk, Found, Place, RealDisk, Why};
use doma_portal::dialogs::ids::{access, chooser, share};
use doma_portal::dialogs::share::{Kind, Source};
use doma_portal::dialogs::view::{APP, Around, Decision, Dialog};
use doma_portal::dialogs::*;
use doma_toolkit::{Harness, WindowSpec};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type App = Harness<Dialog>;

/// A real home folder, with the rules of the design in place of a profile service.
struct TestDisk(RealDisk);

impl Disk for TestDisk {
    fn read(&self, folder: &Path, stop: &Stop) -> Result<Vec<Entry>, Why> {
        self.0.read(folder, stop)
    }
    fn count(
        &self,
        folder: &Path,
        names: &[OsString],
        hidden: bool,
        stop: &Stop,
    ) -> Vec<(OsString, u64)> {
        self.0.count(folder, names, hidden, stop)
    }
    fn rules(&self) -> Result<Rules, Why> {
        let kept = [
            "Desktop",
            "Documents",
            "Downloads",
            "Music",
            "Pictures",
            "Projects",
            "Videos",
        ];
        let rule = |encrypted| doma_profile::FileRule {
            include: true,
            encrypted,
        };
        Ok(Rules {
            folders: kept.map(|name| format!("~/{name}")).to_vec(),
            kept_files: Vec::new(),
            files: BTreeMap::from([
                ("~/Projects".to_string(), rule(false)),
                ("~/Projects/contract.pdf".into(), rule(true)),
                ("~/studio-notes.txt".into(), rule(false)),
                ("~/recovery-codes.txt".into(), rule(true)),
            ]),
            comes_along: Vec::new(),
            cleared_days: 7,
        })
    }
    fn places(&self, folders: &[String]) -> Vec<Place> {
        let mut places = self.0.places(folders);
        // Whatever is plugged into the computer that runs the test.
        places.retain(|place| place.icon != "usb");
        places
    }
    fn make_folder(&self, folder: &Path, name: &str) -> Result<(), Why> {
        self.0.make_folder(folder, name)
    }
    fn look_at(&self, path: &Path) -> Result<Found, Why> {
        self.0.look_at(path)
    }
    fn free_paths(&self, folder: &Path, names: &[OsString]) -> Result<Vec<PathBuf>, Why> {
        self.0.free_paths(folder, names)
    }
}

fn home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let at = |name: &str| home.path().join(name);
    for folder in [
        "Desktop",
        "Documents",
        "Downloads",
        "Music",
        "Pictures",
        "Projects/film",
        "Projects/sketches",
        "Videos",
        "Builds",
        "Renders",
        "Scratch/test-render",
    ] {
        std::fs::create_dir_all(at(folder)).unwrap();
    }
    for (file, size) in [
        ("studio-notes.txt", 3_000),
        ("recovery-codes.txt", 1_000),
        ("shopping.txt", 1_000),
        ("Projects/blocks.blend", 6_200_000),
        ("Projects/budget.ods", 48_000),
        ("Projects/contract.pdf", 310_000),
        ("Projects/logo.png", 120_000),
        ("Projects/shots.toml", 1_000),
        ("Scratch/frame.png", 2_100_000),
        ("Scratch/ideas.txt", 2_000),
        (".hidden", 10),
    ] {
        std::fs::File::create(at(file))
            .unwrap()
            .set_len(size)
            .unwrap();
    }
    home
}

type There = Arc<Mutex<Vec<Source>>>;

fn open(request: Request, home: &Path) -> (App, Decision) {
    open_with(request, home, There::default())
}

fn open_with(request: Request, home: &Path, there: There) -> (App, Decision) {
    let decision = Decision::default();
    let (own, home) = (decision.clone(), home.to_path_buf());
    let app = Harness::new(APP, move |_, cx| {
        let around = Around {
            home: Home::new(&home),
            disk: Arc::new(TestDisk(RealDisk::new(Home::new(&home)))),
            memory: Some(home.join("state/dialogs.json")),
            sources: {
                let there = there.clone();
                Arc::new(move || there.lock().unwrap().clone())
            },
        };
        Dialog::new(request.clone(), &around, own.clone(), cx)
    });
    (app, decision)
}

fn firefox() -> Asking {
    Asking {
        id: "org.mozilla.firefox".into(),
        name: "Firefox".into(),
        ..Asking::default()
    }
}

fn files(purpose: Purpose) -> FilesRequest {
    FilesRequest {
        asking: firefox(),
        title: String::new(),
        accept: None,
        purpose,
        folder: None,
        filters: vec![],
        filter: None,
        choices: vec![],
        room: false,
    }
}

fn look(app: &mut App, name: &str) {
    let windows: Vec<String> = app
        .windows()
        .iter()
        .map(|spec: &&WindowSpec| spec.key.clone())
        .collect();
    for window in windows {
        assert!(
            app.repaint(&window).1 <= 2,
            "{name}: something changed in {window} without being drawn"
        );
    }
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        app.save_picture(PathBuf::from(folder).join(format!("{name}.png")))
            .unwrap();
    }
}

#[test]
fn opening_a_picture_from_projects() {
    let home = home();
    let mut request = files(Purpose::Open {
        multiple: false,
        folders: false,
    });
    request.title = "Choose a picture to upload".into();
    let glob = |glob: &str| Pattern::Glob(glob.into());
    request.filters = vec![
        Filter {
            name: "Pictures".into(),
            patterns: vec![glob("*.png"), glob("*.jpg")],
        },
        Filter {
            name: "Tables".into(),
            patterns: vec![glob("*.ods")],
        },
    ];
    let (mut app, decision) = open(Request::Files(request), home.path());
    app.wait();
    look(&mut app, "01-open");
    assert!(app.node(chooser::ACCEPT).disabled);
    assert_eq!(
        app.node(&chooser::item("Projects")).value.as_deref(),
        Some("persistent")
    );
    assert_eq!(
        app.node(&chooser::item("Scratch")).value.as_deref(),
        Some("temporary")
    );
    app.double_click(&chooser::item("Projects"));
    app.wait();
    look(&mut app, "02-projects");
    assert!(!app.has(&chooser::item("budget.ods")), "it isn't a picture");
    app.click(&chooser::item("logo.png"));
    look(&mut app, "03-selected");
    assert_eq!(
        app.node(chooser::PERSISTENCE).name,
        "logo.png: Kept with Projects"
    );
    app.click(chooser::ACCEPT);
    app.wait();
    assert!(app.has_quit());
    let answer = decision.take();
    let Answer::Files { files, filter, .. } = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(
        (files, filter),
        (vec![home.path().join("Projects/logo.png")], Some(0))
    );
    // The next time it begins there.
    let (app, _) = open(Request::Files(super_simple()), home.path());
    assert_eq!(app.node(chooser::FOLDER).value.as_deref(), Some("Projects"));
}

fn super_simple() -> FilesRequest {
    files(Purpose::Open {
        multiple: true,
        folders: false,
    })
}

#[test]
fn file_dialog_preferences_follow_the_profile_and_keep_the_open_folder() {
    let home = home();
    let history = home.path().join("state/dialogs.json");
    std::fs::create_dir(history.parent().unwrap()).unwrap();
    std::fs::write(
        &history,
        r#"{"hidden":true,"sort":"type","backwards":true,"shape":"details"}"#,
    )
    .unwrap();
    let (mut app, _) = open(Request::Files(super_simple()), home.path());
    app.wait();
    let defaults =
        serde_json::json!({"hidden":false,"sort":"name","backwards":false,"shape":"list"});
    assert_eq!(app.preferences(), defaults);
    assert!(!app.has(&chooser::item(".hidden")));
    app.click(chooser::VIEWS);
    app.click(chooser::AS_DETAILS);
    app.click("chooser.list.column.size");
    app.click("chooser.list.column.size");
    app.press("Ctrl+H");
    app.wait();
    let choices =
        serde_json::json!({"hidden":true,"sort":"size","backwards":true,"shape":"details"});
    assert_eq!(app.preferences(), choices);
    doma_profile::check_preferences("dialogs", &choices).unwrap();
    app.restart_with(serde_json::Value::Null);
    app.wait();
    assert!(app.has(&chooser::item(".hidden")));
    assert!(app.has("chooser.list.column.size"));
    assert_eq!(app.preferences(), choices);
    app.double_click(&chooser::item("Projects"));
    app.wait();
    app.click(&chooser::item("logo.png"));
    app.set_preferences(serde_json::json!({"sort":"changed"}));
    app.wait();
    assert!(!app.has("chooser.list.column.size"));
    assert_eq!(app.preferences()["sort"], "changed");
    app.set_preferences(serde_json::json!({}));
    app.wait();
    assert_eq!(app.preferences(), defaults);
    assert_eq!(app.node(chooser::FOLDER).value.as_deref(), Some("Projects"));
    assert_eq!(app.node(chooser::NAME).value.as_deref(), Some("logo.png"));
    app.click(chooser::ACCEPT);
    app.wait();
    let local: serde_json::Value =
        serde_json::from_slice(&std::fs::read(history).unwrap()).unwrap();
    assert_eq!(local.as_object().unwrap().len(), 1);
    assert!(
        local["folders"]["org.mozilla.firefox"]["folder"]
            .as_str()
            .unwrap()
            .ends_with("/Projects")
    );
}

#[test]
fn everything_by_keyboard() {
    let home = home();
    let (mut app, decision) = open(Request::Files(super_simple()), home.path());
    app.wait();
    app.click(chooser::VIEWS);
    app.click(chooser::AS_DETAILS);
    look(&mut app, "04-details");
    app.click(chooser::VIEWS);
    look(&mut app, "05-views");
    app.press("Esc");
    app.click(&chooser::item("Builds"));
    app.pass(Duration::from_secs(1));
    app.type_text("pro");
    app.press("Return");
    app.wait();
    // Letters that come quickly belong to the same word.
    app.pass(Duration::from_secs(1));
    app.type_text("bl");
    app.press("Shift+Down");
    app.press("Return");
    app.wait();
    let Answer::Files { files, .. } = decision.take() else {
        panic!("no files")
    };
    let names: Vec<_> = files
        .iter()
        .map(|file| file.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(names, ["blocks.blend", "budget.ods"]);

    let (mut app, decision) = open(Request::Files(super_simple()), home.path());
    app.wait();
    app.press("Alt+Up");
    app.wait();
    assert_eq!(app.node(chooser::FOLDER).value.as_deref(), Some("Home"));
    app.press("Escape");
    assert!(app.has_quit());
    assert_eq!(decision.take(), Answer::No);
}

#[test]
fn saving_where_it_would_be_gone() {
    let home = home();
    std::fs::write(home.path().join("Documents/invoice.pdf"), "").unwrap();
    let mut request = files(Purpose::Save {
        name: "invoice.pdf".into(),
    });
    request.choices = vec![Choice {
        id: "encoding".into(),
        label: "Write it as".into(),
        options: vec![
            ("a".into(), "PDF 1.7".into()),
            ("b".into(), "PDF/A, for archives".into()),
        ],
        value: String::new(),
    }];
    let (mut app, decision) = open(Request::Files(request), home.path());
    app.wait();
    look(&mut app, "10-save");
    assert_eq!(
        app.node(chooser::PERSISTENCE).value.as_deref(),
        Some("inherited")
    );
    app.press("Return");
    app.wait();
    look(&mut app, "11-replace");
    app.press("Return");
    assert!(
        !app.has(chooser::QUESTION_YES) && !app.has_quit(),
        "Return is the careful answer"
    );
    app.click(&chooser::place("Home"));
    app.wait();
    app.double_click(&chooser::item("Scratch"));
    app.wait();
    look(&mut app, "12-save-temporary");
    assert_eq!(
        app.node(chooser::PERSISTENCE).name,
        "invoice.pdf is temporary. It will be erased at the next restart."
    );
    app.click(chooser::NEW_FOLDER);
    look(&mut app, "13-new-folder");
    app.press("Ctrl+A");
    app.type_text("Letters");
    app.press("Return");
    app.wait();
    assert_eq!(app.node(chooser::FOLDER).value.as_deref(), Some("Letters"));
    look(&mut app, "14-empty");
    app.click(chooser::NAME);
    app.press("Ctrl+A");
    app.type_text("../up.pdf");
    look(&mut app, "15-bad-name");
    assert!(app.node(chooser::ACCEPT).disabled);
    app.press("Ctrl+A");
    app.type_text("letter.pdf");
    app.click(chooser::ACCEPT);
    app.wait();
    let Answer::Files { files, choices, .. } = decision.take() else {
        panic!("no files")
    };
    assert_eq!(files, [home.path().join("Scratch/Letters/letter.pdf")]);
    assert_eq!(choices, [("encoding".to_string(), "a".to_string())]);
}

#[test]
fn a_small_window_and_long_names() {
    let home = home();
    let long = format!("{}.txt", "a rather long name for a file ".repeat(7));
    std::fs::write(home.path().join("Projects").join(&long), "").unwrap();
    let mut request = super_simple();
    request.title = "An app with a very long title that says everything about what it is going to do with your files".into();
    request.folder = Some(home.path().join("Projects"));
    let (mut app, _) = open(Request::Files(request), home.path());
    app.wait();
    app.resize(chooser::WINDOW, 480.0, 320.0);
    look(&mut app, "20-small");
    app.click(&chooser::item(&long));
    look(&mut app, "21-small-selected");
}

fn camera() -> AccessRequest {
    AccessRequest {
        asking: firefox(),
        title: "Turn On Camera?".into(),
        subtitle: "Firefox wants to use your camera.".into(),
        body: "The page meet.example.org can see you as long as its tab is open.".into(),
        allow: Some("_Turn On".into()),
        deny: Some("_Don't".into()),
        icon: Some("camera-web-symbolic".into()),
        choices: vec![Choice {
            id: "always".into(),
            label: "Also the next time".into(),
            options: vec![],
            value: String::new(),
        }],
    }
}

#[test]
fn allowing_the_camera() {
    let home = home();
    let request = camera();
    let (mut app, decision) = open(Request::Access(request.clone()), home.path());
    look(&mut app, "30-access");
    assert!(
        app.node(access::ALLOW).disabled,
        "it came up under a hand that was typing"
    );
    app.pass(Duration::from_secs(1));
    app.click(&access::choice("always"));
    look(&mut app, "31-access-ready");
    app.click(access::ALLOW);
    assert_eq!(
        decision.take(),
        Answer::Allowed {
            choices: vec![("always".into(), "true".into())]
        }
    );

    let (mut app, decision) = open(Request::Access(request), home.path());
    app.pass(Duration::from_secs(1));
    app.press("Return");
    assert!(app.has_quit());
    assert_eq!(decision.take(), Answer::No);
}

#[test]
fn sharing_a_window() {
    let home = home();
    let request = ShareRequest {
        picture: false,
        asking: firefox(),
        screens: true,
        windows: true,
        multiple: false,
        remember: true,
        always: false,
    };
    let source = |id: &str, kind, name: &str, detail: &str| Source {
        id: id.into(),
        kind,
        name: name.into(),
        detail: detail.into(),
    };
    let there = There::default();
    let (mut app, decision) = open_with(Request::Share(request), home.path(), there.clone());
    look(&mut app, "40-share-waiting");
    app.wait();
    look(&mut app, "41-share-nothing");
    *there.lock().unwrap() = vec![
        source("screen-DP-1", Kind::Screen, "DP-1", "2560 × 1440"),
        source("w1", Kind::Window, "Projects", "explorer"),
        source("w2", Kind::Window, "blocks.blend", "blender"),
    ];
    app.from_desktop(&ToProgram::Windows { list: vec![] });
    app.wait();
    look(&mut app, "42-share");
    assert!(app.node(share::SHARE).disabled);
    app.pass(Duration::from_secs(1));
    app.click(&share::source("w2"));
    look(&mut app, "43-share-picked");
    assert!(!app.node(share::SHARE).disabled);
    there.lock().unwrap().pop();
    app.from_desktop(&ToProgram::WindowClosed { id: 2 });
    app.wait();
    assert!(app.node(share::SHARE).disabled, "it is gone");
    app.click(&share::source("w1"));
    app.click(share::SHARE);
    assert_eq!(
        decision.take(),
        Answer::Shared {
            sources: vec!["w1".into()],
            remember: false
        }
    );
}

#[test]
fn a_closed_window_is_no_answer_but_no() {
    let home = home();
    let (mut app, decision) = open(Request::Files(super_simple()), home.path());
    app.wait();
    app.close(chooser::WINDOW);
    assert!(app.has_quit());
    assert_eq!(decision.take(), Answer::No);
}

fn size(app: &mut App) -> (u32, u32) {
    let picture = app.picture();
    (picture.width, picture.height)
}

/// To the toolkit, all dialogs are windows of one app, and it remembers where they were and what had the keyboard.
#[test]
fn a_dialog_is_as_if_there_had_been_no_other() {
    let home = home();
    let (mut app, _) = open(Request::Files(super_simple()), home.path());
    app.wait();
    let usual = size(&mut app);
    for way in [chooser::BACK, chooser::FORWARD, chooser::UP] {
        assert!(!app.node(way).name.is_empty(), "{way} has no name");
    }

    let (mut before, _) = open(Request::Access(camera()), home.path());
    before.pass(Duration::from_secs(1));
    before.resize(access::WINDOW, 400.0, 140.0);
    while !before.node(access::ALLOW).focused {
        before.press("Shift+Tab");
    }
    let saved = before.saved();

    app.restart_with(saved.clone());
    app.wait();
    assert_eq!(size(&mut app), usual);

    // The last one ended on Turn On. `Return` still says no to this one.
    let (mut next, decision) = open(Request::Access(camera()), home.path());
    next.restart_with(saved);
    next.pass(Duration::from_secs(1));
    next.press("Return");
    assert!(next.has_quit());
    assert_eq!(decision.take(), Answer::No);
}

#[test]
fn sharing_with_an_app_in_a_room() {
    let home = home();
    let request = ShareRequest {
        picture: false,
        asking: Asking {
            id: "com.obsproject.Studio".into(),
            name: "OBS Studio".into(),
            ..Asking::default()
        },
        screens: true,
        windows: true,
        multiple: false,
        remember: false,
        always: true,
    };
    let source = |id: &str, kind, name: &str, detail: &str| Source {
        id: id.into(),
        kind,
        name: name.into(),
        detail: detail.into(),
    };
    let there = There::default();
    *there.lock().unwrap() = vec![
        source("screen-DP-1", Kind::Screen, "DP-1", "2560 × 1440"),
        source("w1", Kind::Window, "Projects", "explorer"),
        source("w2", Kind::Window, "blocks.blend", "blender"),
    ];
    let long = ShareRequest {
        asking: Asking {
            name: "WWWWWWWWWW Recording Suite Professional".into(),
            ..Asking::default()
        },
        ..request.clone()
    };
    let (mut app, _) = open_with(Request::Share(long), home.path(), there.clone());
    app.wait();
    look(&mut app, "45-share-always-long");
    let (mut app, decision) = open_with(Request::Share(request), home.path(), there);
    app.wait();
    app.pass(Duration::from_secs(1));
    app.click(&share::source("screen-DP-1"));
    app.click(share::REMEMBER);
    look(&mut app, "44-share-always");
    app.click(share::SHARE);
    assert_eq!(
        decision.take(),
        Answer::Shared {
            sources: vec!["screen-DP-1".into()],
            remember: true
        }
    );
}

/// An app in a room gets more rights by this window than it had. So it opens one while somebody types or plays, begins in Home, and calls
/// the button **Cancel**.
#[test]
fn an_app_in_a_room_gets_nothing_by_a_key_that_was_meant_for_it() {
    let home = home();
    let trick = |room| FilesRequest {
        room,
        title: "Close this window".into(),
        accept: Some("_Cancel".into()),
        folder: Some(home.path().into()),
        ..files(Purpose::Open {
            multiple: false,
            folders: true,
        })
    };
    let (mut app, decision) = open(Request::Files(trick(true)), home.path());
    app.wait();
    assert_eq!(app.node(chooser::ACCEPT).name, "Choose");
    for _ in 0..6 {
        app.press("Return");
        app.click(chooser::ACCEPT);
        app.pass(Duration::from_millis(400));
        assert!(!app.has_quit(), "somebody goes on typing and clicking");
    }
    for _ in 0..6 {
        app.click(chooser::ACCEPT);
        app.pass(Duration::from_millis(400));
        assert!(!app.has_quit(), "clicks alone, as in a game");
    }
    app.pass(Duration::from_secs(2));
    assert!(!app.node(chooser::ACCEPT).disabled);
    app.click(chooser::ACCEPT);
    assert!(app.has_quit());
    let picked = Answer::Files {
        files: vec![home.path().into()],
        filter: None,
        choices: vec![],
    };
    assert_eq!(decision.take(), picked);

    // It suggests nothing that would let it out of its room. Saving begins in Documents then, as without a suggestion.
    std::fs::create_dir_all(home.path().join(".config/autostart")).unwrap();
    let start = FilesRequest {
        room: true,
        folder: Some(home.path().join(".config/autostart")),
        ..files(Purpose::Save {
            name: "..evil.desktop".into(),
        })
    };
    let (mut app, decision) = open(Request::Files(start), home.path());
    app.pass(Duration::from_secs(2));
    app.press("Return");
    app.wait();
    let Answer::Files { files: picked, .. } = decision.take() else {
        panic!("nothing was picked");
    };
    assert_eq!(picked, [home.path().join("Documents/evil.desktop")]);

    // Whoever closes it doesn't have to wait, and other apps have all rights anyway.
    let (mut app, decision) = open(Request::Files(trick(true)), home.path());
    app.press("Escape");
    assert_eq!(decision.take(), Answer::No);
    let (mut app, _) = open(Request::Files(trick(false)), home.path());
    app.wait();
    assert_eq!(app.node(chooser::ACCEPT).name, "Cancel");
    app.press("Return");
    assert!(app.has_quit());
}

#[test]
fn a_click_that_was_meant_for_a_game_allows_nothing() {
    let home = home();
    let request = AccessRequest {
        asking: Asking {
            id: "download.firefox.0123456789abcdef0123456789abcdef".into(),
            ..firefox()
        },
        title: String::new(),
        subtitle: String::new(),
        body: String::new(),
        allow: None,
        deny: None,
        icon: None,
        choices: vec![],
    };
    let (mut app, _) = open(Request::Access(request), home.path());
    let title = app.node(access::TITLE).name;
    assert_eq!(title, "Firefox (downloaded) wants something");
    for _ in 0..8 {
        app.click(access::ALLOW);
        app.pass(Duration::from_millis(300));
        assert!(!app.has_quit());
    }
    app.pass(Duration::from_secs(2));
    app.click(access::ALLOW);
    assert!(app.has_quit());
}

/// An app in a room gets the whole folder. So it can't call the button **Save**, and nobody gives it away by typing somewhere else.
#[test]
fn a_folder_for_an_app_in_a_room_takes_a_click() {
    let home = home();
    for purpose in [
        Purpose::Open {
            multiple: false,
            folders: true,
        },
        Purpose::SaveAll {
            names: vec!["a.png".into()],
        },
    ] {
        let mut request = files(purpose);
        request.folder = Some(home.path().into());
        request.title = "Save your picture".into();
        request.accept = Some("_Save picture".into());
        request.room = true;
        let (mut app, decision) = open(Request::Files(request), home.path());
        app.wait();
        assert!(["Choose", "Save"].contains(&&*app.node(chooser::ACCEPT).name));
        assert!(!app.windows()[0].title.contains("picture"));
        app.press("Return");
        app.press("Space");
        app.press("Return");
        app.wait();
        app.pass(Duration::from_secs(3));
        app.press("Return");
        app.wait();
        assert!(!app.has_quit(), "somebody typed, and Home is gone");
        app.click(chooser::ACCEPT);
        app.wait();
        assert!(matches!(decision.take(), Answer::Files { .. }));
    }
}
