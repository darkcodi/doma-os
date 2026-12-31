//! Explorer on screen: real clicks and keys through layout and hit test, with real files behind them.
//!
//! With `EXPLORER_PICTURES=/some/folder`, every test leaves pictures of what it saw.

mod common;

use common::Service;
use doma_explorer::disk::drives::Drive;
use doma_explorer::disk::transfer::Progress;
use doma_explorer::home::Home;
use doma_explorer::model::{Ask, Device, Fullness, Moving, News, Sent};
use doma_explorer::outside::{Hands, Work};
use doma_explorer::view::{APP, ExplorerApp, Msg, World};
use doma_toolkit::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// Real files, and a profile service in memory.
struct Fake {
    apps: doma_explorer::outside::apps::Apps,
    home: Home,
    hands: Option<Hands>,
    service: Arc<Mutex<Service>>,
    tell: Arc<Mutex<Option<Sender<Msg>>>>,
}

impl World for Fake {
    fn work(&self, ask: Ask) -> Result<Work, Ask> {
        self.hands.as_ref().unwrap().work(ask)
    }

    fn send(&mut self, ask: Ask, _: Option<&str>, cx: &mut Cx<Msg>) {
        let news = self.service.lock().unwrap().answer(ask);
        let sender = cx.sender();
        for one in news {
            if let News::Setup(Ok(setup)) = &one {
                self.apps.follow(&setup.open_with);
            }
            sender.send(Msg::News(one));
        }
        sender.send(Msg::Ended(None));
    }

    fn listen(&mut self, cx: &mut Cx<Msg>) {
        *self.tell.lock().unwrap() = Some(cx.sender());
        let sender = cx.sender();
        let data = self.home.path().join(".local/share");
        let changed = move |changes| sender.send(Msg::News(News::Changed(changes)));
        self.hands = Some(
            Hands::new(self.home.clone(), &data, self.apps.clone(), changed)
                .helped_by(env!("CARGO_BIN_EXE_doma-explorer").into()),
        );
    }

    fn drives(&self, _: Vec<PathBuf>) {}

    fn profile(&self) -> PathBuf {
        self.home.path().join(".config/doma")
    }
}

struct Screen {
    app: Harness<ExplorerApp<Fake>>,
    home: PathBuf,
    service: Arc<Mutex<Service>>,
    tell: Arc<Mutex<Option<Sender<Msg>>>>,
    name: &'static str,
    _dir: tempfile::TempDir,
}

/// Files with their size and the time they were changed, as in the mock.
type Data = &'static [(&'static str, u64, &'static str)];

const HOME: Data = &[
    ("Desktop/", 4, "24 13:20"),
    ("Documents/", 31, "23 10:00"),
    ("Downloads/", 12, "24 09:41"),
    ("Music/", 208, "02 10:00"),
    ("Pictures/", 640, "23 10:00"),
    ("Projects/", 9, "24 13:52"),
    ("Videos/", 17, "09 10:00"),
    ("Builds/", 5, "24 10:15"),
    ("Renders/", 88, "24 12:30"),
    ("Scratch/", 7, "24 13:58"),
    ("studio-notes.txt", 3_000, "24 11:06"),
    ("recovery-codes.txt", 1_000, "04 10:00"),
    ("shopping.txt", 1_000, "23 10:00"),
    ("Projects/blueprints/", 6, "18 10:00"),
    ("Projects/film/", 24, "24 13:52"),
    ("Projects/sketches/", 41, "23 10:00"),
    ("Projects/blocks.blend", 6_200_000, "24 12:44"),
    ("Projects/budget.ods", 48_000, "11 10:00"),
    ("Projects/contract.pdf", 310_000, "03 10:00"),
    ("Projects/logo.png", 120_000, "01 10:00"),
    ("Projects/voice-over.flac", 9_100_000, "23 10:00"),
    ("Projects/shots.toml", 1_000, "24 11:30"),
    ("Scratch/test-render/", 120, "24 13:58"),
    ("Scratch/old-export.zip", 81_000_000, "24 11:12"),
    ("Scratch/walk-01.mp4", 34_000_000, "24 12:51"),
    ("Scratch/walk-02.mp4", 36_000_000, "24 13:40"),
    ("Scratch/frame.png", 2_100_000, "24 13:41"),
    ("Scratch/ideas.txt", 2_000, "24 10:02"),
    ("Scratch/numbers.ods", 18_000, "24 09:20"),
];

fn fill(home: &Path, data: Data) {
    for (path, size, _) in data {
        let place = home.join(path);
        if path.ends_with('/') {
            fs::create_dir_all(&place).unwrap();
        } else {
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            fs::File::create(&place).unwrap().set_len(*size).unwrap();
        }
    }
    for (path, count, _) in data.iter().filter(|(path, ..)| path.ends_with('/')) {
        let place = home.join(path);
        let there = fs::read_dir(&place).unwrap().count() as u64;
        for i in there..*count {
            fs::File::create(place.join(format!("file {i}"))).unwrap();
        }
    }
    for (path, _, time) in data.iter().rev() {
        let (day, hour) = time.split_once(' ').unwrap();
        let time: jiff::Timestamp = format!("2026-12-{day}T{hour}:00+00:00").parse().unwrap();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(time.as_second() as u64);
        fs::File::open(home.join(path))
            .unwrap()
            .set_modified(time)
            .unwrap();
    }
}

fn screen(
    name: &'static str,
    data: Data,
    args: &[&str],
    set_up: impl FnOnce(&mut Service),
) -> Screen {
    let dir = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    fill(&home, data);
    let mut service = Service::new();
    set_up(&mut service);
    let service = Arc::new(Mutex::new(service));
    let tell = Arc::new(Mutex::new(None));
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let app = {
        let (home, service, tell) = (home.clone(), service.clone(), tell.clone());
        Harness::new(APP, move |mut start: Start, cx| {
            // The session starts the desktop the same way each time.
            if start.saved.is_none() || args.iter().any(|arg| arg == "--desktop") {
                start.args.clone_from(&args);
            }
            let home = Home::new(&home);
            let world = Fake {
                apps: common::apps_in(home.path()),
                home: home.clone(),
                hands: None,
                service: service.clone(),
                tell: tell.clone(),
            };
            ExplorerApp::new(home, world, start, cx)
        })
    };
    let mut screen = Screen {
        app,
        home,
        service,
        tell,
        name,
        _dir: dir,
    };
    screen.app.wait();
    screen
}

/// The home folder of the mock.
fn home(name: &'static str) -> Screen {
    screen(name, HOME, &["~"], |service| {
        let kept = [
            "Desktop",
            "Documents",
            "Downloads",
            "Music",
            "Pictures",
            "Projects",
            "Videos",
        ];
        service.setup.keep.folders = kept.map(|name| format!("~/{name}")).to_vec();
        service.includes("~/studio-notes.txt", false);
        service.includes("~/recovery-codes.txt", true);
        service.includes("~/Projects", false);
        service.includes("~/Projects/contract.pdf", true);
        service.computers = vec!["desktop".into(), "thinkpad".into()];
    })
}

impl Screen {
    fn service(&self) -> MutexGuard<'_, Service> {
        self.service.lock().unwrap()
    }

    fn hears(&mut self, news: News) {
        self.tell
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .send(Msg::News(news));
        self.app.wait();
    }

    /// Clicks, and waits until everything that follows is done.
    fn click(&mut self, id: &str) {
        // The pointer comes from somewhere, as with a real hand.
        self.app.point_at(id, 0.4, 0.4);
        self.app.click(id);
        self.app.wait();
    }

    fn menu(&mut self, item: &str, command: &str) {
        self.app.right_click(item);
        self.click(command);
    }

    fn press(&mut self, keys: &str) {
        self.app.press(keys);
        self.app.wait();
    }

    /// Leaves a picture for somebody to look at, and checks that nothing was missed while drawing.
    fn look(&mut self, what: &str) {
        let windows: Vec<String> = self.app.windows().iter().map(|w| w.key.clone()).collect();
        for (at, window) in windows.iter().enumerate() {
            let (pixels, most) = self.app.repaint(window);
            assert!(most <= 2, "{pixels} pixels of {window} were not drawn");
            if let Some(folder) = std::env::var_os("EXPLORER_PICTURES") {
                let picture = self.app.picture_of(window);
                let path = Path::new(&folder).join(format!("{}-{what}-{at}.png", self.name));
                write_png(&picture, path).unwrap();
            }
        }
    }

    fn status(&self) -> (String, String) {
        let node = self.app.node("explorer.persistence");
        (node.name, node.value.unwrap_or_default())
    }
}

#[test]
fn home_looks_like_the_mock() {
    let mut s = home("home");
    assert_eq!(s.app.windows()[0].title, "Home");
    assert_eq!(s.app.node("explorer.status").name, "13 items (4 temporary)");
    s.look("plain");
    s.app.right_click("explorer.item.Scratch");
    let gone = "Temporary. It will be erased at the next restart.";
    assert_eq!(s.status(), (gone.into(), "temporary".into()));
    let menu: Vec<String> = s
        .app
        .open_menu()
        .into_iter()
        .map(|item| item.text)
        .collect();
    assert_eq!(
        menu,
        [
            "Open",
            "Open in new window",
            "Open in Terminal",
            "",
            "Keep after restart",
            "Include in repository",
            "Encrypted",
            "Earlier versions…",
            "",
            "Cut",
            "Copy",
            "",
            "Rename",
            "Duplicate",
            "Create shortcut",
            "Compress",
            "Move to Trash",
            "",
            "Properties",
        ]
    );
    s.app.hover("explorer.keep-after-restart");
    s.look("menu");
    s.press("Escape");
    s.look("selected");
    s.click("explorer.views");
    s.look("views");
    s.click("explorer.view.small-icons");
    s.look("small");
    s.click("explorer.views");
    s.click("explorer.view.list");
    s.look("list");
    s.click("explorer.views");
    s.click("explorer.view.details");
    s.look("details");
    s.click("explorer.folders");
    s.look("tree");
    s.app.resize("~", 804.0, 433.0);
    s.click("explorer.item.Projects");
    s.look("design");
    s.click("explorer.menu.file");
    s.look("file");
    s.press("Escape");
    s.click("explorer.menu.view");
    s.app.hover("explorer.sort");
    s.look("view");
}

