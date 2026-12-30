//! The print window as a person sees it, with a made-up print service behind a real socket.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-print --test window` writes a picture of every state.

use doma_print::app::{APP, MAIN, Print, TROUBLE};
use doma_print::work::{Desk, Source};
use doma_printing::fake::{FakeCups, World};
use doma_printing::window::{Ask, Content};
use doma_printing::{Cups, Paper};
use doma_toolkit::{Harness, Picture};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BOAT: &str = include_str!("boat.txt");

struct Studio {
    folder: tempfile::TempDir,
    service: Option<FakeCups>,
    /// What the dialog for files answers.
    chooses: Arc<Mutex<Option<PathBuf>>>,
    /// The names that it was asked with.
    names: Arc<Mutex<Vec<String>>>,
    opened: Arc<Mutex<Vec<(String, String)>>>,
    gone: Arc<AtomicUsize>,
}

impl Studio {
    fn new(world: Option<World>) -> Studio {
        let folder = tempfile::tempdir().unwrap();
        let _runtime = doma_toolkit::enter_runtime();
        let socket = folder.path().join("cups.sock");
        Studio {
            service: world.map(|world| FakeCups::serve(&socket, world).unwrap()),
            folder,
            chooses: Arc::default(),
            names: Arc::default(),
            opened: Arc::default(),
            gone: Arc::default(),
        }
    }

    fn desk(&self, bytes: Vec<u8>) -> Desk {
        let from: Source = Arc::new(Mutex::new(std::io::Cursor::new(bytes)));
        let cups = Cups::at(self.folder.path().join("cups.sock"));
        let (chooses, names) = (self.chooses.clone(), self.names.clone());
        let (opened, gone) = (self.opened.clone(), self.gone.clone());
        Desk {
            cups: cups.patience(Duration::from_secs(5)),
            paper: Paper::A4,
            from,
            choose: Arc::new(move |name, _| {
                names.lock().unwrap().push(name);
                Ok(chooses.lock().unwrap().clone())
            }),
            open: Arc::new(move |app, address| {
                let what = (app.to_owned(), address.to_owned());
                opened.lock().unwrap().push(what);
            }),
            gone: Arc::new(move || {
                gone.fetch_add(1, Ordering::Relaxed);
            }),
        }
    }

    fn open(&self, ask: Ask, bytes: Vec<u8>) -> Harness<Print> {
        let mut app = self.begin(ask, bytes);
        app.settle();
        app
    }

    /// Until the first page can be printed, and not until everything is known.
    fn begin(&self, ask: Ask, bytes: Vec<u8>) -> Harness<Print> {
        self.with_preferences(ask, bytes, json!({}))
    }

    fn with_preferences(&self, ask: Ask, bytes: Vec<u8>, preferences: Value) -> Harness<Print> {
        let desk = self.desk(bytes);
        let mut app =
            Harness::with_preferences(APP, 1.0, Value::Null, vec![], preferences, move |_, cx| {
                Print::new(ask.clone(), desk.clone(), cx)
            });
        app.set_scale(1.5);
        app.wait_until("the page", |app| {
            app.has("print.trouble") || (app.has("print.place") && !app.node("print.go").disabled)
        });
        app
    }

    fn text(
        &self,
        title: &str,
        text: &str,
        selected: Option<std::ops::Range<usize>>,
    ) -> Harness<Print> {
        let what = Content::Text {
            bytes: text.len() as u64,
            selected,
            even: false,
        };
        self.open(ask("notepad", title, what), text.into())
    }

    fn photo(&self) -> Harness<Print> {
        let svg = include_str!("../../../crates/look/assets/wallpapers/harbor.svg");
        let (width, height) = (640, 400);
        let photo = Picture::from_svg(svg, width, height).unwrap();
        let what = Content::Pixels { width, height };
        self.open(ask("paint", "Harbor.png", what), photo.bytes().to_vec())
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.service.as_ref().unwrap().world()
    }

    /// Waits until the program is done with everything.
    fn end(&self, app: &mut Harness<Print>) {
        app.wait_until("the end", |app| app.has_quit() || app.has("print.trouble"));
        assert!(app.has_quit(), "{:?}", app.tree());
        assert_eq!(
            self.gone.load(Ordering::Relaxed),
            1,
            "the app hears once that the window is gone"
        );
    }
}

fn ask(app: &str, title: &str, what: Content) -> Ask {
    Ask {
        app: app.into(),
        window: String::new(),
        title: title.into(),
        what,
    }
}

