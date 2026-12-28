//! Software as a window, without a compositor: clicks, keys and pictures.
//!
//! With `DOMA_PICTURES=/some/folder`, every state is drawn into that folder to look at.

use doma_bus::types::{JobState, PendingState};
use doma_software::fake::{FakeDesktop, FakeDoma, FakeShelf};
use doma_software::service::{Ask, Kind, Told, Trouble};
use doma_software::{APP, Software};
use doma_toolkit::Harness;

struct Window {
    app: Harness<Software>,
    desktop: FakeDesktop,
}

impl Window {
    fn open(doma: FakeDoma) -> Window {
        Window::with(FakeDesktop::new(doma, FakeShelf::new()))
    }

    fn with(desktop: FakeDesktop) -> Window {
        let outside = desktop.clone();
        let mut app = Harness::new(APP, move |start, cx| {
            Software::with(outside.clone(), start, cx)
        });
        app.wait();
        Window { app, desktop }
    }

    /// Draws the window into a file, and makes sure that nothing on it is out of date.
    fn picture(&mut self, name: &str) {
        self.app.wait();
        let window = self.app.active_window().to_string();
        assert!(
            self.app.repaint(&window).1 <= 2,
            "{name}: something changed and wasn't drawn"
        );
        if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
            let path = std::path::Path::new(&folder).join(format!("software-{name}.png"));
            self.app.save_picture(path).expect("a picture");
        }
    }

    fn click(&mut self, id: &str) {
        self.app.click(id);
        self.app.wait();
    }

    fn name(&self, id: &str) -> String {
        self.app.node(id).name
    }

    fn value(&self, id: &str) -> String {
        self.app.node(id).value.unwrap_or_default()
    }

    fn asked(&self, ask: &Ask) -> usize {
        self.desktop
            .doma(|doma| doma.asked.iter().filter(|asked| *asked == ask).count())
    }
}

#[test]
fn blender_is_installed_by_clicking() {
    let mut window = Window::open(FakeDoma::new());
    window.picture("start");
    assert_eq!(window.name("software.hint"), "Search finds 3 more.");
    assert_eq!(window.value("software.app.firefox"), "Installed");
    window.click("software.app.blender");
    window.picture("blender");
    assert_eq!(window.name("software.title"), "Blender");

    window.click("software.install");
    assert_eq!(window.app.active_window(), "question");
    window.picture("install");
    window.click("install.computer.thinkpad");
    assert_eq!(
        window.app.node("install.computer.thinkpad").checked,
        Some(false)
    );
    window.click("install.confirm");
    assert_eq!(window.app.active_window(), "software");
    window
        .desktop
        .doma(|doma| doma.progress("job-1", 40, "Building Blender"));
    window.app.wait();
    assert_eq!(window.value("software.progress"), "40 %");
    window.picture("building");

    window
        .desktop
        .doma(|doma| doma.finish("job-1", JobState::Done, None));
    window.app.wait();
    assert_eq!(window.value("software.state"), "built");
    window.picture("built");
    window.click("software.activate");
    window
        .desktop
        .doma(|doma| doma.finish("job-2", JobState::Done, None));
    window.app.wait();
    assert_eq!(window.value("software.app.blender"), "Installed");
    window.picture("installed");
    window.click("software.open");
    assert_eq!(window.asked(&Ask::Open("blender".into())), 1);

    window.click("software.remove");
    window.picture("remove");
    window.click("alert.cancel");
    assert_eq!(window.app.active_window(), "software");
}

#[test]
fn a_restart_is_announced_before_the_click() {
    let mut window = Window::open(FakeDoma::new());
    window.click("software.app.blender");
    window.click("software.install");
    window.click("install.confirm");
    window.desktop.doma(|doma| {
        doma.status.restart = Some("It needs a restart, because the kernel is new.".into());
        doma.finish("job-1", JobState::Done, None);
    });
    window.app.wait();
    assert_eq!(
        window.name("software.needs-restart"),
        "It needs a restart, because the kernel is new."
    );
    window.picture("needs-restart");
    window.desktop.doma(|doma| {
        doma.status.pending[0].state = PendingState::NeedsRestart;
        doma.status.restart = None;
    });
    window.desktop.tell(Told::Changed);
    window.app.wait();
    assert!(!window.app.has("software.needs-restart"));
    window.picture("waits");
}

#[test]
fn everything_works_from_the_keyboard() {
    let mut window = Window::open(FakeDoma::new());
    window.app.type_text("ble");
    window.app.wait();
    assert_eq!(window.name("software.hint"), "1 found");
    window.picture("search");
    // The first match is selected, and Return does the obvious.
    window.app.press("Return");
    window.app.wait();
    assert_eq!(window.app.active_window(), "question");
    window.app.press("Escape");
    window.app.wait();
    assert_eq!(window.app.active_window(), "software");
    window.app.press("Return");
    window.app.wait();
    window.app.press("Return");
    window.app.wait();
    assert_eq!(window.value("software.app.blender"), "Building");
    window
        .desktop
        .doma(|doma| doma.finish("job-1", JobState::Done, None));
    window.app.wait();
    window.app.press("Return");
    window.app.wait();
    assert_eq!(window.asked(&Ask::Activate("sha256-job-1".into())), 1);
}