#[test]
fn the_house_goes_home_and_back_returns_to_the_previous_place() {
    let mut s = home("house");
    s.app.double_click("explorer.item.Projects");
    s.app.wait();
    assert_eq!(s.app.node("explorer.home").name, "Home");
    s.click("explorer.home");
    assert_eq!(s.app.windows()[0].title, "Home");
    s.click("explorer.back");
    assert_eq!(s.app.windows()[0].title, "Projects");

    s.click("explorer.up");
    s.click("explorer.up");
    assert_eq!(s.app.windows()[0].title, "My Computer");
    s.app.resize("~", 404.0, 200.0);
    s.app.wait();
    s.click("explorer.home");
    assert_eq!(s.app.windows()[0].title, "Home");
    s.click("explorer.back");
    assert_eq!(s.app.windows()[0].title, "My Computer");
}

#[test]
fn every_place_has_the_same_window() {
    let mut s = home("places");
    s.app.double_click("explorer.item.Projects");
    s.app.wait();
    s.look("projects");
    s.click("explorer.up");
    s.click("explorer.up");
    assert_eq!(s.app.windows()[0].title, "My Computer");
    s.look("computer");
    // The arrow beside Back shows the way.
    s.app.point_at("explorer.back", 0.95, 0.5);
    s.app.press_button(MouseButton::Left);
    s.app.release_button(MouseButton::Left);
    s.look("way");
    s.press("Escape");
    s.click("explorer.search");
    assert!(s.app.node("explorer.search.words").focused);
    s.app.type_text("walk");
    s.press("Return");
    s.look("search");
    assert_eq!(s.app.node("explorer.status").name, "2 items found");
    s.click("explorer.search.close");
    // By hand.
    s.app.click("explorer.address");
    s.app.press("Ctrl+A");
    s.app.type_text("~/Scratch");
    s.press("Return");
    assert_eq!(s.app.windows()[0].title, "Scratch");
    // In the tree, with the keyboard.
    s.click("explorer.folders");
    s.app.click("explorer.tree.~/Projects");
    s.app.wait();
    assert_eq!(s.app.windows()[0].title, "Projects");
    s.press("Up");
    assert_eq!(s.app.windows()[0].title, "Pictures");
    s.look("tree");
    s.press("Alt+Left");
    assert_eq!(s.app.windows()[0].title, "Projects");
    assert_eq!(s.app.windows().len(), 1);
    s.app.right_click("explorer.tree.~/Music");
    s.look("tree-menu");
    s.press("Escape");
    assert_eq!(s.app.windows()[0].title, "Music");
    s.press("Alt+Left");
    s.click("explorer.item.film");
    s.click("explorer.copy-to");
    s.look("copy-to");
}

#[test]
fn the_example_of_the_docs_works() {
    let mut s = home("keep");
    s.service().quick = false;
    s.menu("explorer.item.Scratch", "explorer.keep-after-restart");
    let progress = s.service().progress(Moving::Copying, 60, 100);
    s.hears(progress);
    let copying = "Copying the files, 37%";
    assert_eq!(s.status(), (copying.into(), "temporary".into()));
    s.look("copying");
    let programs = Moving::Waiting(vec!["Blender".into()]);
    let progress = s.service().progress(programs, 0, 0);
    s.hears(progress);
    s.look("waiting");
    s.service().setup.keep.folders.push("~/Scratch".into());
    let done = s.service().job(1, doma_bus::types::JobState::Done);
    s.hears(News::Job(done));
    assert_eq!(s.app.windows().len(), 1);
    let kept = "Kept after a restart.";
    assert_eq!(s.status(), (kept.into(), "persistent".into()));
    s.look("kept");
    s.app.double_click("explorer.item.Scratch");
    s.app.wait();
    s.click("explorer.item.test-render");
    let kept = "Kept after a restart, with Scratch.";
    assert_eq!(s.status(), (kept.into(), "inherited".into()));
    s.look("inside");
}

#[test]
fn everything_works_by_keyboard() {
    let mut s = home("keyboard");
    s.press("Right");
    assert!(s.app.node("explorer.item.Builds").selected);
    s.app.type_text("scr");
    s.app.wait();
    assert_eq!(s.status().1, "temporary");
    s.press("Shift+Left");
    let gone = "Temporary. They will be erased at the next restart.";
    assert_eq!(s.status().0, gone);
    s.press("Escape");
    assert_eq!(s.status().0, "13 items, 4 of them temporary.");
    // A moment later, letters begin another name.
    s.app.pass(Duration::from_secs(1));
    s.app.type_text("Projects");
    s.press("Return");
    assert_eq!(s.app.windows().len(), 1);
    assert_eq!(s.app.windows()[0].title, "Projects");
    s.press("End");
    s.press("F2");
    s.app.type_text("speech");
    s.look("rename");
    s.press("Return");
    assert!(
        s.home.join("Projects/speech.flac").exists(),
        "only the part before the ending was selected"
    );
    // The keyboard is back in the list.
    s.press("Delete");
    assert!(!s.home.join("Projects/speech.flac").exists());
    s.press("Ctrl+Z");
    assert!(s.home.join("Projects/speech.flac").exists());
    s.press("Alt+N");
    assert!(s.home.join("Projects/New folder").exists());
    // Its name can be typed at once.
    s.app
        .wait_until("the field shows", |app| app.has("explorer.rename.name"));
    s.app.type_text("Plans");
    s.press("Return");
    assert!(s.home.join("Projects/Plans").exists());
    s.press("Backspace");
    assert_eq!(s.app.windows()[0].title, "Home");
    s.press("Alt+Left");
    assert_eq!(s.app.windows()[0].title, "Projects");
    s.press("Alt+W");
    assert_eq!(s.app.windows().len(), 0);
}

#[test]
fn another_app_opens_a_file_once_or_always() {
    let mut s = home("open-with");
    let apps = [
        ("kate", "Kate", "text/plain;"),
        ("inkscape", "Inkscape", "image/svg+xml;"),
        ("gimp", "GIMP", "image/png;image/jpeg;"),
        ("libreoffice", "LibreOffice", "text/plain;"),
        ("terminal", "Terminal", ""),
        ("vlc", "VLC media player", "video/mp4;"),
    ];
    for (id, name, kinds) in apps {
        common::install(&s.home, id, name, kinds);
    }
    s.app.right_click("explorer.item.shopping.txt");
    s.app.wait();
    s.app.point_at("explorer.open-with", 0.5, 0.5);
    s.click("explorer.open-with");
    assert_eq!(s.app.node("explorer.open-with.app.kate").name, "Kate");
    assert!(!s.app.has("explorer.open-with.app.gimp"));
    s.look("menu");
    s.click("explorer.open-with.other");
    let dialog = s.app.windows().last().unwrap().title.clone();
    assert_eq!(dialog, "Open With");
    s.look("dialog");
    s.app.type_text("term");
    s.app.wait();
    s.click("open-with.always");
    s.look("chosen");
    s.press("Return");
    assert_eq!(s.app.windows().len(), 1);
    assert_eq!(s.service().setup.open_with["text/plain"], "terminal");
}

#[test]
fn properties_say_which_app_opens_a_file() {
    let mut s = home("opens-with");
    common::install(&s.home, "kate", "Kate", "text/plain;");
    s.app.right_click("explorer.item.shopping.txt");
    s.click("explorer.properties");
    assert_eq!(s.app.node("properties.opens-with").name, "Kate");
    s.look("sheet");
    s.click("properties.change-app");
    s.look("change");
    // It is about always, and opens nothing.
    assert!(s.app.node("open-with.always").disabled);
    s.press("Return");
    assert_eq!(s.service().setup.open_with["text/plain"], "kate");
}

#[test]
fn the_bar_at_the_bottom_says_how_much_is_selected() {
    let mut s = home("selected");
    let status = |s: &Screen| s.app.node("explorer.status").name;
    // The tree is where the words about the selection would be.
    s.click("explorer.folders");
    assert_eq!(status(&s), "13 items (4 temporary)");
    s.app.click("explorer.item.studio-notes.txt");
    assert_eq!(status(&s), "1 item selected, 3 KB");
    let with = |s: &mut Screen, item| s.app.click_with(item, MouseButton::Left, Mods::CTRL);
    with(&mut s, "explorer.item.shopping.txt");
    assert_eq!(status(&s), "2 items selected, 4 KB");
    s.look("two");
    with(&mut s, "explorer.item.Scratch");
    assert_eq!(
        status(&s),
        "3 items selected",
        "nobody has added up the folder"
    );
    s.press("Delete");
    s.click("explorer.tree.:trash");
    assert_eq!(status(&s), "3 items");
    s.app.click("trash.item.0");
    assert!(status(&s).starts_with("1 item selected"));
}

#[test]
fn the_keyboard_picks_single_files() {
    let mut s = home("single");
    let chosen = |s: &Screen| {
        let list = s.app.node("explorer.list").children;
        let chosen = list.into_iter().filter(|item| item.selected);
        chosen.map(|item| item.name).collect::<Vec<_>>()
    };
    for shape in ["large-icons", "details"] {
        s.press("Escape");
        let window = s.app.windows()[0].key.clone();
        let view = format!("explorer.view.{shape}");
        s.app.invoke(&window, &view, "click", None).unwrap();
        s.press("Home");
        for _ in 0..2 {
            s.press(if shape == "details" {
                "Ctrl+Down"
            } else {
                "Ctrl+Right"
            });
        }
        assert_eq!(chosen(&s), ["Builds"], "only the dotted line has moved");
        s.press("Ctrl+Space");
        assert_eq!(chosen(&s), ["Builds", "Documents"]);
        // Without `Ctrl` it goes on from there.
        s.press(if shape == "details" { "Down" } else { "Right" });
        assert_eq!(chosen(&s), ["Downloads"]);
    }
}