/// Every state is looked at in all three scales. The harness itself complains about a mistake in the layout.
fn look(app: &mut Harness<Print>, name: &str) {
    for scale in [1.0, 2.0, 1.5] {
        app.set_scale(scale);
        app.settle();
        app.wait();
    }
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        app.save_picture(PathBuf::from(folder).join(format!("{name}.png")))
            .unwrap();
    }
}

fn place(app: &Harness<Print>) -> String {
    app.node("print.place").name.clone()
}

#[test]
fn a_text_is_printed_the_way_the_window_says() {
    let studio = Studio::new(Some(World::quiet()));
    let mut app = studio.text("Boat weekend.txt", BOAT, None);
    app.wait_until("the count", |app| {
        app.has("print.pages.all") && app.node("print.pages.all").name == "All, 2 pages"
    });
    look(&mut app, "text");
    assert_eq!(app.node("print.state").name, "Ready. In the network, Study");
    assert_eq!(place(&app), "Page 1 of 2");
    assert!(app.node("print.back").disabled && app.node("print.pages.selected").disabled);
    assert!(app.has("print.both-sides") && !app.has("print.without-colors"));
    app.click("print.next");
    app.settle();
    assert_eq!(place(&app), "Page 2 of 2");
    look(&mut app, "text-2");
    app.click("print.both-sides");
    app.click("print.landscape");
    app.click("print.foot");
    app.wait();
    app.settle();
    let page = app.node("print.page").bounds;
    assert!(page.width > page.height, "{page:?}");
    look(&mut app, "text-lies");
    app.click("print.go");
    studio.end(&mut app);
    let world = studio.world();
    let order = &world.orders[0];
    assert_eq!(order.number("copies"), Some(1));
    assert_eq!(order.text("sides"), Some("two-sided-short-edge"));
    assert_eq!(order.text("media"), Some("iso_a4_210x297mm"));
    let pdf = String::from_utf8_lossy(&world.files[0]);
    // It lies on paper that stands, as it goes through the printer.
    assert_eq!(pdf.matches("/MediaBox [0 0 595.28 841.89]").count(), 2);
    assert_eq!(world.jobs[0].title, "Boat weekend.txt");
}

#[test]
fn only_some_pages_or_what_is_selected() {
    let studio = Studio::new(Some(World::quiet()));
    let text: String = (1..200).map(|at| format!("Line {at}\n")).collect();
    let mut app = studio.text("lines.txt", &text, Some(0..14));
    app.wait_until("the count", |app| place(app) == "Page 1 of 5");
    app.click("print.which");
    app.press("Ctrl+A");
    app.type_text("2, 4-9");
    app.settle();
    app.wait_until("the page", |app| place(app) == "Page 2 of 5");
    app.click("print.next");
    app.settle();
    assert_eq!(place(&app), "Page 4 of 5");
    look(&mut app, "only");
    for odd in ["7", "two", ""] {
        app.click("print.which");
        app.press("Ctrl+A");
        app.press("Delete");
        app.type_text(odd);
        app.settle();
        assert!(app.node("print.go").disabled, "{odd}");
    }
    app.click("print.pages.selected");
    app.wait_until("the count", |app| place(app) == "Page 1 of 1");
    assert_eq!(app.node("print.pages.all").name, "All, 5 pages");
    look(&mut app, "selected");
    app.click("print.which");
    app.type_text("2, 4-9");
    app.wait_until("the count", |app| place(app).ends_with("of 5"));
    app.press("Return");
    studio.end(&mut app);
    let world = studio.world();
    assert_eq!(world.jobs[0].pages, Some(3));
    assert_eq!(world.orders[0].text("sides"), Some("one-sided"));
}

#[test]
fn a_picture_turns_the_page_and_says_how_large_it_gets() {
    let mut world = World::quiet();
    world.default = "Canon_TS5300".into();
    let studio = Studio::new(Some(world));
    let mut app = studio.photo();
    app.wait_until("the size", |app| place(app).starts_with("The picture"));
    look(&mut app, "picture");
    assert!(app.node("print.landscape").checked == Some(true));
    assert_eq!(place(&app), "The picture is 27.7 × 17.3 cm on paper");
    assert_eq!(
        app.node("print.size.own").name,
        "Its own size, 16.9 × 10.6 cm"
    );
    assert!(!app.has("print.both-sides") && !app.has("print.head"));
    app.click("print.size.own");
    app.click("print.without-colors");
    app.wait();
    app.settle();
    assert_eq!(place(&app), "The picture is 16.9 × 10.6 cm on paper");
    look(&mut app, "picture-own");
    app.click("print.go");
    studio.end(&mut app);
    let world = studio.world();
    assert_eq!(world.orders[0].text("print-color-mode"), Some("monochrome"));
    assert!(String::from_utf8_lossy(&world.files[0]).contains("/Width 640 /Height 400"));
}

