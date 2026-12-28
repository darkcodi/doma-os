//! Printers as a person sees it: clicks and keys through the real layout, with a made-up print service behind a real socket.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-printers --test window` writes a picture of every state.

use doma_printers::app::{APP, Msg, Printers};
use doma_printers::outside::{Known, Outside};
use doma_printing::fake::{FakeCups, Manners, World};
use doma_printing::{Act, Cups};
use doma_toolkit::{Cx, Harness};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HP: &str = "HP_LaserJet_Pro_M404";
const PRINTER: &str = "printers.printer.HP_LaserJet_Pro_M404";
const QUEUE: &str = "queue:HP_LaserJet_Pro_M404";

/// The computer around the windows.
struct Studio {
    folder: tempfile::TempDir,
    service: Mutex<Option<FakeCups>>,
    known: Mutex<Option<Known>>,
    opened: Mutex<Vec<(String, Vec<String>)>>,
    /// The profile service says that something is different.
    changed: Arc<tokio::sync::Notify>,
}

#[derive(Clone)]
struct Pretended(Arc<Studio>);

impl Studio {
    fn cups(&self) -> Cups {
        Cups::at(self.folder.path().join("cups.sock")).patience(Duration::from_secs(2))
    }

    /// Printing is activated.
    fn start(&self, world: World) {
        let _runtime = doma_toolkit::enter_runtime();
        let service = FakeCups::serve(self.cups().socket(), world).unwrap();
        *self.service.lock().unwrap() = Some(service);
    }

    /// Printing is turned on or off, and activated.
    fn switch(&self, world: Option<World>) {
        *self.known.lock().unwrap() = Some(Known {
            on: world.is_some(),
            uncommitted: 1,
        });
        match world {
            Some(world) => self.start(world),
            None => {
                *self.service.lock().unwrap() = None;
                std::fs::remove_file(self.cups().socket()).unwrap();
            }
        }
        self.changed.notify_one();
    }

    fn service(&self) -> FakeCups {
        self.service.lock().unwrap().clone().unwrap()
    }

    fn opened(&self) -> Vec<(String, Vec<String>)> {
        std::mem::take(&mut self.opened.lock().unwrap())
    }
}

impl Outside for Pretended {
    fn listen(&mut self, cx: &mut Cx<Msg>) {
        let studio = self.0.clone();
        cx.listen(|sender| async move {
            loop {
                let known = *studio.known.lock().unwrap();
                sender.send(Msg::Known(known));
                studio.changed.notified().await;
            }
        });
    }

    fn is_there(&self) -> bool {
        self.0.cups().is_there()
    }