#[test]
fn an_archive_can_be_extracted_from_its_menu() {
    let mut s = home("archives");
    let locked = include_bytes!("data/locked.zip");
    fs::write(s.home.join("plan.zip"), locked).unwrap();
    s.press("F5");
    s.app.right_click("explorer.item.plan.zip");
    s.app.wait();
    s.look("menu");
    s.click("explorer.extract-here");
    assert_eq!(s.app.windows()[1].title, "Extract plan.zip");
    s.look("password");
    s.app.type_text("harbor");
    s.press("Return");
    assert!(s.home.join("plan.txt").exists());
    assert_eq!(s.app.windows().len(), 1);
    s.menu("explorer.item.plan.zip", "explorer.extract-to");
    s.look("to");
    s.press("Escape");

    // The name of a new one can be typed at once.
    s.menu("explorer.item.Documents", "explorer.compress");
    s.look("name");
    s.app.type_text("Papers");
    s.press("Return");
    assert!(s.home.join("Papers.zip").exists());
}

#[test]
fn the_menu_of_a_file_opens_by_keyboard() {
    let mut s = home("menu-key");
    s.app.type_text("scr");
    s.app.wait();
    s.press("Menu");
    s.look("open");
    assert!(s.app.has("explorer.keep-after-restart"));
    let (row, item) = (
        s.app.node("explorer.item.Scratch"),
        s.app.node("explorer.open"),
    );
    let near = (item.bounds.x - row.bounds.x).abs();
    assert!(near < 60.0, "it opens at the file: {near}");
    s.press("Escape");
    s.press("Shift+F10");
    assert!(s.app.has("explorer.keep-after-restart"));
    // From the first item to the fourth.
    s.press("Down");
    s.press("Down");
    s.press("Down");
    s.press("Return");
    assert!(s.service().kept().contains(&"~/Scratch"));
    // With nothing selected, it is the menu of the window, wherever it is asked for.
    s.press("Escape");
    s.press("Menu");
    assert!(s.app.has("explorer.new-folder") && !s.app.has("explorer.encrypted"));
}

#[test]
fn explorer_preferences_follow_each_folder_across_profiles_and_restarts() {
    use serde_json::json;

    let mut s = screen("profile", HOME, &["~"], |_| {});
    let defaults = s.app.preferences();
    assert_eq!(defaults, json!({"habits":{}, "folders":{}}));
    s.click("explorer.views");
    s.click("explorer.view.details");
    s.click("explorer.list.column.size");
    s.click("explorer.folders");
    s.app.resize("~", 804.0, 433.0);
    s.app.double_click("explorer.item.Scratch");
    s.app.wait();
    s.click("explorer.views");
    s.click("explorer.view.list");
    s.click("explorer.item.ideas.txt");
    let profile = s.app.preferences();
    assert_eq!(profile["habits"]["tree"], true);
    assert_eq!(profile["habits"]["size"], json!([804.0, 433.0]));
    assert_eq!(profile["folders"]["~"]["view"], "details");
    assert_eq!(profile["folders"]["~"]["sort"], "size");
    assert_eq!(profile["folders"]["~/Scratch"]["view"], "list");
    assert_eq!(profile["folders"].as_object().unwrap().len(), 2);
    assert!(!profile.to_string().contains("ideas.txt"));
    doma_profile::check_preferences("explorer", &profile).unwrap();
    let mut saved = s.app.saved();
    assert!(saved["app"].get("habits").is_none());
    assert!(saved["app"].get("folders").is_none());
    assert!(saved["app"]["open"][0].get("tree").is_none());
    saved["app"]["habits"] = json!({"tree":false});
    saved["app"]["folders"] = json!([{"folder":"~/Scratch","view":"details"}]);
    saved["app"]["open"][0]["tree"] = json!(false);
    s.app.restart_with(saved);
    s.app.wait();
    assert_eq!(s.app.windows()[0].title, "Scratch");
    assert!(s.app.has("explorer.tree"));
    assert!(!s.app.has("explorer.list.column.size"));
    assert!(s.app.node("explorer.item.ideas.txt").selected);
    s.app.set_preferences(
        json!({"folders":{"~/Scratch":{"view":"details","sort":"type"}},
        "habits":{"columns-chosen":{"size":false,"created":true},"extracts":true}}),
    );
    s.app.wait();
    assert_eq!(s.app.windows()[0].title, "Scratch");
    assert!(s.app.node("explorer.item.ideas.txt").selected);
    assert!(!s.app.has("explorer.tree"));
    assert!(s.app.has("explorer.list.column.created"));
    assert!(!s.app.has("explorer.list.column.size"));
    s.app.set_preferences(json!({}));
    s.app.wait();
    assert_eq!(s.app.preferences(), defaults);
    assert!(!s.app.has("explorer.list.column.created"));
    s.press("Alt+Left");
    assert_eq!(s.app.windows()[0].title, "Home");
    s.app.set_preferences(profile.clone());
    s.app.restart_with(serde_json::Value::Null);
    s.app.wait();
    assert!(s.app.has("explorer.list.column.size"));
    assert!(s.app.has("explorer.tree"));
    assert_eq!(s.app.preferences(), profile);
}

#[test]
fn icons_stay_where_they_are_put() {
    let mut s = screen("icons", HOME, &["~/Scratch"], |_| {});
    s.look("icons");
    // Drag one to the lower right.
    let before = s.app.node("explorer.item.frame.png").bounds;
    s.app.point_at("explorer.item.frame.png", 0.5, 0.3);
    s.app.press_button(MouseButton::Left);
    let (x, y) = (
        before.x + before.width / 2.0,
        before.y + before.height * 0.3,
    );
    s.app.move_to(x + 20.0, y + 20.0);
    s.app.move_to(x + 130.0, y + 90.0);
    s.look("dragging");
    s.app.release_button(MouseButton::Left);
    s.app.wait();
    let after = s.app.node("explorer.item.frame.png").bounds;
    assert_eq!((after.x - before.x, after.y - before.y), (130.0, 90.0));
    s.look("moved");
    s.app.restart();
    s.app.wait();
    assert_eq!(s.app.node("explorer.item.frame.png").bounds, after);
}

#[test]
fn files_are_dragged_into_folders_and_onto_the_tree() {
    let mut s = home("drag");
    let to = |s: &mut Screen, item: &str, over: &str| {
        s.app.point_at(item, 0.5, 0.3);
        s.app.press_button(MouseButton::Left);
        s.app.move_to(400.0, 300.0);
        s.app.point_at(over, 0.5, 0.3);
        s.look("over");
        s.app.release_button(MouseButton::Left);
        s.app.wait();
    };
    to(
        &mut s,
        "explorer.item.shopping.txt",
        "explorer.item.Documents",
    );
    assert!(s.home.join("Documents/shopping.txt").exists());
    s.click("explorer.folders");
    to(&mut s, "explorer.item.Builds", "explorer.tree.~/Renders");
    assert!(s.home.join("Renders/Builds").exists());
    // The tree hears of it a moment later, and then what is below moves up. A drop must not come in between.
    s.app.wait_until("Builds is gone from the tree", |app| {
        !app.has("explorer.tree.~/Builds")
    });
    to(&mut s, "explorer.item.Scratch", "explorer.tree.:trash");
    assert!(!s.home.join("Scratch").exists());
}

#[test]
fn files_are_dragged_from_window_to_window() {
    let mut s = home("windows");
    s.menu("explorer.item.Scratch", "explorer.open-in-new-window");
    s.app.activate_window("~");
    s.app.point_at("explorer.item.shopping.txt", 0.5, 0.3);
    s.app.press_button(MouseButton::Left);
    s.app.move_to(300.0, 300.0);
    s.app.activate_window("~/Scratch");
    s.app.point_at("explorer.item.ideas.txt", 0.5, 0.3);
    s.look("over");
    s.app.release_button(MouseButton::Left);
    s.app.wait();
    assert!(s.home.join("Scratch/shopping.txt").exists());
    assert!(!s.home.join("shopping.txt").exists());
    // Onto a folder in it.
    s.app.activate_window("~");
    s.app.point_at("explorer.item.Builds", 0.5, 0.3);
    s.app.press_button(MouseButton::Left);
    s.app.move_to(300.0, 300.0);
    s.app.activate_window("~/Scratch");
    s.app.point_at("explorer.item.test-render", 0.5, 0.5);
    s.app.release_button(MouseButton::Left);
    s.app.wait();
    assert!(s.home.join("Scratch/test-render/Builds").is_dir());
}

#[test]
fn files_come_from_other_programs_and_go_there() {
    let mut s = home("others");
    let taken = |s: &Screen, kind: &str| {
        let taken = s.app.taken().expect("something was copied");
        let (_, data) = taken.forms.iter().find(|(own, _)| own == kind).unwrap();
        String::from_utf8(data.to_vec()).unwrap()
    };
    s.app.click("explorer.item.shopping.txt");
    s.app.press("Ctrl+C");
    let address = format!("file://{}/shopping.txt", s.home.display());
    assert_eq!(taken(&s, FILES), format!("{address}\r\n"));
    s.app.press("Ctrl+X");
    assert_eq!(
        taken(&s, "x-special/gnome-copied-files"),
        format!("cut\n{address}")
    );

    // What another program takes counts from then on.
    let there = s.home.join("Scratch/ideas.txt");
    s.app.others_take(std::slice::from_ref(&there), false);
    s.app.press("Ctrl+V");
    s.app.wait();
    assert!(s.home.join("shopping.txt").exists());
    assert!(s.home.join("ideas.txt").exists());
    assert!(there.exists());
    fs::remove_file(s.home.join("ideas.txt")).unwrap();
    s.app.others_take(std::slice::from_ref(&there), true);
    s.app.press("Ctrl+V");
    s.app.wait();
    assert!(s.home.join("ideas.txt").exists());
    assert!(!there.exists());
}