#[test]
fn without_a_printer_there_is_a_file() {
    for (world, words, leads) in [
        (
            Some(World::default()),
            "No printer yet.",
            "doma:printers/add",
        ),
        (None, "Printing is off.", ""),
    ] {
        let studio = Studio::new(world);
        let mut app = studio.text("Boat weekend.txt", BOAT, None);
        app.wait_until("the count", |app| place(app) == "Page 1 of 2");
        let name = if leads.is_empty() { "off" } else { "none" };
        look(&mut app, name);
        assert_eq!(app.node("print.go").name, "Save…");
        assert!(!app.has("print.copies"));
        assert!(format!("{:?}", app.tree()).contains(words), "{words}");
        app.click("print.add");
        app.wait();
        let opened = studio.opened.lock().unwrap().clone();
        assert_eq!(opened, [("printers".to_owned(), leads.to_owned())]);
        // Somebody cancels the dialog for files, and the window is still there.
        app.click("print.go");
        app.wait_until("the window", |app| !app.node("print.go").disabled);
        let file = studio.folder.path().join("Boat.pdf");
        *studio.chooses.lock().unwrap() = Some(file.clone());
        app.click("print.go");
        studio.end(&mut app);
        assert_eq!(
            *studio.names.lock().unwrap(),
            ["Boat weekend.pdf", "Boat weekend.pdf"]
        );
        assert!(std::fs::read(&file).unwrap().starts_with(b"%PDF-1.5"));
    }
}

#[test]
fn a_printer_that_goes_away_says_so_and_loses_nothing() {
    let studio = Studio::new(Some(World::quiet()));
    let mut app = studio.text("a.txt", BOAT, None);
    let value = |app: &Harness<Print>| app.node("print.printer").value.unwrap_or_default();
    let first = value(&app);
    app.click("print.printer");
    app.click("print.printer.1");
    let second = value(&app);
    assert_ne!(first, second);
    let is_left = |printer: &doma_printing::fake::Printer| printer.name != second;
    studio.world().printers.retain(is_left);
    app.leave_window(MAIN);
    app.activate_window(MAIN);
    app.wait_until("the default printer", |app| value(app) == first);
    assert_eq!(app.node("print.go").name, "Print");
    // This one goes away while somebody presses the button.
    studio.world().printers.clear();
    app.click("print.go");
    app.wait_until("the words", |app| app.has("print.trouble"));
    assert_eq!(app.node("print.trouble").name, "“a.txt” wasn't printed.");
    let words = format!("{:?}", app.tree());
    assert!(
        words.contains("The printer isn't there any more."),
        "{words}"
    );
    app.press("Return");
    studio.end(&mut app);
}

#[test]
fn printing_can_be_turned_on_while_the_window_is_open() {
    let mut studio = Studio::new(None);
    let mut app = studio.text("a.txt", BOAT, None);
    assert_eq!(app.node("print.go").name, "Save…");
    let socket = studio.folder.path().join("cups.sock");
    let _runtime = doma_toolkit::enter_runtime();
    studio.service = Some(FakeCups::serve(&socket, World::quiet()).unwrap());
    app.leave_window(MAIN);
    app.activate_window(MAIN);
    app.wait_until("the printer", |app| app.node("print.go").name == "Print");
    // Whoever wants a file keeps it.
    app.click("print.printer");
    app.press("End");
    app.press("Return");
    assert_eq!(app.node("print.go").name, "Save…");
    studio.world().printers.pop();
    app.leave_window(MAIN);
    app.activate_window(MAIN);
    app.wait();
    assert_eq!(app.node("print.go").name, "Save…");
}

