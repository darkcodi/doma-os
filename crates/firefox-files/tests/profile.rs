//! Whole profiles, through the program that reads them, with its real limits: everything goes in, comes out as it was, and leaves nothing behind.
//! `firefox-162` has what a real Firefox had after its first two starts, without any click. `prefs.txt` is its `prefs.js`, which is no program.

use doma_firefox::look::Plan;
use doma_firefox::{
    Changes, DEFAULT_THEME, Engine, Extension, Key, Known, Part, Row, Settings, Value, changes,
};
use doma_firefox_files::reader::{Open, look, prepare, testing};
use doma_firefox_files::{Contents, File, Found, Place, Prepared, Trouble, Wish, search};
use serde_json::{Value as Json, json};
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
        (
            File::Prefs,
            include_bytes!("firefox-162/prefs.txt").to_vec(),
        ),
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

/// The real list with one more extension that Firefox has, and what is in `extension-settings.json`.
fn with_extension(id: &str, settings: Json) -> Contents {
    let mut contents = firefox();
    let mut list: Json = serde_json::from_slice(&contents[&File::Extensions]).unwrap();
    list["addons"].as_array_mut().unwrap().push(json!({
        "id": id, "type": "extension", "location": "app-profile", "version": "8.1.1", "visible": true, "active": true,
        "userDisabled": false, "defaultLocale": {"name": "Mine", "description": "MINE"}, "signedState": 2}));
    contents.insert(File::Extensions, list.to_string().into_bytes());
    contents.insert(File::ExtensionSettings, settings.to_string().into_bytes());
    contents
}

fn parks(id: &str, whole: &Settings) -> Wish {
    let key = Key::Extension(id.into());
    let mut away = wish(Changes::from([(key, None)]), whole);
    away.plan.park.insert(id.into());
    away
}

/// The service opens each file once, and shares its position with the program that reads.
#[test]
fn a_look_and_a_step_take_the_same_open_files() {
    let page = Key::preference("browser.startup.page");
    let whole = Settings::from([(page, Value::Number(3))]);
    let contents = firefox();
    let lines = |bytes: &[u8]| String::from_utf8_lossy(bytes).lines().count();
    open(&contents, |files| {
        let first = look(files, &place()).unwrap();
        let new = prepare(files, &wish(changes(&Settings::new(), &whole), &whole)).unwrap();
        assert_eq!(new.left, BTreeSet::new());
        let written = lines(&new.contents[&File::Prefs]);
        assert_eq!(written, lines(&contents[&File::Prefs]) + 1);
        assert_eq!(look(files, &place()).unwrap(), first);
    });
}

/// Discard, or the return from an earlier version, before Firefox has started.
#[test]
fn an_extension_that_nobody_wants_any_more_never_arrives() {
    let id = "uBlock0@raymondhill.net";
    let key = Key::Extension(id.into());
    let one = Value::Extension(Extension {
        name: "uBlock Origin".into(),
        private_windows: true,
        shortcuts: BTreeMap::from([("go".into(), "Ctrl+Alt+U".into())]),
        ..Extension::default()
    });
    let whole = Settings::from([(key.clone(), one)]);
    let mut contents = firefox();
    let new = put(
        &mut contents,
        &wish(changes(&Settings::new(), &whole), &whole),
    );
    assert_eq!(new.gone, BTreeSet::new());
    let away = wish(Changes::from([(key, None)]), &Settings::new());
    let new = put(&mut contents, &away);
    assert_eq!(new.left, BTreeSet::new());
    assert_eq!(new.gone, BTreeSet::from([id.into()]));
    let found = has(&contents);
    nothing_but(&found.known, &[]);
    assert_eq!(found.facts.arriving, BTreeSet::new());
    for file in [
        File::Extensions,
        File::ExtensionPreferences,
        File::ExtensionSettings,
    ] {
        let text = String::from_utf8_lossy(&contents[&file]);
        assert!(!text.contains(id), "{file:?}");
    }
}