#[test]
fn a_frame_around_files_selects_them() {
    let mut s = home("frame");
    s.app.point_at("explorer.item.studio-notes.txt", 1.5, 0.9);
    s.app.press_button(MouseButton::Left);
    s.app.point_at("explorer.item.Projects", 0.5, 0.5);
    let some = |s: &Screen| {
        ["Projects", "Renders", "Scratch", "studio-notes.txt"]
            .map(|name| s.app.node(&format!("explorer.item.{name}")).selected)
    };
    assert_eq!(some(&s), [true, true, false, true]);
    s.look("pulling");
    s.app.release_button(MouseButton::Left);
    assert_eq!(some(&s), [true, true, false, true]);
    // A click beside the files lets go of them.
    s.app.point_at("explorer.item.studio-notes.txt", 2.5, 0.9);
    s.app.press_button(MouseButton::Left);
    s.app.release_button(MouseButton::Left);
    assert_eq!(s.status().0, "13 items, 4 of them temporary.");
}

/// The names of what shows, as far as they are in the window.
#[test]
fn a_list_that_was_scrolled_sideways_begins_at_its_names_again() {
    let mut s = home("sideways");
    let window = s.app.windows()[0].key.clone();
    s.app.resize(&window, 420.0, 300.0);
    let many = s.home.join("Documents");
    for i in 0..120 {
        fs::write(many.join(format!("page {i}")), "x").unwrap();
    }
    // The part of the first column that isn't cut off.
    let names = |s: &Screen| {
        let column = "explorer.list.column.name";
        s.app.has(column).then(|| s.app.node(column).bounds.width)
    };
    let shape = |s: &mut Screen, name: &str| {
        s.app
            .invoke(&window, &format!("explorer.view.{name}"), "click", None)
            .unwrap();
        s.app.wait();
    };
    s.app.double_click("explorer.item.Documents");
    s.app.wait();
    shape(&mut s, "list");
    s.press("End");
    assert!(!s.app.has("explorer.item.page 0"), "it is far to the right");
    // In the same folder, in another view.
    shape(&mut s, "details");
    assert!(names(&s) >= Some(130.0), "{:?}", names(&s));
    shape(&mut s, "list");
    s.press("End");
    // In another folder, whose details only get too wide in a smaller window, or with the search.
    s.app.resize(&window, 900.0, 300.0);
    s.press("Alt+Left");
    shape(&mut s, "details");
    s.press("Alt+Right");
    s.press("End");
    s.press("Alt+Left");
    s.app.resize(&window, 420.0, 300.0);
    assert!(names(&s) >= Some(130.0), "{:?}", names(&s));
    s.app.resize(&window, 900.0, 300.0);
    s.press("F3");
    s.app.type_text("walk");
    s.press("Return");
    assert_eq!(s.app.node("explorer.status").name, "2 items found");
    s.look("found");
    assert!(names(&s) >= Some(130.0), "{:?}", names(&s));
}

#[test]
fn search_finds_what_only_the_menu_of_a_folder_has() {
    let mut s = home("commands");
    let window = s.app.windows()[0].key.clone();
    let keep = "explorer.keep-after-restart";
    let offers = |s: &Screen| {
        let commands = s.app.commands(&window);
        let names: Vec<_> = commands.iter().map(|command| &command.id).collect();
        assert!((1..names.len()).all(|at| !names[..at].contains(&names[at])));
        commands.iter().any(|command| command.id == keep)
    };
    assert!(!offers(&s), "nothing is selected");
    s.app.click("explorer.item.Scratch");
    assert!(offers(&s));
    s.app.invoke(&window, keep, "click", None).unwrap();
    s.app.wait();
    let rule = s
        .service()
        .kept()
        .iter()
        .any(|kept| kept.ends_with("Scratch"));
    assert!(rule || !offers(&s));
}

#[test]
fn before_keys_go_into_the_repository_there_is_a_question() {
    let mut s = screen("keys", &[("id_ed25519", 411, "24 10:00")], &["~"], |_| {});
    s.menu("explorer.item.id_ed25519", "explorer.include-in-repo");
    s.look("include");
    s.click("include.confirm");
    assert_eq!(s.service().rule("~/id_ed25519"), Some((true, true)));
}

#[test]
fn questions_look_like_the_mock() {
    let mut s = home("questions");
    s.menu("explorer.item.shopping.txt", "explorer.include-in-repo");
    assert_eq!(s.service().rule("~/shopping.txt"), Some((true, false)));
    s.menu("explorer.item.shopping.txt", "explorer.move-to-trash");
    s.menu("explorer.item.Builds", "explorer.move-to-trash");
    s.click("explorer.to.:trash");
    s.look("trash");
    s.click("trash.empty");
    s.look("empty-trash");
    assert_eq!(s.app.sounds, ["question"]);
    s.press("Escape");
    s.click("trash.item.0");
    s.click("trash.put-back");
    assert!(s.home.join("Builds").exists());
    s.click("trash.empty");
    s.click("alert.erase");
    assert_eq!(s.app.sounds, ["question", "question", "trash"]);
}

#[test]
fn earlier_versions_and_cleared_files() {
    let mut s = home("earlier");
    s.service().versions = vec![
        common::version("c2", "Warmer evenings", "2026-12-24T11:06:00+01:00"),
        common::version("c1", "Firefox and printing", "2026-12-21T18:40:00+01:00"),
        common::version("c0", "Plain blue wallpaper", "2026-12-12T21:17:00+01:00"),
    ];
    s.service().cleared = vec![
        common::cleared("a", "~/Scratch/walk-00.mp4", "2026-12-30T15:00:00+01:00"),
        common::cleared("b", "~/Scratch/try-lamp.png", "2026-12-30T15:00:00+01:00"),
        common::cleared("c", "~/meeting.txt", "2026-12-28T15:00:00+01:00"),
    ];
    s.menu(
        "explorer.item.studio-notes.txt",
        "explorer.earlier-versions",
    );
    s.look("versions");
    s.press("Escape");
    s.click("explorer.menu.tools");
    s.click("explorer.cleared-away");
    s.click("cleared.item.0");
    s.look("cleared");
}

#[test]
fn properties_look_like_the_mock() {
    let mut s = home("props");
    s.service().versions = vec![
        common::version("c2", "Warmer evenings", "2026-12-24T09:12:00+01:00"),
        common::version("c1", "Notes for scene 4", "2026-12-19T16:30:00+01:00"),
        common::version("c0", "Shot list and printer", "2026-12-16T10:08:00+01:00"),
    ];
    s.menu("explorer.item.Scratch", "explorer.properties");
    assert_eq!(s.app.size_of("properties:~/Scratch"), (404.0, 417.0));
    s.look("folder");
    s.click("properties.encrypt");
    assert!(s.app.node("properties.keep").disabled);
    assert!(!s.app.node("properties.apply").disabled);
    s.look("folder-changed");
    s.click("properties.cancel");
    s.menu("explorer.item.studio-notes.txt", "explorer.properties");
    s.look("file");
    s.click("properties.1");
    s.look("versions");
    assert!(!s.app.node("properties.restore").disabled);
    s.click("properties.cancel");
    s.app.click("explorer.item.Scratch");
    s.app.click_with(
        "explorer.item.Documents",
        MouseButton::Left,
        doma_toolkit::Mods::CTRL,
    );
    s.menu("explorer.item.Scratch", "explorer.properties");
    s.look("several");
}

#[test]
fn the_apps_of_a_folder_look_like_the_picture() {
    let mut s = home("apps");
    s.service().answers.apps = common::reaching();
    s.menu("explorer.item.Scratch", "explorer.properties");
    s.click("properties.1");
    s.click("properties.apps.1");
    s.look("folder");
    for scale in [1.0, 1.5] {
        s.app.set_scale(scale);
        s.look(&format!("folder-{scale}"));
    }
    s.app.set_scale(2.0);
    assert_eq!(s.app.node("properties.apps.1").name, "KeePassXC");
    s.click("properties.apps.change");
    s.look("change");
    s.click("right.answer.3");
    s.click("right.ok");
    assert!(!s.app.node("properties.apply").disabled);
    s.click("properties.apps.add");
    s.look("add");
    assert!(s.app.node("right.ok").disabled);
    s.click("right.app");
    s.click("right.app.0");
    s.click("right.ok");
    assert_eq!(s.app.node("properties.apps.0").name, "Blender");
    s.click("properties.apps.close-folder");
    s.look("changed");
    s.click("properties.ok");
    let answers = s.service().answers.clone();
    assert_eq!(answers.everywhere.closed_folders, ["~/Scratch"]);
    // The answer of GIMP is for the folder around this one.
    s.app.double_click("explorer.item.Projects");
    s.app.wait();
    s.menu("explorer.item.film", "explorer.properties");
    s.click("properties.1");
    s.click("properties.apps.1");
    assert!(s.app.node("properties.apps.remove").disabled);
    s.look("around");
}

#[test]
fn a_folder_is_protected_in_its_properties() {
    let mut s = home("protected");
    s.menu("explorer.item.Scratch", "explorer.properties");
    s.click("properties.2");
    s.look("free");
    s.click("properties.protect");
    s.click("properties.protect.who.2");
    s.click("properties.protect.allow");
    // The list has only the parts of Doma here.
    s.click("protected.pick.other");
    s.app.type_text("bash");
    s.app.wait();
    assert!(s.app.node("protected.pick.ok").disabled);
    s.look("no-shell");
    s.app.press("Ctrl+A");
    s.app.type_text("restic");
    s.app.wait();
    s.look("careful");
    s.app.press("Return");
    s.app.wait();
    assert_eq!(s.app.node("properties.protect.who.6").name, "restic");
    for scale in [1.0, 1.5, 2.0] {
        s.app.set_scale(scale);
        s.look(&format!("folder-{scale}"));
    }
    s.click("properties.ok");
    let programs = s.service().guard.rules().programs("~/Scratch");
    assert_eq!(programs.len(), 6);
    // The computer has no guard that answers.
    s.service().guard_is_gone = Some(doma_protected_windows::service::GONE.into());
    let gone = s.service().protection();
    s.hears(gone);
    s.menu("explorer.item.Scratch", "explorer.properties");
    s.click("properties.2");
    assert!(s.app.node("properties.protect").disabled);
    s.look("gone");
}

