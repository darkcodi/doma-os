//! Whole profiles, through the program that reads them, with its real limits: everything goes in, comes out as it was, and leaves nothing behind.
//! `firefox-162` has what a real Firefox had after its first two starts, without any click. `prefs.txt` is its `prefs.js`, which is no program.

use doma_firefox::look::Plan;
use doma_firefox::{
    Changes, DEFAULT_THEME, Extension, Key, Known, Part, Row, Settings, Value, changes,
};
use doma_firefox_files::reader::{Open, look, prepare, testing};
use doma_firefox_files::{Contents, File, Found, Place, Prepared, Trouble, Wish};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Seek, Write};

#[test]
fn itself() {
    testing::reader();
}

const DOCS: &str = "ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e";

fn everything() -> Settings {
    let read = doma_firefox::read(include_str!("everything.toml")).unwrap();
    assert_eq!(read.notes, []);
    read.known.settings
}

/// Never clicked, and two times open.
fn firefox() -> Contents {
    Contents::from([
        (File::Prefs, include_bytes!("firefox-162/prefs.txt").to_vec()),
        (
            File::Extensions,
            include_bytes!("firefox-162/extensions.json").to_vec(),
        ),
        (
            File::ExtensionPreferences,
            include_bytes!("firefox-162/extension-preferences.json").to_vec(),
        ),
        (
            File::Search,
            include_bytes!("firefox-162/search.json.mozlz4").to_vec(),
        ),
        (
            File::Containers,
            include_bytes!("firefox-162/containers.json").to_vec(),
        ),
        (
            File::Handlers,
            include_bytes!("firefox-162/handlers.json").to_vec(),
        ),
        (
            File::MenuBar,
            include_bytes!("firefox-162/xulstore.json").to_vec(),
        ),
        (
            File::Compatibility,
            b"[Compatibility]\nLastVersion=162.0.2_1/1\n".to_vec(),
        ),
    ])
}

fn place() -> Place {
    Place {
        home: "/home/me".into(),
        folder: "/home/me/.config/mozilla/firefox/x.default".into(),
    }
}

fn open<T>(contents: &Contents, work: impl FnOnce(&Open) -> T) -> T {
    testing::read_here("itself");
    let files: BTreeMap<File, std::fs::File> = contents
        .iter()
        .map(|(name, bytes)| {
            let mut file = tempfile::tempfile().unwrap();
            file.write_all(bytes).unwrap();
            file.rewind().unwrap();
            (*name, file)
        })
        .collect();
    work(&files.iter().map(|(name, file)| (*name, file)).collect())
}

fn has(contents: &Contents) -> Found {
    open(contents, |files| look(files, &place())).unwrap()
}

fn wish(changes: Changes, whole: &Settings) -> Wish {
    let plan = Plan {
        changes,
        whole: whole.clone(),
        ..Plan::default()
    };
    Wish {
        plan,
        place: place(),
        now: 1_798_745_434_972,
        ..Wish::default()
    }
}

fn put(contents: &mut Contents, wish: &Wish) -> Prepared {
    let new = open(contents, |files| prepare(files, wish)).unwrap();
    contents.extend(new.contents.clone());
    new
}

fn nothing_but(of: &Known, unknown: &[&str]) {
    assert_eq!(of.settings, Settings::new());
    let keys: Vec<String> = of.unknown.keys.iter().map(Key::to_string).collect();
    assert_eq!(keys, unknown);
    assert_eq!(of.unknown.parts, BTreeSet::new());
}

#[test]
fn a_real_firefox_that_nobody_has_touched_says_nothing() {
    let found = has(&firefox());
    nothing_but(&found.known, &[]);
    let engines: Vec<&str> = found.facts.engines.iter().map(String::as_str).collect();
    assert_eq!(
        engines,
        ["bing", "ddg", "google", "perplexity", "wikipedia"]
    );
    assert_eq!(found.facts.last_container, Some(5));
    assert!(found.facts.migration.is_some_and(|version| version > 180));
    assert_eq!(found.last_version.as_deref(), Some("162.0.2_1/1"));
}

