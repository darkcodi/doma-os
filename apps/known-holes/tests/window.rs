//! The window as a person sees it, with a made-up list and made-up projects on a real disk.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-known-holes-app --test window` writes pictures.

use doma_known_holes_app::app::{APP, KnownHoles, Msg};
use doma_known_holes_app::outside::{Outside, report};
use doma_known_holes_app::view;
use doma_lookout::holes::{Places, balloon, everywhere};
use doma_toolkit::{Cx, Harness};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Pretended {
    places: Places,
    did: Arc<Mutex<Vec<String>>>,
}

impl Outside for Pretended {
    fn read(&mut self, cx: &mut Cx<Msg>) {
        let places = self.places.clone();
        cx.work(move || Msg::Report(Box::new(report(&places, false))));
    }

    fn look(&mut self, cx: &mut Cx<Msg>) {
        self.did.lock().unwrap().push("look".into());
        let places = self.places.clone();
        cx.work(move || Msg::Report(Box::new(report(&places, true))));
    }

    fn ignore(&mut self, ids: Vec<String>, on: bool, cx: &mut Cx<Msg>) {
        let places = self.places.clone();
        cx.work(move || Msg::Ignored(places.ignore(ids, on)));
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        cx.spawn(async { Msg::Daily(true) });
    }

    fn set_daily(&mut self, on: bool, cx: &mut Cx<Msg>) {
        self.did.lock().unwrap().push(format!("daily {on}"));
        cx.spawn(async { Msg::Done("Your profile wasn't changed.", Ok(())) });
    }

    fn page(&mut self, address: String, cx: &mut Cx<Msg>) {
        self.did.lock().unwrap().push(address);
        let why = Err("No browser is installed here.".into());
        cx.spawn(async { Msg::Done("The page can't be opened.", why) });
    }
}

fn entry(id: &str, package: &str, title: &str, details: &str, fixed: Option<&str>) -> Value {
    let mut events = vec![json!({ "introduced": "0" })];
    events.extend(fixed.map(|fixed| json!({ "fixed": fixed })));
    json!({
        "id": id,
        "published": "2026-05-13T12:00:00Z",
        "summary": title,
        "details": details,
        "affected": [{
            "package": { "ecosystem": "crates.io", "name": package },
            "ranges": [{ "type": "SEMVER", "events": events }],
        }],
    })
}

fn write_list(places: &Places) {
    let long = "On a bus, a single message from any peer that may send messages to a program can end the program's connection to \
                the bus. A service then answers no more calls.\n\nOn a system bus, any local user who may send messages to a \
                service can do this, even if the service runs as root.\n\nFixed versions ignore such messages.";
    let entries = [
        entry(
            "RUSTSEC-2026-0740",
            "zbus",
            "One message can cut a program off from D-Bus",
            long,
            Some("6.10.0"),
        ),
        entry(
            "RUSTSEC-2026-0724",
            "zbus",
            "A message with an unknown field ends the connection",
            "Short.",
            Some("6.9.0"),
        ),
        entry(
            "RUSTSEC-2026-0501",
            "time",
            "Dates are read past their end\u{202e}",
            "Short.",
            Some("0.2.0"),
        ),
        entry(
            "RUSTSEC-2026-0416",
            "bad-crate",
            "`bad-crate` was removed from crates.io for malicious code",
            "",
            None,
        ),
    ];
    let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (number, entry) in entries.iter().enumerate() {
        let text = entry.to_string();
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        archive
            .append_data(&mut header, format!("{number}.json"), text.as_bytes())
            .unwrap();
    }
    let archive = archive.into_inner().unwrap().finish().unwrap();
    let folder = places.copy().folder().to_owned();
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("rustsec.tar.gz"), archive).unwrap();
    fs::write(folder.join("rustsec.tag"), "\"1\"").unwrap();
}

fn lock(home: &Path, project: &str, packages: &[(&str, &str)]) {
    let one = |(name, version): &(&str, &str)| {
        format!(
            "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n\
             source = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
        )
    };
    fs::create_dir_all(home.join(project)).unwrap();
    let text: String = packages.iter().map(one).collect();
    fs::write(home.join(project).join("Cargo.lock"), text).unwrap();
}

struct Studio {
    folder: tempfile::TempDir,
    pretended: Pretended,
}

fn studio() -> Studio {
    let folder = tempfile::tempdir().unwrap();
    let places = Places {
        home: folder.path().join("home"),
        state: folder.path().join("state"),
        list: "http://127.0.0.1:1/".into(),
        closed: |_| Vec::new(),
    };
    fs::create_dir(&places.home).unwrap();
    Studio {
        folder,
        pretended: Pretended {
            places,
            did: Arc::default(),
        },
    }
}