#[test]
fn drives_and_the_trash_have_a_sheet_too() {
    let mut s = home("sheets");
    s.hears(News::Drives(vec![Drive {
        id: "sdb1".into(),
        label: "Photos".into(),
        size: 64_000_000_000,
        mounted: Some(s.home.join("Pictures")),
        locked: false,
        icon: "usb",
        ..Drive::default()
    }]));
    s.app.click("explorer.up");
    s.menu("explorer.item.Photos", "explorer.properties");
    s.app
        .wait_until("somebody has looked", |app| app.has("properties.full"));
    s.look("drive");
    s.click("properties.cancel");
    // Home and the Trash aren't among the disks, but beside My Computer in the tree.
    assert!(!s.app.has("explorer.item.Trash") && !s.app.has("explorer.item.Home"));
    s.click("explorer.folders");
    s.menu("explorer.tree.:trash", "explorer.properties");
    assert!(s.app.node("properties.empty").disabled);
    s.look("trash");
}

/// A computer with one disk, a stick that is open, and one that is locked. The numbers are made up.
fn computer(name: &'static str) -> Screen {
    let mut s = home(name);
    let stick = |id: &str, label: &str, mounted: Option<PathBuf>| Drive {
        id: id.into(),
        label: label.into(),
        size: 32_000_000_000,
        locked: mounted.is_none(),
        mounted,
        icon: "usb",
        maker: "SanDisk Ultra".into(),
        ..Drive::default()
    };
    s.hears(News::Drives(vec![
        stick("sdb1", "TRAVEL", Some(s.home.join("Pictures"))),
        stick("sdc1", "", None),
    ]));
    s.click("explorer.up");
    let local = Drive::local("Samsung MZNLN512".into(), "sda".into());
    s.hears(News::LocalDisk(Some(local)));
    numbers(&mut s);
    s
}

/// Windows beside Doma, and other disks that are built in.
#[test]
fn other_disks_of_the_computer_are_there_too() {
    let mut s = home("disks");
    let part = |id: &str, whole: &str, label: &str, size: u64, mounted: Option<&str>| Drive {
        id: id.into(),
        label: label.into(),
        size: size * 1_000_000_000,
        mounted: mounted.map(|name| s.home.join(name)),
        icon: "storage",
        maker: "Crucial CT1000P3".into(),
        whole: whole.into(),
        ..Drive::default()
    };
    let drives = vec![
        Drive {
            windows: true,
            ..part("sda3", "sda", "", 300, None)
        },
        part("sda4", "sda", "Games", 699, Some("Music")),
        part("sdb1", "sdb", "Archive", 3000, Some("Videos")),
        Drive {
            locked: true,
            ..part("sdc1", "sdc", "", 1000, None)
        },
        Drive {
            icon: "sd-card",
            maker: String::new(),
            ..part("sdd1", "sdd", "EOS_DIGITAL", 64, Some("Pictures"))
        },
    ];
    let numbers = [
        ("Music", 699, 265),
        ("Videos", 3000, 152),
        ("Pictures", 64, 21),
    ];
    let numbers = numbers.map(|(name, all, free)| (s.home.join(name), all, free));
    s.hears(News::Drives(drives));
    s.click("explorer.up");
    let local = Drive::local("Samsung SSD 990 PRO 1TB".into(), "nvme0n1".into());
    s.hears(News::LocalDisk(Some(local)));
    for (place, all, free) in [(PathBuf::from("/"), 999, 612)].into_iter().chain(numbers) {
        let (all, free) = (all * 1_000_000_000, free * 1_000_000_000);
        let full = Some(Fullness { all, free });
        s.hears(News::Full { place, full });
    }
    s.click("explorer.item.Windows");
    for scale in [1.0, 1.5, 2.0] {
        s.app.set_scale(scale);
        s.app.wait();
        s.look(&format!("tiles-{scale}"));
    }
    // It can be opened, and not be taken out.
    s.app.right_click("explorer.item.Games");
    let menu = s.app.open_menu().into_iter().map(|item| item.text);
    let menu: Vec<String> = menu.collect();
    assert_eq!(menu, ["Open", "Open in new window", "", "Properties"]);
    s.press("Escape");
    s.app.right_click("explorer.item.EOS_DIGITAL");
    let menu = s.app.open_menu().into_iter().map(|item| item.text);
    assert!(menu.collect::<Vec<_>>().contains(&"Eject".to_owned()));
    s.press("Escape");
    s.click("explorer.item.Windows");
    s.click("explorer.views");
    s.click("explorer.view.details");
    s.look("details");
    s.click("explorer.pane.properties");
    assert_eq!(s.app.node("properties.holds").name, "Windows");
    assert_eq!(s.app.node("properties.shares").name, "Games");
    s.look("properties");
}

fn numbers(s: &mut Screen) {
    let stick = s.home.join("Pictures");
    for (place, all, free) in [(PathBuf::from("/"), 511, 392), (stick, 31, 2)] {
        let (all, free) = (all * 1_000_000_000, free * 1_000_000_000);
        let full = Some(Fullness { all, free });
        s.hears(News::Full { place, full });
    }
}

#[test]
fn my_computer_shows_how_full_each_disk_is() {
    let mut s = computer("computer");
    for scale in [1.0, 1.5, 2.0] {
        s.app.set_scale(scale);
        s.app.wait();
        s.look(&format!("tiles-{scale}"));
    }
    s.app.set_scale(1.0);
    assert_eq!(s.app.node("explorer.status").name, "3 items");
    // The whole tile can be clicked, also on its bar, and the arrow keys go to the one beside it.
    s.app.point_at("explorer.item.Local Disk", 0.6, 0.45);
    s.app.click("explorer.item.Local Disk");
    s.app.wait();
    assert!(s.app.node("explorer.item.Local Disk").selected);
    assert_eq!(s.app.node("explorer.free").name, "392 GB free");
    s.look("chosen");
    s.press("Right");
    assert!(s.app.node("explorer.item.TRAVEL").selected);
    assert_eq!(s.app.node("explorer.free").name, "2.0 GB free");
    s.press("Down");
    s.press("Home");
    assert!(s.app.node("explorer.item.Local Disk").selected);
    s.click("explorer.views");
    s.click("explorer.view.details");
    numbers(&mut s);
    for scale in [1.0, 1.5, 2.0] {
        s.app.set_scale(scale);
        s.app.wait();
        s.look(&format!("details-{scale}"));
    }
    s.app.set_scale(1.0);
    s.click("explorer.pane.properties");
    s.look("properties");
    s.click("properties.cancel");
    s.press("Return");
    assert_eq!(s.app.windows()[0].title, "Local Disk");
    assert!(s.app.has("explorer.to.~"), "the pane leads to Home");
    s.look("opened");
}

#[test]
fn a_file_that_is_there_already() {
    let mut s = home("more");
    s.app.click("explorer.item.shopping.txt");
    s.press("Alt+C");
    fs::write(s.home.join("Scratch/shopping.txt"), "the one there").unwrap();
    s.app.double_click("explorer.item.Scratch");
    s.app.wait();
    s.app.press("Alt+V");
    s.app
        .wait_until("the question is there", |app| app.has("question.text"));
    s.look("conflict");
    s.app.click("question.keep-both");
    s.app.wait();
    assert!(s.home.join("Scratch/shopping 2.txt").exists());
}

#[test]
fn of_two_versions_of_a_day_the_question_names_the_newer_one() {
    let mut s = home("newer");
    let there = s.home.join("Scratch/shopping.txt");
    let mut lines = |hours: i64| {
        fs::write(&there, "the one there").unwrap();
        let time: jiff::Timestamp = "2026-12-23T10:00:00Z".parse().unwrap();
        let time = Duration::from_secs((time.as_second() + hours * 3600) as u64);
        let time = SystemTime::UNIX_EPOCH + time;
        fs::File::open(&there).unwrap().set_modified(time).unwrap();
        s.app.click("explorer.item.shopping.txt");
        s.press("Alt+C");
        s.app.double_click("explorer.item.Scratch");
        s.app.wait();
        s.app.press("Alt+V");
        s.app
            .wait_until("the question is there", |app| app.has("question.text"));
        s.look(&format!("by-{hours}"));
        let line = |at| s.app.node(&format!("question.more.{at}")).name;
        let lines = [line(0), line(1)];
        s.click("question.skip");
        s.press("Alt+Left");
        lines
    };
    let (there, new) = ("The one there", "The one you bring");
    let (newer, much) = (" is newer", ": 1 KB, yesterday");
    assert_eq!(
        lines(-1),
        [
            format!("{there}{much} 09:00."),
            format!("{new}{newer}{much} 10:00.")
        ]
    );
    assert_eq!(
        lines(1),
        [
            format!("{there}{newer}{much} 11:00."),
            format!("{new}{much} 10:00.")
        ]
    );
    assert_eq!(
        lines(0),
        [
            format!("{there}{much} 10:00."),
            format!("{new}{much} 10:00.")
        ]
    );
}