/// Whoever parks an extension because it has taken over the searches doesn't want to go on searching there.
#[test]
fn an_extension_that_goes_off_gives_back_the_searches() {
    let settings = json!({"version": 4, "default_search": {"defaultSearch": {"initialValue": "DuckDuckGo", "precedenceList": [
        {"id": "a@b", "installDate": 1, "value": "Mine", "enabled": true}]}}});
    let mut contents = with_extension("a@b", settings);
    let engines = search::unpack(&contents[&File::Search]).unwrap();
    let mut engines: Json = serde_json::from_slice(&engines).unwrap();
    engines["engines"].as_array_mut().unwrap().push(json!({
        "id": "a@bdefault", "_name": "Mine", "_loadPath": "[addon]a@b", "_extensionID": "a@b", "_metaData": {},
        "_urls": [{"params": [], "rels": [], "template": "https://a.example/?q={searchTerms}"}]}));
    engines["metaData"]["defaultEngineId"] = "a@bdefault".into();
    engines["metaData"]["defaultEngineIdHash"] = "3jwl".into();
    contents.insert(File::Search, packed(&engines.to_string()));
    assert!(has(&contents).known.unknown.has(&Key::DefaultEngine));
    let ddg = Settings::from([(Key::DefaultEngine, Value::Text("ddg".into()))]);
    let mut off = wish(Changes::new(), &ddg);
    off.plan.changes.insert(
        Key::Extension("a@b".into()),
        Some(Value::Extension(Extension {
            name: "Mine".into(),
            enabled: false,
            ..Extension::default()
        })),
    );
    for wish in [parks("a@b", &ddg), off] {
        let mut contents = contents.clone();
        assert_eq!(put(&mut contents, &wish).left, BTreeSet::new());
        let mut found = has(&contents).known;
        found.settings.remove(&Key::Extension("a@b".into()));
        assert_eq!(found.settings, ddg);
        assert!(!found.unknown.has(&Key::DefaultEngine));
        let engines = search::unpack(&contents[&File::Search]).unwrap();
        assert!(!String::from_utf8(engines).unwrap().contains("a.example"));
    }
}

/// `mozlz4` with one block that has only literals.
fn packed(text: &str) -> Vec<u8> {
    let more = text.len() - 15;
    let mut file = b"mozLz40\0".to_vec();
    file.extend((text.len() as u32).to_le_bytes());
    file.push(0xf0);
    file.extend(std::iter::repeat_n(255, more / 255));
    file.push((more % 255) as u8);
    file.extend(text.as_bytes());
    file
}

/// Firefox writes only what is before the zero, and drops a line that has one in it. An extension chooses what is in there.
#[test]
fn a_zero_in_what_an_extension_says_harms_nobody() {
    let proxy = |id: &str, date: i64, passthrough: &str, enabled: bool| {
        json!({"id": id, "installDate": date, "enabled": enabled,
            "value": {"proxyType": "manual", "http": "a.example:8080", "passthrough": passthrough}})
    };
    let line = |name: &str, value: &str| format!("user_pref(\"network.proxy.{name}\", {value});\n");
    let contents = |list: Vec<Json>, passthrough: &str| {
        let settings = json!({"version": 4, "prefs": {"proxy.settings": {"initialValue": {}, "precedenceList": list}}});
        let mut contents = with_extension("a@b", settings);
        let prefs = contents.get_mut(&File::Prefs).unwrap();
        for (name, value) in [
            ("type", "1"),
            ("http", "\"a.example\""),
            ("http_port", "8080"),
            ("no_proxies_on", passthrough),
        ] {
            prefs.extend(line(name, value).as_bytes());
        }
        contents
    };
    let nothing = Settings::new();
    // The only one goes, and its proxy with it.
    let mut one = contents(vec![proxy("a@b", 1, "x\0y", true)], "\"x\"");
    assert_eq!(has(&one).facts.controlled.len(), 14);
    assert_eq!(put(&mut one, &parks("a@b", &nothing)).left, BTreeSet::new());
    let found = has(&one);
    assert!(found.facts.controlled.is_empty());
    let settings: Vec<&Key> = found.known.settings.keys().collect();
    assert_eq!(settings, [&Key::Extension("a@b".into())]);
    // The next one has it, and all other wishes get there nevertheless.
    let both = vec![proxy("a@b", 9, "z", true), proxy("c@d", 1, "x\0y", true)];
    let mut two = contents(both, "\"z\"");
    let mut wish = parks("a@b", &nothing);
    wish.plan
        .changes
        .insert(Key::Zoom, Some(Value::Number(125)));
    assert_eq!(put(&mut two, &wish).left, BTreeSet::new());
    let found = has(&two);
    assert_eq!(found.known.settings[&Key::Zoom], Value::Number(125));
    assert_eq!(found.known.unknown.parts, BTreeSet::new());
    let controlled: BTreeSet<&String> = found.facts.controlled.values().collect();
    assert_eq!(controlled, BTreeSet::from([&"c@d".to_string()]));
}

