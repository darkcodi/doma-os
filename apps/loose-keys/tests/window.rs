//! Keys in your files as a person sees it: clicks and keys through the real layout, on a made-up home folder.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-loose-keys-app --test window` writes a picture of every state.

use doma_key_programs::keys::Key;
use doma_key_programs::moving::Places;
use doma_keys::fake::{Fake as Keys, asker};
use doma_keys::{Core, NewEntry, Role, State, Travel, field};
use doma_loose_keys::List;
use doma_loose_keys::fake::{self, Fake, put};
use doma_loose_keys::vault::DomaKeys;
use doma_loose_keys_app::app::{APP, LooseKeys};
use doma_loose_keys_app::outside::{Daily, Outside};
use doma_toolkit::{Harness, Mods};
use jiff::{ToSpan, ZonedDateTime};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type App = Harness<LooseKeys>;

/// The line in the profile.
#[derive(Clone)]
struct Line(Arc<Mutex<Result<bool, &'static str>>>);

impl Daily for Line {
    fn is_on(&mut self) -> Option<bool> {
        Some(self.0.lock().unwrap().unwrap_or(true))
    }

    fn set(&mut self, on: bool) -> Result<(), String> {
        let mut line = self.0.lock().unwrap();
        (*line)?;
        *line = Ok(on);
        Ok(())
    }
}

/// As in [`fake::files`], but with keys that SSH can use, because Doma Keys looks at them.
fn files() -> Vec<(&'static str, String)> {
    let real = |file: (&'static str, String)| match file.1.contains("OPENSSH") {
        true => (
            file.0,
            Key::new("sam@pc").unwrap().file().unwrap().to_string(),
        ),
        false => file,
    };
    fake::files().into_iter().map(real).collect()
}

struct Home {
    folder: tempfile::TempDir,
    guard: Fake,
    keys: Keys,
    daily: Line,
}

/// The four keys of the approved picture, from as long ago as there.
fn home() -> Home {
    let home = Home {
        folder: tempfile::tempdir().unwrap(),
        guard: Fake::default(),
        keys: Keys::new(),
        daily: Line(Arc::new(Mutex::new(Ok(true)))),
    };
    // The 24 words are typed, so a key may leave its file.
    home.keys.set_travel(Travel::Together {
        last: None,
        waits: false,
    });
    home.keys.everybody_is(asker(Role::Finder));
    std::fs::create_dir(home.at().join(".local")).unwrap();
    home.keys
        .serve(&home.socket("owner"), Role::Finder)
        .unwrap();
    std::fs::write(home.socket("gh"), "").unwrap();
    let files = files();
    let text = |path: &str| files.iter().find(|file| file.0 == path).unwrap().1.clone();
    let now = ZonedDateTime::now();
    for (path, like, when) in [
        (
            ".cargo/credentials.toml",
            ".cargo/credentials.toml",
            now.checked_sub(28.days()).unwrap(),
        ),
        (
            "Projects/shop/.env",
            "Projects/shop/.env",
            now.checked_sub(1.second()).unwrap(),
        ),
        (
            "Downloads/shop-1f3c.json",
            "Downloads/shop-1f3c.json",
            now.checked_sub(138.days()).unwrap(),
        ),
        (
            "Backup/id_rsa",
            "Backup/id_rsa",
            now.checked_sub(1000.days()).unwrap(),
        ),
    ] {
        put(home.at(), path, &text(like)).unwrap();
        let file = std::fs::File::options()
            .write(true)
            .open(home.at().join(path))
            .unwrap();
        file.set_modified(
            std::time::UNIX_EPOCH
                + std::time::Duration::from_secs(when.timestamp().as_second() as u64),
        )
        .unwrap();
    }
    home
}

impl Home {
    fn at(&self) -> &Path {
        self.folder.path()
    }

    fn socket(&self, name: &str) -> PathBuf {
        self.at().join(".local").join(name)
    }

    fn state(&self) -> PathBuf {
        self.at().join(".local/state/doma")
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.at().join(path)).unwrap_or_else(|_| "nothing".into())
    }

    fn titles(&self) -> Vec<String> {
        self.keys.rows().into_iter().map(|row| row.title).collect()
    }

    /// Every file of the owner, by its place.
    fn files(&self) -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        let mut folders = vec![self.at().to_owned()];
        while let Some(folder) = folders.pop() {
            for path in std::fs::read_dir(folder)
                .unwrap()
                .map(|file| file.unwrap().path())
            {
                if path.is_dir() && path != self.at().join(".local") {
                    folders.push(path);
                } else if path.is_file() {
                    let name = path.strip_prefix(self.at()).unwrap().display();
                    files.insert(format!("~/{name}"), std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        files
    }

    fn open(&self) -> App {
        self.open_with(DomaKeys::at(self.socket("owner")), true)
    }

    fn open_with(&self, keys: DomaKeys, guard: bool) -> App {
        let guard: Box<dyn doma_loose_keys::outside::Guard> = match guard {
            true => Box::new(self.guard.clone()),
            false => Box::new(doma_loose_keys::outside::Nobody),
        };
        let mut places = Places::below(self.at());
        places.socket = self.socket("gh");
        let outside = Outside::with(
            places,
            self.state(),
            keys,
            guard,
            Box::new(self.daily.clone()),
        );
        let mut app = Harness::with(APP, 1.0, Value::Null, Vec::new(), move |start, cx| {
            LooseKeys::with(outside.clone(), start, cx)
        });
        listed(&mut app);
        app
    }
}

fn listed(app: &mut App) {
    app.wait_until("the list is there", |app| {
        !app.node("keys.sum").name.starts_with("Doma is")
    });
}

fn picture(app: &mut App, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        for (scale, end) in [(1.0, ""), (2.0, "-2x")] {
            app.set_scale(scale);
            app.save_picture(Path::new(&folder).join(format!("{name}{end}.png")))
                .unwrap();
        }
        app.set_scale(1.0);
    }
}

fn rows(app: &App) -> Vec<String> {
    let rows = (0..)
        .map(|at| format!("keys.row.{at}"))
        .take_while(|id| app.has(id));
    rows.map(|id| app.node(&id))
        .map(|row| format!("{}: {}", row.name, row.value.unwrap_or_default()))
        .collect()
}

fn on(app: &App) -> [bool; 3] {
    ["keys.move", "keys.protect", "keys.fine"].map(|id| !app.node(id).disabled)
}

#[test]
fn the_window_shows_what_lies_around() {
    let home = home();
    let mut app = home.open();
    assert_eq!(
        app.node("keys.sum").name,
        "Doma found 4 keys that every program can read."
    );
    let expected = [
        "AWS key: ~/Projects/shop/.env",
        "Cargo token: ~/.cargo/credentials.toml",
        "Google key: ~/Downloads/shop-1f3c.json",
        "Old SSH key: ~/Backup/id_rsa",
    ];
    assert_eq!(rows(&app), expected);
    assert_eq!(on(&app), [true, true, true]);
    app.click("keys.row.1");
    assert_eq!(
        app.node("keys.line").name,
        "After a move, Cargo asks Doma Keys for it."
    );
    picture(&mut app, "keys-in-files");
    // The owner has seen them, so no balloon speaks of them.
    assert_eq!(List::read(&home.state()).new_ones().count(), 0);
    app.press("Escape");
    assert!(app.has_quit());
}

#[test]
fn a_key_moves_and_the_next_one_is_chosen() {
    let home = home();
    let mut app = home.open();
    app.click("keys.row.1");
    app.click("keys.move");
    app.wait_until("the key has gone", |app| rows(app).len() == 3);
    assert_eq!(
        app.node("keys.line").name,
        "The key is in Doma Keys now, as “crates.io”."
    );
    assert_eq!(
        app.node("keys.sum").name,
        "Doma found 3 keys that every program can read."
    );
    assert_eq!(home.titles(), ["crates.io"]);
    assert!(
        home.read(".cargo/config.toml")
            .contains("cargo-credential-doma")
    );
    app.click_with(
        "keys.row.2",
        doma_toolkit::MouseButton::Left,
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        app.node("keys.line").name,
        "2 rows are selected, and all of them can move."
    );
    assert_eq!(on(&app), [true, false, true]);
    app.click("keys.move");
    app.wait_until("both have gone", |app| rows(app).len() == 1);
    assert_eq!(app.node("keys.line").name, "2 keys are in Doma Keys now.");
    app.click("keys.move");
    app.wait_until("all have gone", |app| rows(app).is_empty());
    assert_eq!(
        app.node("keys.sum").name,
        "Doma found no keys that every program can read."
    );
    assert_eq!(on(&app), [false, false, false]);
    picture(&mut app, "nothing");
}

#[test]
fn every_kind_goes_its_own_way_and_leaves_no_key_behind() {
    let home = home();
    for (path, text) in files() {
        put(home.at(), path, &text).unwrap();
    }
    let mut app = home.open();
    let there = rows(&app).len();
    app.press("Ctrl+A");
    app.click("keys.move");
    let left = [
        "~/.netrc",
        "~/.ssh/id_ed25519",
        "~/Projects/shop/settings.json",
    ];
    app.wait_until("only what can't move here is left", |app| {
        rows(app).len() == left.len()
    });
    assert_eq!(app.windows().len(), 1);
    let mut rows = rows(&app);
    rows.sort_by_key(|row| row.split(": ").nth(1).map(str::to_owned));
    assert!(
        rows.iter().zip(left).all(|(row, left)| row.ends_with(left)),
        "{rows:?}"
    );
    // A key of SSH is tried at its server, in the window of Doma Keys.
    assert_eq!(home.titles().len(), there - left.len());
    let files: String = home
        .files()
        .into_iter()
        .filter(|(path, _)| !left.contains(&path.as_str()))
        .map(|(_, text)| text)
        .collect();
    for id in home.keys.rows() {
        for name in [field::TOKEN, field::FILE, field::PRIVATE_KEY] {
            let value = home.keys.value(&id.id, name);
            assert!(
                value.is_none_or(|value| !files.contains(value.reveal().trim())),
                "{}",
                id.title
            );
        }
        // The name of the account stays where it was.
        for name in id.values.iter().filter(|name| !name.ends_with("USERNAME")) {
            let value = home
                .keys
                .value(&id.id, &format!("{}{name}", field::VALUE))
                .unwrap();
            assert!(!files.contains(value.reveal()), "{} {name}", id.title);
        }
    }
    assert!(
        home.read("Projects/shop/.env")
            .contains("AWS_ACCESS_KEY_ID=doma://shop/AWS_ACCESS_KEY_ID")
    );
    assert!(
        home.read(".config/gh/hosts.yml")
            .contains("oauth_token: kept-in-doma-keys")
    );
    // Nothing of it starts by itself, so the next start of the computer leaves it alone (`services/starts`).
    assert!(home.read(".gitconfig").contains("helper = doma"));
}

#[test]
fn before_the_24_words_a_key_is_in_both_places() {
    let home = home();
    home.keys.set_travel(Travel::NoWords);
    let before = home.files();
    let mut app = home.open();
    app.press("Ctrl+A");
    app.click("keys.move");
    app.wait_until("it says so", |app| app.windows().len() == 2);
    assert_eq!(
        app.node("alert.question").name,
        "4 keys are in Doma Keys, and still in their files"
    );
    picture(&mut app, "words");
    app.click("alert.ok");
    listed(&mut app);
    assert_eq!((rows(&app).len(), home.titles().len()), (4, 4));
    assert_eq!(home.files(), before);
}

#[test]
fn a_key_that_can_t_move_says_why_and_can_be_protected() {
    let home = home();
    for (path, text) in files() {
        put(home.at(), path, &text).unwrap();
    }
    let mut app = home.open();
    let at = |app: &App, path: &str| {
        rows(app)
            .iter()
            .position(|row| row.ends_with(path))
            .unwrap()
    };
    let row = at(&app, "~/.netrc");
    app.click(&format!("keys.row.{row}"));
    picture(&mut app, "many");
    assert_eq!(on(&app), [false, true, true]);
    assert_eq!(
        app.node("keys.line").name,
        "It can't move, because curl needs it in this file. You can protect it."
    );
    app.click("keys.protect");
    app.wait();
    let asked = home.guard.0.lock().unwrap().protected.clone();
    assert_eq!(
        asked,
        [(
            home.at().join(".netrc"),
            vec!["curl".to_owned(), "git".into()]
        )]
    );
}

#[test]
fn don_t_warn_again_is_for_good() {
    let home = home();
    let mut app = home.open();
    app.click("keys.row.0");
    app.click("keys.fine");
    app.wait_until("it has gone", |app| rows(app).len() == 3);
    let mut again = home.open();
    assert_eq!(rows(&again).len(), 3);
    // Only a look at everything can find another one.
    let other = fake::files()
        .into_iter()
        .find(|file| file.0 == ".npmrc")
        .unwrap()
        .1;
    put(home.at(), "Projects/other/.npmrc", &other).unwrap();
    again.press("F5");
    again.wait_until("the new one is there", |app| rows(app).len() == 4);
    let keys = List::read(&home.state());
    assert_eq!((keys.all().len(), keys.open().count()), (5, 4));
}

#[test]
fn a_move_that_fails_says_why_and_the_key_stays() {
    let home = home();
    let mut app = home.open();
    app.click("keys.row.1");
    let other = NewEntry::token(
        "crates.io",
        "cargo:crates-io",
        "crates.io",
        "another".into(),
    );
    home.keys.add(other);
    app.click("keys.move");
    app.wait_until("the reason is there", |app| app.windows().len() == 2);
    picture(&mut app, "failed");
    assert_eq!(
        app.node("alert.more").name,
        "“crates.io” in Doma Keys has another value than the file. One of the two would be lost."
    );
    app.click("alert.ok");
    listed(&mut app);
    assert_eq!(rows(&app).len(), 4);
}

#[test]
fn without_doma_keys_and_protected_files_the_buttons_are_off() {
    let home = home();
    let app = home.open_with(DomaKeys::at(home.socket("nobody")), false);
    assert_eq!(
        app.node("keys.line").name,
        "Doma Keys isn't there, so no key can move."
    );
    assert_eq!(on(&app), [false, false, true]);
    home.keys.set_state(State::Locked);
    let app = home.open();
    assert_eq!(
        app.node("keys.line").name,
        "Doma Keys is locked. Unlock it to move a key."
    );
    assert_eq!(on(&app), [false, true, true]);
}

#[test]
fn a_name_from_a_stranger_stays_in_its_row() {
    let home = home();
    let odd = format!("Projects/{}\u{202e}\n/.env", "very-long-name-".repeat(14));
    let shop = fake::files()
        .into_iter()
        .find(|file| file.0.ends_with("shop/.env"))
        .unwrap()
        .1;
    put(home.at(), &odd, &shop.replace("PORT", "HTTP_PORT")).unwrap();
    let app = &mut home.open();
    let name = rows(app)
        .into_iter()
        .find(|row| row.contains("very"))
        .unwrap();
    assert!(
        name.contains('?') && !name.contains(['\n', '\u{202e}']) && name.ends_with("/.env"),
        "{name}"
    );
    picture(app, "odd");
}

#[test]
fn the_menu_turns_the_daily_look_off() {
    let home = home();
    let mut app = home.open();
    let item = |app: &App| {
        app.open_menu()
            .into_iter()
            .find(|item| item.id == "keys.daily")
            .unwrap()
    };
    app.right_click("keys.row.0");
    assert!(item(&app).checked == Some(true) && !item(&app).disabled);
    app.click("keys.daily");
    app.wait();
    assert_eq!(*home.daily.0.lock().unwrap(), Ok(false));
    app.right_click("keys.row.0");
    assert_eq!(item(&app).checked, Some(false));
    *home.daily.0.lock().unwrap() = Err("Nobody answers.");
    app.click("keys.daily");
    app.wait_until("the reason is there", |app| app.windows().len() == 2);
    assert_eq!(app.node("alert.more").name, "Nobody answers.");
}