/// Every picture of a link says that it is one, and says it in a corner of the icon.
#[test]
fn a_link_has_an_arrow_wherever_it_shows() {
    const DATA: Data = &[
        ("Kept/", 0, "24 10:00"),
        ("Kept/a.txt", 1_000, "24 10:00"),
        ("Desktop/", 0, "24 10:00"),
        ("Desktop/a.txt", 1_000, "24 10:00"),
        ("Scratch/", 0, "24 10:00"),
        ("Scratch/a.txt", 1_000, "24 10:00"),
    ];
    /// How many pixels of a file are different once it is a link.
    fn changed(s: &mut Screen, window: &str, link: &Path) -> usize {
        let list = if window == "desktop" {
            window
        } else {
            "explorer"
        };
        let id = format!("{list}.item.a.txt");
        s.app.wait_until("the file shows", |app| app.has(&id));
        let look = |app: &mut Harness<ExplorerApp<Fake>>| {
            let place = app.node(&id).bounds;
            let picture = app.picture_of(window);
            let (from, to) = (place.x as u32, (place.x + place.width) as u32);
            // The clock of a small icon hangs below it, and so does the arrow beside it.
            let rows = place.y as u32..(place.y + place.height) as u32 + 1;
            let all = rows.flat_map(|y| (from..to).map(move |x| (x, y)));
            all.map(|(x, y)| picture.pixel(x, y)).collect::<Vec<_>>()
        };
        let file = look(&mut s.app);
        fs::rename(link, link.with_file_name(".b.txt")).unwrap();
        std::os::unix::fs::symlink(".b.txt", link).unwrap();
        s.app
            .wait_until("the arrow shows", |app| app.has(&id) && look(app) != file);
        s.look("arrow");
        let arrow = look(&mut s.app);
        fs::rename(link.with_file_name(".b.txt"), link).unwrap();
        s.app.wait_until("it is a file again", |app| {
            app.has(&id) && look(app) == file
        });
        arrow.iter().zip(&file).filter(|(a, b)| a != b).count()
    }
    for (folder, kept) in [("Kept", true), ("Scratch", false)] {
        let mut s = screen("links", DATA, &[&format!("~/{folder}")], |service| {
            service.keeps(&["~/Kept", "~/Desktop"]);
        });
        let link = s.home.join(folder).join("a.txt");
        let window = s.app.windows()[0].key.clone();
        for (view, size) in [
            ("large-icons", 11),
            ("small-icons", 8),
            ("list", 8),
            ("details", 8),
        ] {
            let command = format!("explorer.view.{view}");
            s.app.invoke(&window, &command, "click", None).unwrap();
            s.app.wait();
            let count = changed(&mut s, &window, &link);
            // Most of the square is on the white ground or on a white sheet.
            assert!(
                (size * 3..=size * size).contains(&count),
                "{view}, kept: {kept}: {count}"
            );
        }
    }
    let mut s = desk("links-desktop", DATA);
    let link = s.home.join("Desktop/a.txt");
    s.app.wait_until("the wallpaper is there", |app| {
        let picture = app.picture_of("desktop");
        picture.pixel(0, 0) != picture.pixel(picture.width - 1, 0)
    });
    let count = changed(&mut s, "desktop", &link);
    assert!((33..=121).contains(&count), "{count}");
}

#[test]
fn a_file_is_sent_to_another_device() {
    let mut s = home("send");
    let device = |id: &str, name: &str, icon| Device {
        id: id.into(),
        name: name.into(),
        icon,
    };
    s.hears(News::Devices(Some(vec![
        device("n-desktop", "desktop", "computer"),
        device("n-pixel", "pixel", "phone"),
    ])));
    s.app.right_click("explorer.item.shopping.txt");
    s.app.hover("explorer.send-to");
    s.app.wait_until("the devices are there", |app| {
        app.has("explorer.send-to.n-pixel")
    });
    s.look("devices");
    s.click("explorer.send-to.n-pixel");
    let work = s.service().sending.expect("nothing was sent");
    let progress = Progress {
        files: 1,
        bytes: 40_000_000,
        bytes_done: 10_000_000,
        name: "shopping.txt".into(),
        ..Progress::default()
    };
    s.hears(News::Progress { work, progress });
    // It takes longer than a moment.
    s.app.pass(Duration::from_millis(500));
    let amount = "0 of 1 file, 10 MB of 40 MB";
    assert_eq!(s.app.node("work.amount").name, amount);
    s.look("progress");
    let done = Sent {
        left: vec![(s.home.join("shopping.txt"), "pixel is offline.".into())],
        stopped: false,
    };
    s.hears(News::Sent { work, done });
    assert!(!s.app.has("work.progress"));
    let text = "shopping.txt wasn't sent to pixel.";
    assert_eq!(s.app.node("alert.text").name, text);
    s.look("offline");
}

#[test]
fn an_encrypted_drive_asks_for_its_password() {
    let mut s = home("drive");
    s.hears(News::Drives(vec![Drive {
        id: "sdb1".into(),
        label: "Backup".into(),
        size: 2_000_000_000_000,
        mounted: None,
        locked: true,
        icon: "usb",
        ..Drive::default()
    }]));
    s.click("explorer.up");
    s.app.double_click("explorer.item.Backup");
    s.app.wait();
    assert!(s.app.node("unlock.open").disabled);
    s.app.type_text("a long one");
    s.app.wait();
    s.look("password");
    assert!(!s.app.node("unlock.open").disabled);
    // Wrong: it says so, and the field is ready for the next try.
    s.press("Return");
    s.hears(News::Unlocked {
        drive: "sdb1".into(),
        result: Err("That isn't the password of this drive".into()),
    });
    s.look("wrong");
    assert!(s.app.node("unlock.password").focused);
    s.press("Escape");
    assert_eq!(s.app.windows().len(), 1);
}

#[test]
fn the_pane_begins_at_its_top_for_everything_new() {
    let mut s = screen(
        "pane",
        &[("Music/", 2, "24 10:00"), ("Scratch/", 2, "24 10:00")],
        &["~"],
        |_| {},
    );
    s.app.resize("~", 600.0, 240.0);
    // How much of its heading shows.
    let top = |s: &Screen| s.app.node("explorer.pane").children[0].bounds.height;
    s.app.click("explorer.item.Scratch");
    let before = top(&s);
    s.app.scroll("explorer.pane", 200.0);
    assert!(top(&s) < before, "it scrolls");
    s.app.click("explorer.item.Music");
    assert_eq!(top(&s), before);
}

#[test]
fn every_state_of_a_folder_looks_right() {
    let mut s = screen(
        "states",
        &[("empty/", 0, "24 10:00"), ("Documents/", 2, "24 10:00")],
        &["~/empty"],
        |s| {
            s.keeps(&["~/Documents"]);
        },
    );
    assert_eq!(s.app.node("explorer.empty").name, "This folder is empty");
    s.look("empty");
    let long = "a very long name that nobody would give a file unless a web page did it for them "
        .repeat(2);
    fs::write(s.home.join("empty").join(format!("{long}.txt")), "x").unwrap();
    s.app
        .wait_until("it shows", |app| !app.has("explorer.empty"));
    s.look("long");
    s.app.resize("~/empty", 300.0, 200.0);
    s.look("narrow");
    s.app.resize("~/empty", 210.0, 110.0);
    s.look("smallest");
    s.app.set_scale(1.5);
    s.look("large");
}

/// The desktop of the mock.
fn desk(name: &'static str, data: Data) -> Screen {
    let mut s = screen(name, data, &["--desktop"], |service| {
        service.setup.keep.folders = ["Desktop", "Documents", "Projects"]
            .map(|name| format!("~/{name}"))
            .to_vec();
    });
    s.app.resize("desktop", 1440.0, 900.0);
    s.app.wait();
    s
}

#[test]
fn folder_windows_return_only_in_the_same_session() {
    let mut s = desk("desk-sign-in", HOME);
    s.app.double_click("desktop.item.Home");
    s.app.wait();
    let mut saved = s.app.saved();
    let keys = |s: &Screen| {
        s.app
            .windows()
            .iter()
            .map(|w| w.key.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&s), ["desktop", "~"]);

    // A replacement of Explorer during this session keeps the folder.
    s.app.restart_with(saved.clone());
    s.app.wait();
    assert_eq!(keys(&s), ["desktop", "~"]);

    let mut earlier = saved.clone();
    earlier["app"]["session"] = "previous-sign-in".into();
    s.app.restart_with(earlier);
    s.app.wait();
    assert_eq!(keys(&s), ["desktop"]);

    // After a reboot the sign-in number can be the same again.
    saved["app"]["boot"] = "previous-boot".into();
    s.app.restart_with(saved);
    s.app.wait();
    assert_eq!(keys(&s), ["desktop"]);
}

#[test]
fn the_desktop_looks_like_the_mock() {
    let mut s = desk(
        "desk",
        &[
            ("Projects/", 2, "24 10:00"),
            ("Desktop/idea.txt", 20, "24 10:00"),
            ("Desktop/walk-01.mp4", 20, "24 10:00"),
            ("Desktop/walk with the lamp, take 4.mp4", 20, "24 10:00"),
        ],
    );
    let ids: Vec<(String, f64, f64)> = ["Doma", "Home", "Projects", "idea.txt", "Trash"]
        .iter()
        .map(|name| {
            let at = s.app.node(&format!("desktop.item.{name}")).bounds;
            (name.to_string(), at.x, at.y)
        })
        .collect();
    let there = |name: &str, y: f64| (name.to_string(), 4.0, y);
    assert_eq!(
        ids,
        [
            there("Doma", 12.0),
            there("Home", 87.0),
            there("Projects", 162.0),
            there("idea.txt", 312.0),
            there("Trash", 237.0)
        ]
    );
    let height = |id: &str| s.app.node(id).bounds.height;
    let (computer, home) = (height("desktop.item.Doma"), height("desktop.item.Home"));
    assert_eq!(computer, home, "My Computer is one line");
    s.look("plain");
    s.click("desktop.item.Home");
    assert!(s.app.node("desktop.item.Home").selected);
    s.look("selected");
    // Drags the Home icon away, and it stays there.
    s.app.point_at("desktop.item.Home", 0.5, 0.3);
    s.app.press_button(MouseButton::Left);
    s.app.move_to(500.0, 300.0);
    s.app.move_to(400.0, 200.0);
    s.app.release_button(MouseButton::Left);
    s.app.wait();
    let at = s.app.node("desktop.item.Home").bounds;
    assert!((350.0..=400.0).contains(&at.x) && at.y > 150.0, "{at:?}");
    s.app.restart();
    s.app.wait();
    s.app.resize("desktop", 1440.0, 900.0);
    assert_eq!(s.app.node("desktop.item.Home").bounds, at);
    s.app.right_click("desktop.icons");
    let menu: Vec<String> = s
        .app
        .open_menu()
        .into_iter()
        .map(|item| item.text)
        .collect();
    assert_eq!(
        menu,
        [
            "Arrange icons",
            "",
            "Paste",
            "Undo",
            "",
            "New folder",
            "New text file",
            "Open in Terminal",
            "",
            "Change the wallpaper…",
            "Displays…"
        ]
    );
    s.look("menu");
    s.app.hover("desktop.arrange");
    s.click("desktop.arrange.name");
    assert_eq!(s.app.node("desktop.item.Home").bounds.y, 87.0);
    s.app.double_click("desktop.item.Home");
    s.app.wait();
    let keys: Vec<String> = s.app.windows().iter().map(|w| w.key.clone()).collect();
    assert_eq!(keys, ["desktop", "~"]);
}