    fn follow(&mut self, again: bool, cx: &mut Cx<Msg>) {
        if !again {
            return;
        }
        let (cups, mut changes) = (self.0.cups(), self.0.service().changes());
        cx.listen(|sender| async move {
            loop {
                sender.send(Msg::Look(cups.look().await));
                if changes.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) {
        let cups = self.0.cups();
        cx.spawn(async move { Msg::Did(cups.act(&act).await) });
    }

    fn find(&mut self, turn: u64, cx: &mut Cx<Msg>) {
        let cups = self.0.cups();
        cx.spawn(async move {
            match cups.find(1, |_| {}).await {
                Ok(list) => Msg::Found {
                    turn,
                    list,
                    over: true,
                },
                Err(trouble) => Msg::NotFound { turn, trouble },
            }
        });
    }

    fn add(&mut self, turn: u64, address: String, name: String, place: String, cx: &mut Cx<Msg>) {
        let cups = self.0.cups();
        cx.spawn(async move { Msg::Added(turn, cups.add(&address, &name, &place).await) });
    }

    fn turn_on(&mut self, cx: &mut Cx<Msg>) {
        cx.spawn(async { Msg::TurnedOn(Ok(())) });
    }

    fn open(&mut self, app: &str, what: Vec<String>, _: &mut Cx<Msg>) {
        self.0.opened.lock().unwrap().push((app.into(), what));
    }
}

type App = Harness<Printers>;

fn studio(world: Option<World>) -> Arc<Studio> {
    let studio = Arc::new(Studio {
        folder: tempfile::tempdir().unwrap(),
        service: Mutex::default(),
        known: Mutex::new(Some(Known {
            on: world.is_some(),
            uncommitted: 0,
        })),
        opened: Mutex::default(),
        changed: Arc::default(),
    });
    if let Some(world) = world {
        studio.start(world);
    }
    studio
}

fn open_at(studio: &Arc<Studio>, args: &[&str]) -> App {
    let pretended = Pretended(studio.clone());
    let args = args.iter().map(|arg| (*arg).to_owned()).collect();
    let mut app = Harness::with(APP, 1.0, Value::Null, args, move |start, cx| {
        Printers::with(pretended.clone(), start, cx)
    });
    app.wait();
    app
}

fn open(studio: &Arc<Studio>) -> App {
    let mut app = open_at(studio, &[]);
    app.wait_until("the printers show", |app| app.has(PRINTER));
    app
}

fn picture(app: &mut App, window: &str, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        for (scale, end) in [(1.5, ""), (1.0, "-1x"), (2.0, "-2x")] {
            app.set_scale(scale);
            app.settle();
            let path = Path::new(&folder).join(format!("{name}{end}.png"));
            doma_toolkit::write_png(&app.picture_of(window), path).unwrap();
        }
        app.set_scale(1.0);
        app.settle();
    }
}

/// A command of the menu bar.
fn run(app: &mut App, menu: &str, id: &str) {
    app.click(menu);
    app.click(id);
    app.settle();
}

fn windows(app: &App) -> Vec<String> {
    let windows = app.windows();
    windows.iter().map(|window| window.title.clone()).collect()
}

#[test]
fn the_folder_has_every_printer_and_says_what_it_does() {
    let studio = studio(Some(World::studio()));
    let mut app = open(&studio);
    app.click(PRINTER);
    picture(&mut app, "printers", "folder");
    assert_eq!(app.node("printers.count").name, "3 printers");
    assert_eq!(app.node("printers.state").name, "1 needs you");
    assert_eq!(app.node("printers.does").name, "Printing page 2 of 5");
    studio.service().wish("page hp");
    app.wait_until("the next page prints", |app| {
        app.node("printers.does").name == "Printing page 3 of 5"
    });
    app.click("printers.link.pause");
    app.wait_until("it is paused", |app| {
        app.node("printers.does").name == "Paused"
    });
    app.click("printers.link.go-on");
    app.wait_until("it goes on", |app| {
        app.node("printers.does").name.starts_with("Printing")
    });
    app.click("printers.link.test");
    app.wait();
    assert_eq!(studio.service().world().files.len(), 1);
    app.click("printers.up");
    assert_eq!(studio.opened(), [("settings".to_owned(), vec![])]);
    run(&mut app, "printers.menu.view", "printers.details");
    app.settle();
    picture(&mut app, "printers", "folder-details");
}

#[test]
fn printing_is_off_until_the_owner_turns_it_on() {
    let studio = studio(None);
    let mut app = open_at(&studio, &[]);
    assert_eq!(app.node("printers.off").name, "Printing is off");
    assert_eq!(app.node("printers.state").name, "Everything is committed");
    picture(&mut app, "printers", "off");
    app.click("printers.on");
    app.wait();
    // The same way as an app: the owner sees it in Your changes, and activates it there.
    assert_eq!(studio.opened(), [("changes".to_owned(), vec![])]);
    // Nobody looks for printers without a print service.
    run(&mut app, "printers.menu.file", "printers.add");
    assert_eq!(windows(&app), ["Printers"]);
    // It is in the profile, and later it is there.
    *studio.known.lock().unwrap() = Some(Known {
        on: true,
        uncommitted: 1,
    });
    app.restart();
    app.wait();
    assert_eq!(app.node("printers.off").name, "Printing isn't on yet");
    picture(&mut app, "printers", "not-yet");
    studio.start(World::studio());
    app.restart();
    app.wait_until("the printers show", |app| app.has(PRINTER));
}

#[test]
fn what_waits_can_be_paused_started_again_and_cancelled() {
    let studio = studio(Some(World::studio()));
    let mut app = open(&studio);
    app.double_click(PRINTER);
    app.wait();
    assert_eq!(app.active_window(), QUEUE);
    app.click("queue.document.1");
    picture(&mut app, QUEUE, "queue");
    assert_eq!(app.node("queue.count").name, "2 documents");
    assert_eq!(app.node("queue.state").name, "Ready, 58% toner left");
    let state = |number: i32| {
        let world = studio.service().world().clone();
        let mut jobs = world.jobs.into_iter();
        jobs.find(|job| job.number == number).unwrap().state
    };
    app.click("queue.pause");
    app.wait();
    assert_eq!(
        (state(1), state(2)),
        (4, 5),
        "the next one prints meanwhile"
    );
    app.wait_until("it can go on", |app| !app.node("queue.go-on").disabled);
    app.click("queue.go-on");
    app.wait();
    assert_eq!(state(1), 3);
    app.click("queue.document.2");
    app.click("queue.again");
    app.wait();
    app.press("Delete");
    app.wait();
    assert_eq!(state(2), 7);
    app.wait_until("one is left", |app| {
        app.node("queue.count").name == "1 document"
    });
    run(&mut app, "queue.menu.printer", "queue.printer.pause");
    app.wait_until("the printer is paused", |app| {
        app.node("queue.state").name == "Paused"
    });
    run(&mut app, "queue.menu.printer", "queue.cancel-all");
    app.wait_until("nothing is left", |app| {
        app.node("queue.count").name == "Nothing waits"
    });
    app.close(QUEUE);
    assert_eq!(windows(&app), ["Printers"]);
}

#[test]
fn a_printer_that_needs_nothing_is_added_and_named() {
    let studio = studio(Some(World::quiet()));
    let mut app = open(&studio);
    app.double_click("printers.printer.add");
    app.wait_until("they have answered", |app| app.has("add.found.2"));
    assert!(app.node("add.found.0").selected);
    picture(&mut app, "printers.add", "add-which");
    app.click("add.next");
    app.wait_until("it is ready", |app| app.has("add.name"));
    picture(&mut app, "printers.add", "add-ready");
    app.click("add.default");
    app.press("Shift+Tab");
    app.press("Ctrl+a");
    app.type_text("Color");
    app.press("Return");
    app.wait();
    let world = studio.service().world().clone();
    let new = world.printers.last().unwrap();
    assert_eq!(
        (new.name.as_str(), new.place.as_str()),
        ("Color", "Kitchen")
    );
    assert_eq!(new.id, "Epson_ET-2850");
    assert_eq!(world.default, "Epson_ET-2850");
    assert_eq!(world.files.len(), 1, "the test page");
    app.wait_until("it is in the folder", |app| {
        app.has("printers.printer.Epson_ET-2850")
    });
    assert_eq!(windows(&app), ["Printers"]);
}

#[test]
fn a_driver_is_named_and_an_address_without_a_printer_too() {
    let studio = studio(Some(World::quiet()));
    let away = "ipp://10.0.0.9/ipp/print";
    studio.service().world().away.push(away.into());
    let mut app = open(&studio);
    app.double_click("printers.printer.add");
    app.wait_until("they have answered", |app| app.has("add.found.2"));
    // The Xerox is there twice, over IPP and as a device on USB, and needs nothing.
    app.double_click("add.found.2");
    assert!(
        app.node("add.driver").name.starts_with(
            "Samsung ML-1640 can't print without one, and Doma can't add drivers yet."
        )
    );
    picture(&mut app, "printers.add", "add-driver");
    app.click("add.back");
    app.click("add.by-address");
    assert!(app.node("add.next").disabled);
    app.type_text("10.0.0.9");
    app.press("Return");
    app.wait();
    assert!(app.node("add.says").name.starts_with("Nobody answers"));
    picture(&mut app, "printers.add", "add-address");
    app.press("Ctrl+a");
    app.type_text("10.0.0.10");
    app.press("Return");
    app.wait_until("it is ready", |app| app.has("add.name"));
    let count = || studio.service().world().printers.len();
    assert_eq!(count(), 4);
    // Whoever changes their mind has no new printer.
    app.press("Escape");
    app.wait();
    assert_eq!((count(), windows(&app).len()), (3, 1));
}

#[test]
fn properties_count_when_a_field_is_left() {
    let studio = studio(Some(World::quiet()));
    let mut app = open(&studio);
    app.click(PRINTER);
    app.press("Alt+Return");
    app.wait();
    picture(&mut app, "properties:HP_LaserJet_Pro_M404", "properties");
    assert_eq!(app.node("printer.paper").name, "A4, A5, letter");
    assert_eq!(app.node("printer.sides").name, "Yes");
    app.click("printer.place");
    app.press("Ctrl+a");
    app.type_text("Attic");
    app.press("Tab");
    app.wait();
    let of = |id: &str| {
        let world = studio.service().world().clone();
        world.printers.into_iter().find(|p| p.id == id).unwrap()
    };
    assert_eq!(of(HP).place, "Attic");
    app.click("printer.name");
    app.press("Ctrl+a");
    app.type_text("Laser");
    app.press("Escape");
    app.wait();
    assert_eq!(of(HP).name, "Laser");
    app.click("printers.printer.Canon_TS5300");
    app.click("printers.link.properties");
    app.click("printer.default");
    app.wait();
    assert_eq!(studio.service().world().default, "Canon_TS5300");
    app.click("printer.close");
    app.press("Delete");
    assert_eq!(app.node("ask").name, "Remove “Canon TS5300”?");
    app.click("ask.remove");
    app.wait_until("it is gone", |app| {
        !app.has("printers.printer.Canon_TS5300")
    });
}

/// What the balloon and the tray lead to.
#[test]
fn an_address_opens_only_the_window_of_that_printer() {
    let studio = studio(Some(World::studio()));
    let address = "doma:printers/queue/Canon_TS5300";
    let mut app = open_at(&studio, &[address]);
    app.wait_until("its window opens", |app| windows(app) == ["Canon TS5300"]);
    assert_eq!(app.node("queue.state").name, "Has no paper");
    app.call(&[]);
    app.wait_until("the folder opens", |app| windows(app).len() == 2);
}

#[test]
fn a_service_that_does_not_work_is_said_once() {
    let studio = studio(Some(World::studio()));
    studio.service().world().manners = Manners::Refuses(0x0507);
    let mut app = open_at(&studio, &[]);
    app.wait_until("it says so", |app| app.has("printers.try-again"));
    picture(&mut app, "printers", "trouble");
    studio.service().world().manners = Manners::Good;
    app.click("printers.try-again");
    app.wait_until("the printers show", |app| app.has(PRINTER));
    app.click(PRINTER);
    studio.service().world().manners = Manners::Refuses(0x0403);
    app.click("printers.link.test");
    app.wait();
    assert_eq!(app.node("ask").name, "The printer didn't do that");
}

#[test]
fn printing_that_is_turned_off_leaves_nothing_about_printers() {
    let studio = studio(Some(World::studio()));
    let mut app = open(&studio);
    app.double_click(PRINTER);
    app.wait();
    assert_eq!(windows(&app), ["Printers", "HP LaserJet Pro M404"]);
    studio.switch(None);
    app.wait_until("it says so", |app| windows(app) == ["Printers"]);
    app.activate_window("printers");
    app.settle();
    assert_eq!(app.node("printers.off").name, "Printing is off");
    studio.switch(Some(World::studio()));
    app.wait_until("the printers are back", |app| app.has(PRINTER));
    // Somebody clicks on an old balloon.
    studio.switch(None);
    let mut app = open_at(&studio, &["doma:printers/queue/Canon_TS5300"]);
    app.settle();
    assert_eq!(windows(&app), ["Printers"]);
}

#[test]
fn the_list_follows_printers_that_go_and_a_service_that_stumbles() {
    let studio = studio(Some(World::quiet()));
    let mut app = open(&studio);
    app.double_click("printers.printer.add");
    app.wait_until("they have answered", |app| app.has("add.found.2"));
    let later = Duration::from_secs(5);
    studio.service().world().devices.remove(0);
    app.pass(later);
    app.wait_until("one is gone", |app| !app.has("add.found.2"));
    assert!(app.node("add.next").disabled, "what was chosen is gone");
    app.click("add.found.0");
    assert!(!app.node("add.next").disabled);
    studio.service().world().manners = Manners::Babbles;
    app.pass(later);
    app.wait_until("it says so", |app| {
        app.node("add.says").name.contains("can't read")
    });
    studio.service().world().manners = Manners::Good;
    app.pass(later);
    app.wait_until("it goes on by itself", |app| {
        app.node("add.says").name.starts_with("A printer appears")
    });
}