/// A name that is cut in the middle of an emoji, from an extension or from the title of a website.
#[test]
fn half_a_letter_takes_nothing_away() {
    let settings = json!({"version": 4, "commands": {"go": {"precedenceList": [
        {"id": "a@b", "installDate": 1, "value": {"shortcut": "F8", "description": "MINE"}, "enabled": true}]}}});
    let mut all = everything();
    all.retain(|key, _| {
        !matches!(
            key,
            Key::Extension(_) | Key::Theme | Key::Zoom | Key::Site(..)
        )
    });
    let mut contents = with_extension("a@b", settings);
    let new = put(&mut contents, &wish(changes(&Settings::new(), &all), &all));
    assert_eq!(new.left, BTreeSet::new());
    let before = has(&contents);
    let half = |text: &str, from: &str| {
        let new = text.replacen(from, &format!("{from}\\ud83d"), 1);
        assert_ne!(new, text, "it isn't there");
        new.into_bytes()
    };
    for (file, from) in [
        (File::Extensions, "MINE"),
        (File::ExtensionPreferences, "internal:"),
        (File::ExtensionSettings, "MINE"),
        (File::Containers, "userContextIdInternal."),
        (File::Handlers, "https://mail.google.com/mail/?"),
        (File::MenuBar, "sidebar-title"),
    ] {
        let mut contents = contents.clone();
        let text = String::from_utf8(contents[&file].clone()).unwrap();
        contents.insert(file, half(&text, from));
        let found = has(&contents);
        if file != File::Handlers {
            assert_eq!(found, before, "{file:?}");
        }
        assert_eq!(found.known.unknown, before.known.unknown, "{file:?}");
        // And the extension can still be turned off.
        let new = put(&mut contents, &parks("a@b", &before.known.settings));
        assert_eq!(new.left, BTreeSet::new(), "{file:?}");
    }
    let engines = search::unpack(&contents[&File::Search]).unwrap();
    let engines = half(&String::from_utf8(engines).unwrap(), "\"region\":\"");
    contents.insert(File::Search, packed(&String::from_utf8(engines).unwrap()));
    assert_eq!(has(&contents), before);
}

/// An own engine as the default needs a click in Firefox. If Google were hidden before that, Firefox would take the next one, and so would all other
/// computers.
#[test]
fn a_hidden_engine_waits_for_the_default_that_only_a_click_can_set() {
    let google = Key::Engine("google".into());
    let mut whole = Settings::from([(
        google.clone(),
        Value::Engine(Engine {
            hidden: true,
            ..Engine::default()
        }),
    )]);
    for mut contents in [firefox(), Contents::new()] {
        let new = put(
            &mut contents,
            &wish(changes(&Settings::new(), &whole), &whole),
        );
        assert_eq!(new.left, BTreeSet::from([google.clone()]));
        assert_eq!(new.contents, Contents::new());
    }
    whole.insert(Key::DefaultEngine, Value::Text("ddg".into()));
    let mut contents = firefox();
    let new = put(
        &mut contents,
        &wish(changes(&Settings::new(), &whole), &whole),
    );
    assert_eq!(new.left, BTreeSet::new());
    assert_eq!(has(&contents).known.settings, whole);
}