#[test]
fn one_click_opens_icons_and_folders_if_the_owner_wants_that() {
    let mut s = desk("desk-one-click", &[("Notes/plan.txt", 20, "24 10:00")]);
    s.app.set_clicks(doma_toolkit::Clicks {
        one_click: true,
        ..Default::default()
    });
    s.app.hover("desktop.item.Trash");
    s.app.pass(std::time::Duration::from_secs(1));
    assert!(s.app.node("desktop.item.Trash").selected);
    s.app.click("desktop.item.Home");
    s.app.wait();
    let keys: Vec<String> = s.app.windows().iter().map(|w| w.key.clone()).collect();
    assert_eq!(keys, ["desktop", "~"]);
    s.app.click("explorer.item.Notes");
    s.app.wait();
    assert_eq!(s.app.windows()[1].title, "Notes");
}

#[test]
fn the_desktop_is_a_folder_too() {
    let mut s = desk("desk-files", &[("Desktop/thought.txt", 20, "24 10:00")]);
    assert!(!s.app.has("desktop.item.Projects"));
    s.click("desktop.item.thought.txt");
    s.app.press("F2");
    s.app.type_text("idea");
    s.look("naming");
    s.app.press("Return");
    s.app.wait_until("it has the new name", |app| {
        app.has("desktop.item.idea.txt")
    });
    s.click("desktop.item.idea.txt");
    s.app.point_at("desktop.item.idea.txt", 0.5, 0.3);
    s.app.press_button(MouseButton::Left);
    s.app.move_to(300.0, 100.0);
    s.app.point_at("desktop.item.Trash", 0.5, 0.5);
    s.app.release_button(MouseButton::Left);
    s.app.wait();
    assert!(!s.home.join("Desktop/idea.txt").exists());
    // The Trash is full now, although its folder wasn't there when the desktop opened.
    s.app.wait_until("the Trash can be emptied", |app| {
        app.right_click("desktop.item.Trash");
        let menu = app.open_menu();
        app.press("Escape");
        menu.iter()
            .any(|item| item.id == "desktop.empty-trash" && !item.disabled)
    });
    s.app
        .wait_until("the icon is gone", |app| !app.has("desktop.item.idea.txt"));
    s.app.right_click("desktop.icons");
    s.click("explorer.new-folder");
    assert!(s.home.join("Desktop/New folder").exists());
    s.app
        .wait_until("it shows", |app| app.has("desktop.item.New folder"));
    // A folder made elsewhere shows as well.
    fs::create_dir(s.home.join("Projects")).unwrap();
    s.app
        .wait_until("Projects shows", |app| app.has("desktop.item.Projects"));
    // Every display has a wallpaper, and one of them the icons.
    let display = |name: &str, x| doma_profile::Display {
        main: false,
        name: name.into(),
        on: true,
        x,
        y: 0,
        width: 1440,
        height: 900,
        refresh: 60_000,
        scale: 1.0,
        rotation: 0,
    };
    s.app.from_desktop(&doma_desktop::ToProgram::Displays {
        list: vec![display("A", 0), display("B", 1440)],
        unconfirmed: false,
        seconds: None,
        screens: Vec::new(),
        projection: None,
        copies: Vec::new(),
        was: None,
    });
    let keys: Vec<String> = s.app.windows().iter().map(|w| w.key.clone()).collect();
    assert_eq!(keys, ["desktop@A", "desktop@B"]);
    s.app.resize("desktop@A", 1440.0, 900.0);
    s.app.activate_window("desktop@A");
    s.click("desktop.item.Home");
    assert!(s.app.node("desktop.item.Home").selected);
}

#[test]
fn at_rest_nothing_is_drawn() {
    let mut s = home("rest");
    let before = s.app.counts();
    s.app.pass(Duration::from_secs(60));
    s.app.wait();
    assert_eq!(s.app.counts().frames, before.frames);
}

#[test]
fn a_mouse_has_more_than_two_buttons() {
    let mut s = home("buttons");
    s.app
        .click_with("explorer.item.Music", MouseButton::Middle, Mods::NONE);
    s.app.wait();
    let titles = |s: &Screen| -> Vec<String> {
        let windows = s.app.windows();
        windows.iter().map(|window| window.title.clone()).collect()
    };
    assert_eq!(titles(&s), ["Home", "Music"]);
    s.app.activate_window("~");
    s.app.double_click("explorer.item.Music");
    s.app.wait();
    s.app.press_button(MouseButton::Back);
    s.app.release_button(MouseButton::Back);
    s.app.wait();
    assert_eq!(titles(&s), ["Home", "Music"]);
    s.app.press_button(MouseButton::Forward);
    s.app.wait();
    assert_eq!(titles(&s), ["Music", "Music"]);
}

#[test]
fn a_right_click_on_the_columns_says_which_of_them_show() {
    let mut s = home("columns");
    s.click("explorer.views");
    s.click("explorer.view.details");
    s.app.right_click("explorer.list.columns");
    s.look("menu");
    let ticked = |s: &Screen| -> Vec<String> {
        let items = s.app.open_menu().into_iter();
        let ticked = items.filter(|item| item.checked == Some(true));
        ticked.map(|item| item.text).collect()
    };
    let usual = [
        "Name",
        "Size",
        "Type",
        "Changed",
        "After restart",
        "Repository",
    ];
    assert_eq!(ticked(&s), usual);
    s.click("explorer.column.name");
    s.click("explorer.column.repository");
    s.app.right_click("explorer.list.columns");
    s.click("explorer.column.created");
    s.app.wait();
    assert!(!s.app.has("explorer.list.column.repository"));
    s.app.click("explorer.list.column.created");
    s.look("created");
    // It is remembered, and counts for the next window as well.
    let saved = s.app.preferences()["habits"]["columns-chosen"].clone();
    assert_eq!(
        saved,
        serde_json::json!({ "created": true, "repository": false })
    );
    s.app.right_click("explorer.list.columns");
    s.click("explorer.column.repository");
    assert!(s.app.has("explorer.list.column.repository"));
}

#[test]
fn tab_goes_on_to_the_next_name() {
    let mut s = home("names");
    s.app.click("explorer.item.studio-notes.txt");
    s.press("F2");
    s.app.type_text("a-lamp");
    s.press("Shift+Tab");
    // The one before, with everything but its ending selected.
    let field = |s: &Screen| {
        let node = s.app.node("explorer.rename.name");
        assert!(node.focused);
        node.value.unwrap_or_default()
    };
    let before = field(&s);
    assert_ne!(before, "studio-notes.txt");
    s.app.type_text("b-lamp");
    s.press("Tab");
    s.press("Escape");
    s.app.wait();
    assert!(s.app.has("explorer.item.a-lamp.txt"));
    let ending = Path::new(&before)
        .extension()
        .map(|it| it.to_string_lossy());
    let ending = ending.map_or_else(String::new, |ending| format!(".{ending}"));
    assert!(s.app.has(&format!("explorer.item.b-lamp{ending}")));
}

#[test]
fn a_list_below_the_address_helps_and_leaves_the_keyboard_alone() {
    let mut s = home("address");
    s.press("F4");
    s.press("Ctrl+A");
    s.app.type_text("~/P");
    s.app.wait();
    let list = |s: &Screen| -> Vec<String> {
        let items = s.app.open_menu().into_iter();
        items.map(|item| item.text).collect()
    };
    let address = |s: &Screen| s.app.node("explorer.address").value.unwrap_or_default();
    assert_eq!(list(&s), ["~/Pictures", "~/Projects"]);
    s.look("list");
    s.app.type_text("r");
    s.app.wait();
    assert_eq!(
        (list(&s), address(&s)),
        (vec!["~/Projects".into()], "~/Pr".into())
    );
    s.press("Tab");
    assert_eq!(address(&s), "~/Projects/");
    assert!(s.app.node("explorer.address").focused);
    // Whoever types goes on behind it.
    s.app.type_text("x");
    assert_eq!(address(&s), "~/Projects/x");
    // The first `Esc` is about the list, and the second one about what was typed.
    s.press("Ctrl+A");
    s.app.type_text("~/Mu");
    s.app.wait();
    assert_eq!(list(&s), ["~/Music"]);
    s.press("Escape");
    assert_eq!((list(&s).len(), address(&s)), (0, "~/Mu".into()));
    s.press("Escape");
    assert_ne!(address(&s), "~/Mu");
    // The arrows choose, and `Return` goes there.
    s.press("F4");
    s.press("Ctrl+A");
    s.app.type_text("~/P");
    s.app.wait();
    s.press("Down");
    s.press("Down");
    s.press("Return");
    assert_eq!(s.app.windows()[0].title, "Projects");
    assert!(list(&s).is_empty());
    // What was typed counts where nothing is chosen.
    s.press("F4");
    s.press("Ctrl+A");
    s.app.type_text("~/Music");
    s.app.wait();
    s.press("Return");
    assert_eq!(s.app.windows()[0].title, "Music");
    // A click elsewhere is a click.
    s.press("F4");
    s.press("Ctrl+A");
    s.app.type_text("~/P");
    s.app.wait();
    s.click("explorer.up");
    assert_eq!(
        (list(&s).len(), s.app.windows()[0].title.as_str()),
        (0, "Home")
    );
}