fn with_holes() -> Studio {
    let studio = studio();
    let places = &studio.pretended.places;
    write_list(places);
    lock(&places.home, "Projects/doma-os", &[("zbus", "6.8.0")]);
    lock(
        &places.home,
        "Projects/shop",
        &[("time", "0.1.0"), ("bad-crate", "1.0.2")],
    );
    lock(&places.home, "Projects/mail", &[("time", "0.1.0")]);
    everywhere(places, &places.copy().read().unwrap()).unwrap();
    studio
}

fn open(studio: &Studio, args: &[&str]) -> Harness<KnownHoles> {
    let pretended = studio.pretended.clone();
    let words = args.iter().map(|arg| (*arg).to_owned()).collect();
    let mut app = Harness::with(APP, 1.0, Value::Null, words, move |start, cx| {
        KnownHoles::with(pretended.clone(), start, cx)
    });
    app.wait_until("the first look is there", |app| app.has("holes.close"));
    app
}

fn picture(app: &mut Harness<KnownHoles>, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        app.set_scale(1.5);
        let file = Path::new(&folder).join(format!("{name}.png"));
        doma_toolkit::write_png(&app.picture_of(view::MAIN), file).unwrap();
        app.set_scale(1.0);
    }
}

#[test]
fn it_shows_what_is_wrong_and_what_to_do() {
    let studio = with_holes();
    let mut app = open(&studio, &[]);
    picture(&mut app, "holes");
    assert!(
        app.has("holes.row.zbus") && app.has("holes.row.time") && app.has("holes.row.bad-crate")
    );
    let row = app.node("holes.row.time");
    assert_eq!(row.name, "time 0.1.0");
    assert_eq!(
        row.value.as_deref(),
        Some("Dates are read past their end?, mail and shop")
    );

    app.click("holes.row.zbus");
    app.click("holes.copy");
    let text = app.clipboard().clone();
    assert!(
        text.contains("cargo update zbus@6.8.0 --precise 6.10.0"),
        "{text}"
    );
    assert!(!text.contains("bad-crate"), "{text}");
    app.click("holes.page");
    app.wait_until("there is no browser", |app| app.has("trouble.ok"));
    app.click("trouble.ok");
    app.click("holes.daily");
    app.wait();
    assert_eq!(
        *studio.pretended.did.lock().unwrap(),
        [
            "https://rustsec.org/advisories/RUSTSEC-2026-0740.html",
            "daily false"
        ]
    );
}

#[test]
fn an_ignored_one_leaves_the_list_and_comes_back() {
    let studio = with_holes();
    let mut app = open(&studio, &[]);
    app.click("holes.row.time");
    app.click("holes.ignore");
    app.wait_until("it has gone", |app| !app.has("holes.row.time"));
    app.click("holes.ignored");
    app.click("holes.row.time");
    assert_eq!(app.node("holes.ignore").name, "Warn again");
    picture(&mut app, "ignored");
    app.click("holes.ignore");
    app.wait_until("it counts again", |app| {
        app.node("holes.ignored").name == "Show ignored ones (0)"
    });
    app.click("holes.row.time");
    assert_eq!(app.node("holes.ignore").name, "Ignore this one");
}

#[test]
fn the_balloon_leads_to_its_row_and_a_repaired_one_goes() {
    let studio = with_holes();
    let places = &studio.pretended.places;
    let list = places.copy().read().unwrap();
    let found = everywhere(places, &list).unwrap();
    let time = found.items.iter().find(|item| item.package.name == "time");
    let address = balloon(std::slice::from_ref(time.unwrap())).address;
    let mut app = open(&studio, &[&address]);
    app.click("holes.copy");
    assert!(app.clipboard().contains("time@0.1.0"));
    // An agent has repaired it in both projects.
    lock(&places.home, "Projects/shop", &[("time", "0.2.0")]);
    lock(&places.home, "Projects/mail", &[("time", "0.2.0")]);
    app.leave_window(view::MAIN);
    app.activate_window(view::MAIN);
    app.wait_until("it has gone", |app| !app.has("holes.row.time"));
    assert!(app.has("holes.row.zbus") && !app.has("holes.row.bad-crate"));
}

#[test]
fn before_the_first_look_and_without_a_network_it_says_so() {
    let studio = studio();
    let mut app = open(&studio, &[]);
    assert!(app.has("holes.empty"));
    picture(&mut app, "empty");
    app.click("holes.now");
    app.wait_until("nobody is there", |app| app.has("trouble.ok"));
    app.click("trouble.ok");
    write_list(&studio.pretended.places);
    app.click("holes.now");
    app.wait_until("the list is from before", |app| app.has("trouble.ok"));
    app.click("trouble.ok");
    assert_eq!(app.node("holes.empty").name, "No known hole");
    drop(studio.folder);
}