#[test]
fn everything_goes_in_and_leaves_nothing_behind() {
    let all = everything();
    for mut contents in [Contents::new(), firefox()] {
        let wanted = changes(&Settings::new(), &all);
        let new = put(&mut contents, &wish(wanted, &all));
        assert_eq!(new.left, BTreeSet::new());
        let found = has(&contents).known;
        assert_eq!(changes(&all, &found.settings), Changes::new());
        assert_eq!(found.unknown, Known::default().unknown);
        // Once more, and nothing has to be written.
        let again = open(&contents, |files| {
            prepare(files, &wish(Changes::new(), &all))
        });
        assert_eq!(again.unwrap(), Prepared::default());
        let back = changes(&all, &Settings::new());
        let new = put(&mut contents, &wish(back, &Settings::new()));
        assert_eq!(new.left, BTreeSet::new());
        nothing_but(&has(&contents).known, &[]);
    }
}

/// Each key alone: nothing else moves with it, and what goes along knows about it.
#[test]
fn each_choice_goes_in_alone() {
    let all = everything();
    for (key, value) in &all {
        if key.is_aside() {
            continue;
        }
        let mut whole = Settings::from([(key.clone(), value.clone())]);
        // The parts of tracking protection say nothing without it.
        doma_firefox::tidy(&mut whole);
        if whole.is_empty() {
            continue;
        }
        let mut contents = firefox();
        let new = put(
            &mut contents,
            &wish(changes(&Settings::new(), &whole), &whole),
        );
        let is_another = match key {
            // Some of these containers and engines aren't there.
            Key::ContainerOrder | Key::EngineOrder => true,
            _ => {
                assert_eq!(new.left, BTreeSet::new(), "{key}");
                false
            }
        };
        let found = has(&contents).known.settings;
        assert!(is_another || changes(&whole, &found).is_empty(), "{key}");
    }
}

#[test]
fn a_wish_that_cannot_be_leaves_the_others_alone() {
    let mut whole = Settings::from([
        (Key::Zoom, Value::Number(125)),
        (Key::Theme, Value::Text("not@there".into())),
        (Key::DefaultEngine, Value::Text(DOCS.into())),
    ]);
    whole.insert(Key::preference("browser.startup.page"), Value::Number(3));
    let mut contents = firefox();
    // Another form of this file: Firefox is newer than Doma.
    contents.insert(File::Containers, b"{\"version\":10}".to_vec());
    let work = Key::Container(6);
    whole.insert(work.clone(), everything()[&work].clone());
    let new = put(
        &mut contents,
        &wish(changes(&Settings::new(), &whole), &whole),
    );
    assert_eq!(
        new.left,
        BTreeSet::from([Key::Theme, Key::DefaultEngine, work])
    );
    assert_eq!(contents[&File::Containers], b"{\"version\":10}");
    let found = has(&contents).known;
    assert_eq!(found.settings.len(), 2);
    assert_eq!(found.unknown.parts, BTreeSet::from([Part::Containers]));
}

/// Firefox has no place for the row with the address field while the tabs are at the side.
#[test]
fn the_tabs_go_to_the_side_and_back_with_all_rows() {
    let side = Key::preference(doma_firefox::list::VERTICAL_TABS);
    let mut rows = everything();
    rows.retain(|key, _| key.part() == Part::Toolbar);
    let mut whole = rows.clone();
    whole.insert(side.clone(), Value::Flag(true));
    let mut contents = firefox();
    let new = put(
        &mut contents,
        &wish(changes(&Settings::new(), &whole), &whole),
    );
    assert_eq!(new.left, BTreeSet::new());
    let mut wanted = whole.clone();
    wanted.remove(&Key::Toolbar(Row::NavBar));
    let found = has(&contents).known.settings;
    let differs: Vec<Key> = changes(&wanted, &found).into_keys().collect();
    assert_eq!(differs, []);
    let new = put(&mut contents, &wish(Changes::from([(side, None)]), &rows));
    assert_eq!(new.left, BTreeSet::new());
    assert!(changes(&rows, &has(&contents).known.settings).is_empty());
}