/// What reads the pictures of these tests, started by them.
#[test]
fn reads_pictures() {
    doma_picture_reader::testing::reader();
}

#[test]
fn pictures_show_themselves_in_frames_and_in_the_pane() {
    doma_picture_reader::testing::read_here("reads_pictures");
    let data: Data = &[
        ("Pictures/notes.txt", 10, "01 10:00"),
        ("Pictures/broken.jpg", 10, "01 10:00"),
        ("Pictures/Summer/", 0, "01 10:00"),
    ];
    let mut s = screen("thumbnails", data, &["~/Pictures"], |_| {});
    let draw = |name: &str, width, height| {
        let picture = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([
                (x * 200 / width) as u8 + 40,
                (y * 200 / height) as u8 + 40,
                140,
            ])
        });
        picture.save(s.home.join("Pictures").join(name)).unwrap();
    };
    draw("wide.png", 900, 300);
    draw("upright.jpg", 400, 700);
    draw("tiny.png", 20, 16);
    s.app
        .wait_until("they show", |app| app.has("explorer.item.wide.png"));
    s.app.wait();
    let view = s.app.node("explorer.item.wide.png").bounds;
    assert_eq!(view.width, 106.0, "the frame, whatever is in it");
    s.look("all");
    s.click("explorer.item.wide.png");
    let preview = s.app.node("explorer.preview").bounds;
    assert_eq!((preview.width, preview.height), (144.0, 48.0));
    // Of several, the first picture. A broken one has none, and that is all that happens.
    s.click("explorer.item.broken.jpg");
    assert!(!s.app.has("explorer.preview"));
    fs::remove_file(s.home.join("Pictures/broken.jpg")).unwrap();
    s.app
        .wait_until("it is gone", |app| !app.has("explorer.item.broken.jpg"));
    s.press("Ctrl+A");
    assert!(s.app.has("explorer.preview"));
    s.look("chosen");
    s.app.set_scale(1.5);
    s.app.wait();
    s.look("large");
}

#[test]
fn repository_marks_follow_the_closest_rule_in_every_view() {
    let mut s = screen(
        "repository",
        &[
            ("Work/Plans/", 1, "22 10:00"),
            ("Work/Notes.txt", 80, "22 10:00"),
            ("Work/Local.txt", 20, "22 10:00"),
        ],
        &["~/Work"],
        |service| {
            service.keeps(&["~/Work"]);
            service.includes("~/Work", true);
            service.includes("~/Work/Plans", false);
            service.leaves_out("~/Work/Local.txt");
        },
    );
    for shape in [
        "large-icons",
        "thumbnails",
        "small-icons",
        "list",
        "details",
    ] {
        s.app
            .invoke("~/Work", &format!("explorer.view.{shape}"), "click", None)
            .unwrap();
        s.app.wait();
        s.look(shape);
        assert!(s.app.has("explorer.git.Plans"));
        assert!(!s.app.has("explorer.lock.Plans"));
        assert!(!s.app.has("explorer.git.Local.txt"));
        assert!(!s.app.has("explorer.lock.Local.txt"));
        if shape == "details" {
            assert!(s.app.has("explorer.list.column.repository"));
        }
        let git = s.app.node("explorer.git.Notes.txt").bounds;
        let lock = s.app.node("explorer.lock.Notes.txt").bounds;
        if matches!(shape, "large-icons" | "thumbnails") {
            assert_eq!(git.x, lock.x);
            assert_eq!(git.y, lock.y + lock.height);
            assert_eq!(git.y, s.app.node("explorer.git.Plans").bounds.y);
        } else {
            assert!(git.x + git.width <= lock.x);
        }
    }
}

#[test]
fn the_3mf_logo_follows_the_usual_app_in_every_view() {
    const DATA: Data = &[
        ("Desktop/part.3MF", 500, "24 10:00"),
        ("Desktop/other.stl", 500, "24 10:00"),
        ("Desktop/files.zip", 500, "24 10:00"),
    ];
    const FIRST: [u8; 4] = [13, 211, 83, 255];
    const SECOND: [u8; 4] = [179, 37, 203, 255];
    let count = |s: &mut Screen, window: &str, colour| {
        s.app
            .picture_of(window)
            .pixels
            .iter()
            .filter(|pixel| **pixel == colour)
            .count()
    };
    for (arg, window) in [("~/Desktop", "~/Desktop"), ("--desktop", "desktop")] {
        let mut s = screen("3mf", DATA, &[arg], |service| {
            service.setup.keep.temporary.push("~/Desktop".into());
        });
        if window == "desktop" {
            s.app.resize(window, 900.0, 620.0);
            s.app.wait();
        }
        let icons = s.home.join(".local/share/icons/hicolor/32x32/apps");
        fs::create_dir_all(&icons).unwrap();
        for (id, colour) in [("first-slicer", FIRST), ("second-slicer", SECOND)] {
            let kinds = if colour == FIRST { "model/3mf;" } else { "" };
            common::install(&s.home, id, id, kinds);
            image::RgbaImage::from_pixel(32, 32, image::Rgba(colour))
                .save(icons.join(format!("{id}.png")))
                .unwrap();
        }
        common::install(&s.home, "no-logo", "No logo", "");
        let choose = |s: &mut Screen, id: &str| {
            s.service()
                .setup
                .open_with
                .insert("model/3mf".into(), id.into());
            s.hears(News::ProfileChanged(vec!["open-with.model/3mf".into()]));
        };
        choose(&mut s, "second-slicer");
        s.look("logo");
        // Only the 3MF file shows this logo. The clock covers part of it.
        assert!((800..1024).contains(&count(&mut s, window, SECOND)));
        s.app.restart();
        if window == "desktop" {
            s.app.resize(window, 900.0, 620.0);
        }
        s.app.wait();
        assert!((800..1024).contains(&count(&mut s, window, SECOND)));
        choose(&mut s, "first-slicer");
        assert_eq!(count(&mut s, window, SECOND), 0);
        assert!((800..1024).contains(&count(&mut s, window, FIRST)));
        if window == "desktop" {
            continue;
        }
        for view in ["small-icons", "list", "details", "thumbnails"] {
            s.app
                .invoke(window, &format!("explorer.view.{view}"), "click", None)
                .unwrap();
            s.app.wait();
            assert!(count(&mut s, window, FIRST) > 140, "{view}");
        }
        // An unavailable choice falls back to the installed handler.
        choose(&mut s, "missing");
        assert!(count(&mut s, window, FIRST) > 140);
        choose(&mut s, "no-logo");
        assert_eq!(count(&mut s, window, FIRST), 0);
        assert_eq!(count(&mut s, window, SECOND), 0);
    }
}

#[test]
fn shortcuts_to_a_folder_and_a_file_can_be_cut_and_pasted_on_the_desktop() {
    let mut s = desk(
        "shortcuts",
        &[
            ("Desktop/", 0, "24 10:00"),
            ("Documents/Drawings/plan.txt", 100, "24 10:00"),
            ("Documents/Notes.txt", 30, "24 10:00"),
        ],
    );
    s.app.double_click("desktop.item.Home");
    s.app.wait();
    s.app.double_click("explorer.item.Documents");
    s.app.wait();
    s.click("explorer.item.Drawings");
    s.app
        .click_with("explorer.item.Notes.txt", MouseButton::Left, Mods::CTRL);
    s.menu("explorer.item.Notes.txt", "explorer.create-shortcut");
    let links = [
        ("Drawings", "Drawings - Shortcut"),
        ("Notes.txt", "Notes - Shortcut.txt"),
    ];
    s.app.wait_until("both shortcuts selected", |app| {
        links.iter().all(|(_, link)| {
            let id = format!("explorer.item.{link}");
            app.has(&id) && app.node(&id).selected
        })
    });
    for (name, _) in links {
        assert!(!s.app.node(&format!("explorer.item.{name}")).selected);
    }
    s.press("Ctrl+X");
    s.app.activate_window("desktop");
    s.click("desktop.icons");
    s.press("Ctrl+V");
    s.app.wait_until("both on the desktop", |app| {
        links
            .iter()
            .all(|(_, link)| app.has(&format!("desktop.item.{link}")))
    });
    for (name, link) in links {
        let desktop = s.home.join("Desktop").join(link);
        assert!(!s.home.join("Documents").join(link).is_symlink());
        assert_eq!(
            fs::read_link(&desktop).unwrap(),
            s.home.join("Documents").join(name)
        );
        assert!(desktop.exists());
        s.click(&format!("desktop.item.{link}"));
        s.menu(&format!("desktop.item.{link}"), "explorer.move-to-trash");
        assert!(!desktop.is_symlink());
    }
    assert!(s.home.join("Documents/Drawings/plan.txt").is_file());
    assert!(s.home.join("Documents/Notes.txt").is_file());
}

#[test]
fn shortcuts_in_a_read_only_folder_offer_the_desktop_and_allow_cancel() {
    use std::os::unix::fs::PermissionsExt;
    let mut s = screen(
        "shortcut-read-only",
        &[("Documents/Notes.txt", 10, "24 10:00")],
        &["~/Documents"],
        |_| {},
    );
    let folder = s.home.join("Documents");
    let target = folder.join("Notes.txt");
    let desktop = s.home.join("Desktop/Notes - Shortcut.txt");
    let permissions = fs::metadata(&folder).unwrap().permissions();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    s.menu("explorer.item.Notes.txt", "explorer.create-shortcut");
    assert_eq!(
        s.app.node("alert.more").name,
        "Create a shortcut to Notes.txt on the desktop instead?"
    );
    s.click("alert.cancel");
    assert!(!desktop.is_symlink());
    s.menu("explorer.item.Notes.txt", "explorer.create-shortcut");
    s.click("alert.create-on-desktop");
    fs::set_permissions(&folder, permissions).unwrap();
    assert_eq!(fs::read_link(desktop).unwrap(), target);
    assert!(!folder.join("Notes - Shortcut.txt").is_symlink());
}