#[test]
fn arrows_walk_through_the_apps() {
    let mut window = Window::open(FakeDoma::new());
    assert!(!window.app.has("software.title"));
    window.app.press("Down");
    window.app.press("Down");
    window.app.press("Down");
    window.app.wait();
    assert_eq!(window.name("software.title"), "Firefox");
    window.app.press("Up");
    window.app.wait();
    assert_eq!(window.name("software.title"), "Blender");
}

#[test]
fn every_state_has_words() {
    let desktop = FakeDesktop::new(FakeDoma::new(), FakeShelf::new());
    desktop.hold();
    let mut window = Window::with(desktop);
    assert_eq!(window.name("software.nothing"), "Reading the list of apps");
    window.picture("loading");
    window.desktop.release();
    window.app.wait();

    window.app.type_text("nothing like it");
    window.app.wait();
    assert_eq!(
        window.name("software.nothing"),
        "Nothing by that name. Try a shorter word."
    );
    window.picture("nothing");
    window.app.press("Escape");
    window.app.wait();
    window.click("software.app.firefox");

    let gone = Trouble::new(
        Kind::Gone,
        "Doma's profile service has stopped. It starts again by itself.",
    );
    window.desktop.tell(Told::Gone(gone));
    window.app.wait();
    assert!(window.app.node("software.remove").disabled);
    window.picture("gone");
    window.click("software.try-again");
    assert!(!window.app.has("software.service"));

    let desktop = FakeDesktop::new(FakeDoma::new(), FakeShelf::new());
    desktop.break_shelf(Some(
        "The list of apps can't be read: /nix/store/doma/share/doma/catalog.bin is damaged",
    ));
    let mut window = Window::with(desktop);
    window.picture("broken");
    window.desktop.break_shelf(None);
    window.click("software.read-again");
    assert!(window.app.has("software.app.firefox"));
}

#[test]
fn a_failed_build_says_why() {
    let mut window = Window::open(FakeDoma::new());
    window.click("software.app.gimp");
    window.click("software.install");
    window.click("install.confirm");
    let error = "GIMP couldn't be downloaded, because the server didn't answer. Check the network and try again.";
    window.desktop.doma(|doma| {
        doma.finish("job-1", JobState::Failed, Some(error));
        doma.status.pending[0].log = Some(
            "copying path '/nix/store/abc-gimp-3.2' from 'https://cache.nixos.org'...\nwarning: unable to download\n\
             error: unable to download 'https://cache.nixos.org/nar/1x.nar.xz': Couldn't resolve host name (6)\n"
                .into(),
        );
        doma.news.push(Told::Changed);
    });
    window.app.wait();
    assert_eq!(window.name("software.state"), error);
    window.picture("failed");
    window.click("software.undo");
    assert!(!window.app.has("software.going"));
}

#[test]
fn a_trial_shows_how_far_it_is() {
    let mut window = Window::open(FakeDoma::new());
    window.click("software.app.blender");
    window.click("software.try");
    window
        .desktop
        .doma(|doma| doma.progress("job-1", 63, "Downloading Blender, 880 MB of 1.4 GB"));
    window.app.wait();
    window.picture("trying");
    window.desktop.doma(|doma| doma.opened("job-1"));
    window.app.wait();
    assert_eq!(window.value("software.trial"), "open");
    window.picture("tried");
}

#[test]
fn very_long_words_stay_in_their_place() {
    let mut shelf = FakeShelf::new();
    let app = &mut shelf.apps[1];
    app.title = "An App With a Name That Goes On and On Until Nobody Reads It Any More".into();
    app.summary = "It does everything that you can think of, and a few things more that nobody has ever thought of".into();
    app.about = Some("Words and words. ".repeat(60));
    app.maker = Some(
        "The Association of All People Who Have Ever Worked on This App and Their Families".into(),
    );
    app.unfree = true;
    app.insecure = true;
    let mut doma = FakeDoma::with(&["desktop", "a-computer-with-a-very-long-name", "thinkpad"]);
    doma.apps.insert(
        "blender".into(),
        vec!["a-computer-with-a-very-long-name".into(), "thinkpad".into()],
    );
    let mut window = Window::with(FakeDesktop::new(doma, shelf));
    window.click("software.app.blender");
    window.picture("long");
    window.click("software.install");
    window.picture("long-install");
    window.click("install.cancel");
    window.app.resize("software", 560.0, 340.0);
    window.picture("small");
}