#[test]
fn an_extension_comes_and_goes() {
    let id = "uBlock0@raymondhill.net";
    let key = Key::Extension(id.into());
    let value = Value::Extension(Extension {
        name: "uBlock Origin".into(),
        private_windows: true,
        ..Extension::default()
    });
    let whole = Settings::from([(key.clone(), value)]);
    let mut contents = firefox();
    let new = put(
        &mut contents,
        &wish(changes(&Settings::new(), &whole), &whole),
    );
    assert_eq!(new.left, BTreeSet::new());
    assert!(new.forgets_extensions);
    let found = has(&contents);
    assert_eq!(found.facts.arriving, BTreeSet::from([id.into()]));
    assert_eq!(found.known.settings, Settings::new());
    // As Firefox writes it after its start.
    let list = String::from_utf8(contents[&File::Extensions].clone()).unwrap();
    let (before, own) = list.split_at(list.find(id).unwrap());
    let own = own.replacen("\"version\":\"0\"", "\"version\":\"1.60\"", 1);
    let own = own.replacen("\"visible\":false", "\"visible\":true", 1);
    contents.insert(File::Extensions, format!("{before}{own}").into_bytes());
    assert!(changes(&whole, &has(&contents).known.settings).is_empty());
    let mut away = wish(Changes::from([(key, None)]), &Settings::new());
    away.plan.park.insert(id.into());
    let new = put(&mut contents, &away);
    assert_eq!(new.left, BTreeSet::new());
    let found = has(&contents).known.settings;
    assert!(matches!(found.values().next(), Some(Value::Extension(one)) if !one.enabled));
}

/// A stranger can have written each of them, and the program ends in time whatever is in it.
#[test]
fn a_hostile_file_takes_down_only_its_own_part() {
    let half = File::Extensions.most() / 2;
    let deep = [b"[".repeat(half), b"]".repeat(half)].concat();
    let wide = format!("{{\"a\":[{}0]}}", "0,".repeat(half - 5)).into_bytes();
    let json = [
        (File::Extensions, Part::Extensions),
        (File::Containers, Part::Containers),
        (File::Handlers, Part::Kinds),
        (File::MenuBar, Part::MenuBar),
    ];
    for (file, part) in json {
        for bytes in [&deep, &wide] {
            let mut contents = firefox();
            contents.insert(file, bytes.clone());
            let known = has(&contents).known;
            // An object without a menu bar in it says nothing about it.
            let says_nothing = part == Part::MenuBar && bytes == &wide;
            assert_eq!(
                known.unknown.parts.contains(&part),
                !says_nothing,
                "{part:?}"
            );
            assert!(known.settings.is_empty());
            assert!(!known.unknown.parts.contains(&Part::Preferences));
        }
    }
    // It says that it is 4 GB.
    let mut contents = firefox();
    contents.insert(File::Search, b"mozLz40\0\xff\xff\xff\xff\x00".to_vec());
    assert_eq!(
        has(&contents).known.unknown.parts,
        BTreeSet::from([Part::Search])
    );
    // Without its lines, nobody knows anything, and then nothing is written.
    let mut contents = firefox();
    contents.insert(File::Prefs, b"user_pref(\"a\", ".to_vec());
    assert_eq!(
        has(&contents).known.unknown.parts,
        BTreeSet::from(Part::SETTINGS)
    );
    let zoom = Settings::from([(Key::Zoom, Value::Number(125))]);
    let wish = wish(changes(&Settings::new(), &zoom), &zoom);
    let refused = open(&contents, |files| prepare(files, &wish));
    assert_eq!(refused, Err(Trouble::Damaged));
}

#[test]
fn the_usual_theme_is_in_the_real_list() {
    let list = String::from_utf8(firefox()[&File::Extensions].clone()).unwrap();
    assert!(list.contains(DEFAULT_THEME) && list.contains("firefox-compact-dark@mozilla.org"));
}
