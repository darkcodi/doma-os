//! Keys in your files as a person sees it: clicks and keys through the real layout, on a made-up home folder.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-loose-keys-app --test window` writes a picture of every state.

use doma_loose_keys::List;
use doma_loose_keys::fake::{self, Fake, put};
use doma_loose_keys_app::app::{APP, LooseKeys};
use doma_loose_keys_app::outside::{Daily, Outside};
use doma_toolkit::{Harness, Mods};
use jiff::{ToSpan, ZonedDateTime};
use serde_json::Value;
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

struct Home {
    folder: tempfile::TempDir,
    outside: Fake,
    daily: Line,
}

/// The four keys of the approved picture, from as long ago as there.
fn home() -> Home {
    let home = Home {
        folder: tempfile::tempdir().unwrap(),
        outside: Fake::default(),
        daily: Line(Arc::new(Mutex::new(Ok(true)))),
    };
    let files = fake::files();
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

    fn state(&self) -> PathBuf {
        self.at().join(".local/state/doma")
    }

    fn open(&self) -> App {
        self.open_with(Box::new(self.outside.clone()), true)
    }

    fn open_with(&self, vault: Box<dyn doma_loose_keys::outside::Vault>, guard: bool) -> App {
        let guard: Box<dyn doma_loose_keys::outside::Guard> = match guard {
            true => Box::new(self.outside.clone()),
            false => Box::new(doma_loose_keys::outside::Nobody),
        };
        let outside = Outside::with(
            self.at().into(),
            self.state(),
            vault,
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
    assert_eq!(home.outside.entries().len(), 1);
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
fn a_key_that_can_t_move_says_why_and_can_be_protected() {
    let home = home();
    for (path, text) in fake::files() {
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
    let asked = home.outside.0.lock().unwrap().protected.clone();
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
    home.outside.0.lock().unwrap().is_broken = true;
    app.click("keys.move");
    app.wait_until("the reason is there", |app| app.windows().len() == 2);
    picture(&mut app, "failed");
    assert_eq!(
        app.node("alert.more").name,
        "Doma Keys has another value than the file. The file stays as it is."
    );
    app.click("alert.ok");
    listed(&mut app);
    assert_eq!(rows(&app).len(), 4);
}

#[test]
fn without_doma_keys_and_protected_files_the_buttons_are_off() {
    let home = home();
    let app = home.open_with(Box::new(doma_loose_keys::outside::Nobody), false);
    assert_eq!(
        app.node("keys.line").name,
        "Doma Keys isn't there, so no key can move."
    );
    assert_eq!(on(&app), [false, false, true]);
    home.outside.0.lock().unwrap().is_locked = true;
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