#[test]
fn what_is_said_about_another_app_begins_at_its_top() {
    let mut shelf = FakeShelf::new();
    let names = [0, 1].map(|at| {
        let app = &mut shelf.apps[at];
        app.about = Some("Words and words. ".repeat(120));
        format!("software.app.{}", app.name)
    });
    let mut window = Window::with(FakeDesktop::new(FakeDoma::new(), shelf));
    window.app.resize("software", 560.0, 340.0);
    // How much of its name shows.
    let top = |window: &Window| window.app.node("software.title").bounds.height;
    window.click(&names[0]);
    let before = top(&window);
    window.app.scroll("software.title", 300.0);
    assert!(top(&window) < before, "it scrolls");
    window.click(&names[1]);
    assert_eq!(top(&window), before);
}

#[test]
fn an_app_that_the_look_doesnt_know_shows_its_own_icon() {
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("blobby.png");
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/pictures/blender.png"),
        &file,
    )
    .expect("a picture");
    let mut shelf = FakeShelf::new();
    let blobby = shelf.apps.iter_mut().find(|app| app.name == "blobby");
    blobby.expect("it is there").icon_file = Some(file);
    let mut window = Window::with(FakeDesktop::new(FakeDoma::new(), shelf));
    window.app.type_text("blo");
    window.app.wait();
    window.picture("own-icon");
    let pixel = |window: &mut Window| window.app.picture_of("software").pixels.clone();
    let with = pixel(&mut window);
    std::fs::remove_file(folder.path().join("blobby.png")).expect("to remove it");
    window.app.restart();
    window.app.wait();
    assert_ne!(with, pixel(&mut window), "the box of any app instead");
}

#[test]
fn an_app_that_somebody_asks_for_is_in_sight() {
    for (asked, shown) in [
        ("doma:software/steam", "steam"),
        ("kdePackages.kate", "kdePackages.kate"),
    ] {
        let desktop = FakeDesktop::new(FakeDoma::new(), FakeShelf::new());
        let args = vec![asked.to_string()];
        let mut app = Harness::with(APP, 1.0, serde_json::Value::Null, args, move |start, cx| {
            Software::with(desktop.clone(), start, cx)
        });
        app.wait();
        let row = app.node(&format!("software.app.{shown}"));
        let list = app.node("software.apps").bounds;
        assert!(row.selected, "{asked}");
        assert!(
            row.bounds.y + row.bounds.height <= list.y + list.height,
            "{asked}: {:?}",
            row.bounds
        );
    }
}

#[test]
fn the_picture_gives_way_to_a_long_text() {
    let mut shelf = FakeShelf::new();
    // As nixpkgs has it.
    shelf.apps[1].about = Some(
        "Blender is the free and open source 3D creation suite. It supports the entirety of the 3D pipeline \u{2014} \
         modeling, rigging, animation, simulation, rendering, compositing, motion tracking, and video editing."
            .into(),
    );
    let mut doma = FakeDoma::new();
    doma.setup.software.apps.push("blender".into());
    doma.apps
        .insert("blender".into(), vec!["desktop".into(), "thinkpad".into()]);
    let mut window = Window::with(FakeDesktop::new(doma, shelf));
    window.click("software.app.blender");
    window.picture("long-text");
    let list = window.app.node("software.apps").bounds;
    let hint = window.app.node("software.try-hint").bounds;
    assert!(
        hint.y + hint.height <= list.y + list.height,
        "{hint:?} below {list:?}"
    );
}

#[test]
fn it_is_sharp_on_other_displays() {
    let mut window = Window::open(FakeDoma::new());
    window.click("software.app.blender");
    window.app.set_scale(1.5);
    window.picture("scale-150");
    window.click("software.tabs.1");
    assert_eq!(window.name("software.hint"), "1 installed");
    window.picture("installed-only");
    window.click("software.menu.show");
    window.click("software.show.everything");
    assert!(window.app.has("software.app.gimp"));
    window.click("software.menu.help");
    window.click("software.about");
    assert_eq!(window.asked(&Ask::Open("about".into())), 1);
}

#[test]
fn a_visit_asks_first() {
    let mut window = Window::open(FakeDoma::new());
    window
        .desktop
        .doma(|doma| doma.visit("Firefox and printing"));
    window.app.wait();
    window.click("software.app.gimp");
    window.click("software.install");
    window.click("install.confirm");
    assert_eq!(window.app.active_window(), "question");
    window.picture("visit");
    window.click("alert.keep-this-version");
    assert_eq!(window.asked(&Ask::KeepVersion), 1);
    assert_eq!(window.value("software.app.gimp"), "Building");
}

#[test]
fn a_restart_changes_nothing_on_screen() {
    let mut window = Window::open(FakeDoma::new());
    window.app.type_text("vec");
    window.app.wait();
    window.click("software.install");
    let before = window.app.tree();
    window.app.restart();
    window.app.wait();
    assert_eq!(window.app.active_window(), "question");
    assert_eq!(window.app.tree().children.len(), before.children.len());
    window.click("install.cancel");
    assert_eq!(window.name("software.title"), "Inkscape");
}