#[test]
fn paper_and_margins_are_remembered_and_pages_are_not() {
    let studio = Studio::new(Some(World::quiet()));
    let mut app = studio.text("a.txt", BOAT, None);
    app.click("print.margins");
    app.click("print.margins.2");
    app.click("print.paper");
    app.click("print.paper.2");
    app.click("print.both-sides");
    app.click("print.head");
    app.click("print.copies");
    app.press("Ctrl+A");
    app.type_text("3");
    app.click("print.landscape");
    app.wait();
    app.settle();
    app.click("print.go");
    studio.end(&mut app);
    assert_eq!(studio.world().orders[0].number("copies"), Some(3));
    studio.gone.store(0, Ordering::Relaxed);

    let preferences = app.preferences();
    assert_eq!(
        preferences,
        json!({"apps":{"notepad":{
            "margins":"wide","paper":"Letter","both-sides":true,"head":false
        }}})
    );
    let what = Content::Text {
        bytes: BOAT.len() as u64,
        selected: None,
        even: false,
    };
    let mut app = studio.with_preferences(
        ask("notepad", "b.txt", what),
        BOAT.into(),
        preferences.clone(),
    );
    let value = |app: &Harness<Print>, id: &str| app.node(id).value.unwrap_or_default();
    assert_eq!(value(&app, "print.margins"), "Wide, 3 cm");
    assert_eq!(value(&app, "print.paper"), "Letter");
    assert_eq!(value(&app, "print.copies"), "1");
    let on = |app: &Harness<Print>, id: &str| app.node(id).checked == Some(true);
    assert!(on(&app, "print.both-sides") && !on(&app, "print.head") && on(&app, "print.foot"));
    assert!(on(&app, "print.portrait") && on(&app, "print.pages.all"));
    app.press("Escape");
    studio.end(&mut app);
    // Another app has its own.
    let mut app = studio.photo();
    app.set_preferences(preferences);
    assert_eq!(value(&app, "print.margins"), "Narrow, 1 cm");
    assert_eq!(value(&app, "print.paper"), "A4");
}

#[test]
fn print_profile_updates_leave_the_pending_job_and_other_apps_alone() {
    let studio = Studio::new(Some(World::quiet()));
    let mut app = studio.text("private.txt", BOAT, None);
    app.click("print.landscape");
    app.set_preferences(json!({"apps":{"notepad":{"paper":"Letter","head":false}}}));
    assert_eq!(app.node("print.paper").value.as_deref(), Some("Letter"));
    assert_eq!(app.node("print.head").checked, Some(false));
    app.set_preferences(json!({}));
    assert_eq!(app.node("print.paper").value.as_deref(), Some("A4"));
    assert_eq!(app.node("print.head").checked, Some(true));
    assert_eq!(app.node("print.landscape").checked, Some(true));
    app.click("print.foot");
    assert_eq!(app.preferences(), json!({"apps":{}}));
    app.set_preferences(json!({"apps":{"notepad":{"head":false},"viewer":{"paper":"Legal"}}}));
    assert_eq!(app.node("print.foot").checked, Some(false));
    app.click("print.go");
    studio.end(&mut app);
    assert_eq!(
        app.preferences(),
        json!({"apps":{"notepad":{"head":false,"foot":false},"viewer":{"paper":"Legal"}}})
    );
    assert!(!studio.folder.path().join("print.json").exists());
}

#[test]
fn what_does_not_work_says_so_after_the_window_is_gone() {
    let studio = Studio::new(Some(World::quiet()));
    let mut app = studio.text("a.txt", BOAT, None);
    studio.world().manners = doma_printing::fake::Manners::Refuses(0x0403);
    app.click("print.go");
    app.wait_until("the words", |app| app.has("print.trouble"));
    assert_eq!(app.windows().len(), 1);
    assert_eq!(app.active_window(), TROUBLE);
    assert_eq!(app.node("print.trouble").name, "“a.txt” wasn't printed.");
    look(&mut app, "trouble");
    app.press("Return");
    studio.end(&mut app);

    // A picture that nobody can read.
    let studio = Studio::new(Some(World::quiet()));
    let what = Content::file(&studio.folder.path().join("nowhere.png"), 0);
    let app = studio.open(ask("viewer", "a) >>\nb\u{202e}.png", what), Vec::new());
    assert_eq!(
        app.node("print.trouble").name,
        "“a) >> b.png” can't be printed."
    );
}

#[test]
fn the_window_is_there_at_once_however_long_the_text_is() {
    let studio = Studio::new(Some(World::quiet()));
    // No two lines are the same, or the second one would cost nothing.
    let words = "one two three four five six seven eight nine ten ".repeat(8);
    let text: String = (0..9000).map(|at| format!("{at} {words}\n")).collect();
    let what = Content::Text {
        bytes: text.len() as u64,
        selected: None,
        even: true,
    };
    let mut app = studio.begin(ask("notepad", "long.txt", what), text.into());
    // The first page is there, and nobody has counted yet.
    assert_eq!(app.windows()[0].key, MAIN);
    assert_eq!(app.node("print.pages.all").name, "All");
    assert_eq!(place(&app), "Page 1");
    app.press("Escape");
    studio.end(&mut app);
}