/// Within the limits for each file, and still ready in time.
#[test]
fn many_small_things_do_not_take_for_ever() {
    let most = File::Extensions.most();
    let mut extensions: Vec<Json> = Vec::new();
    for number in 0..2000 {
        extensions.push(json!({"id": format!("a{number}@b"), "type": "extension", "location": "app-profile", "version": "1", "visible": true}));
    }
    let list = json!({"schemaVersion": 37, "addons": extensions});
    let command = |number| {
        format!("\"c{number}\":{{\"precedenceList\":[{{\"id\":\"x@y\",\"value\":{{}}}}]}}")
    };
    let commands: Vec<String> = (0..most / 64).map(command).collect();
    let commands = format!("{{\"version\":4,\"commands\":{{{}}}}}", commands.join(","));
    let engine = |number| {
        format!(
            "{{\"id\":\"e{number}\",\"_isConfigEngine\":true,\"_metaData\":{{\"order\":{number}}}}}"
        )
    };
    let engines: Vec<String> = (0..most / 144).map(engine).collect();
    let engines = format!(
        "{{\"version\":14,\"metaData\":{{}},\"engines\":[{}]}}",
        engines.join(",")
    );
    let row = |letter: &str| {
        let buttons: Vec<String> = (0..most / 80)
            .map(|number| format!("{letter}{number}"))
            .collect();
        json!(buttons)
    };
    let state =
        json!({"placements": {"nav-bar": row("a"), "TabsToolbar": row("b")}, "currentVersion": 28});
    let mut contents = firefox();
    let prefs = contents.get_mut(&File::Prefs).unwrap();
    for (name, value) in [
        ("state", state.to_string()),
        ("navBarWhenVerticalTabs", "[]".into()),
    ] {
        let line = format!(
            "user_pref(\"browser.uiCustomization.{name}\", {});\n",
            json!(value)
        );
        prefs.extend(line.as_bytes());
    }
    contents.insert(File::Extensions, list.to_string().into_bytes());
    contents.insert(File::ExtensionSettings, commands.into_bytes());
    contents.insert(File::Search, packed(&engines));
    assert!(
        contents
            .iter()
            .all(|(file, bytes)| bytes.len() <= file.most())
    );
    let found = has(&contents);
    let count = found.known.settings.keys();
    let count = count.filter(|key| key.part() == Part::Extensions).count();
    assert_eq!(count, 2000);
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
    // One that is too large says nothing about the others either, and isn't written.
    let mut contents = firefox();
    contents.insert(File::MenuBar, vec![b' '; File::MenuBar.most() + 1]);
    assert_eq!(
        has(&contents).known.unknown.parts,
        BTreeSet::from([Part::MenuBar])
    );
    let whole = Settings::from([
        (Key::Zoom, Value::Number(125)),
        (Key::MenuBar, Value::Flag(false)),
    ]);
    let wish = self::wish(changes(&Settings::new(), &whole), &whole);
    let new = open(&contents, |files| prepare(files, &wish)).unwrap();
    assert_eq!(new.left, BTreeSet::from([Key::MenuBar]));
    assert!(new.contents.keys().eq([&File::Zoom]));
}

#[test]
fn the_usual_theme_is_in_the_real_list() {
    let list = String::from_utf8(firefox()[&File::Extensions].clone()).unwrap();
    assert!(list.contains(DEFAULT_THEME) && list.contains("firefox-compact-dark@mozilla.org"));
}
