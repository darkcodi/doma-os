//! Bookmarks through the program that reads Firefox's files, with its real limits: it may do no more with an open database than reading some of its
//! pages, looking when it was written, and waiting for a moment.

use doma_firefox::look::Plan;
use doma_firefox::{Folder, Item, Key, Mark, Tree, Value, limits};
use doma_firefox_files::reader::{Open, bookmarks, prepare, testing};
use doma_firefox_files::sqlite::{self, Cell, Form, Object, Tables};
use doma_firefox_files::{File, Place, Trouble, Wish};
use std::io::Write;

#[test]
fn itself() {
    testing::reader();
}

/// `prefs.js` without a line.
const HEAD: &[u8] = b"// Mozilla User Preferences\n";

/// Only the fields that somebody reads.
const FORM: Form = Form {
    user_version: 89,
    cookie: 1,
    has_log: true,
    has_map: false,
    objects: &[
        table(
            "moz_places",
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url LONGVARCHAR)",
        ),
        table(
            "moz_bookmarks",
            "CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER, parent INTEGER, position INTEGER, \
             title LONGVARCHAR, dateAdded INTEGER, lastModified INTEGER, guid TEXT)",
        ),
        table(
            "moz_keywords",
            "CREATE TABLE moz_keywords (id INTEGER PRIMARY KEY, keyword TEXT, place_id INTEGER, post_data TEXT)",
        ),
    ],
};

const fn table(name: &'static str, made_by: &'static str) -> Object {
    Object {
        kind: "table",
        name,
        table: name,
        fields: &[],
        made_by: Some(made_by),
    }
}

fn file(content: &[u8]) -> std::fs::File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(content).unwrap();
    file
}

/// With the folders that are always there. The toolbar is the third one.
fn usual() -> Tables {
    let mut tables = FORM.empty();
    let text = |text: &str| Cell::Text(text.into());
    let number = Cell::Number;
    for (at, guid) in [
        "root________",
        "menu________",
        "toolbar_____",
        "tags________",
        "unfiled_____",
        "mobile______",
    ]
    .into_iter()
    .enumerate()
    {
        let above = number(i64::from(at > 0));
        let (kind, zero) = (number(2), number(0));
        let row = vec![
            Cell::Null,
            kind,
            Cell::Null,
            above,
            zero,
            Cell::Null,
            number(5),
            number(7),
            text(guid),
        ];
        tables.add("moz_bookmarks", row).unwrap();
    }
    tables
}

/// Bookmarks on the toolbar, one behind the other.
fn database(count: i64) -> Vec<u8> {
    let mut tables = usual();
    let text = |text: &str| Cell::Text(text.into());
    let number = Cell::Number;
    for at in 0..count {
        let url = text(&format!("https://example.org/{at}"));
        let place = tables.add("moz_places", vec![Cell::Null, url]).unwrap();
        let time = number(1_700_000_000_000_000);
        let row = vec![
            Cell::Null,
            number(1),
            number(place),
            number(3),
            number(at),
            text(&at.to_string()),
            time.clone(),
            time,
            text("x"),
        ];
        tables.add("moz_bookmarks", row).unwrap();
    }
    sqlite::write(&tables, &FORM).unwrap()
}

#[test]
fn a_program_without_any_rights_can_read_them() {
    testing::read_here("itself");
    let count = 3000;
    // It was written a moment ago, so the program has to wait first.
    let (database, log, prefs) = (file(&database(count)), file(b""), file(HEAD));
    let open = Open::from([
        (File::Bookmarks, &database),
        (File::BookmarksLog, &log),
        (File::Prefs, &prefs),
    ]);
    let now = bookmarks(&open).unwrap();
    let mark = |at: i64| {
        Item::Mark(Mark {
            title: at.to_string(),
            url: format!("https://example.org/{at}"),
            added: 1_700_000_000,
            ..Mark::default()
        })
    };
    let expected = Tree {
        toolbar: (0..count).map(mark).collect(),
        ..Tree::default()
    };
    assert!(now.tree == expected, "{} bookmarks", now.tree.marks().len());
    assert_eq!((now.made, now.mobile_changed), (5, 7));
    assert!(!now.has_mobile && !now.cant_be_carried);
}

/// Folders in each other, and nothing in the last one.
fn deep(depth: usize) -> (Vec<u8>, Tree) {
    let mut tables = usual();
    let mut above = 3;
    for _ in 0..depth {
        let number = Cell::Number;
        let row = vec![
            Cell::Null,
            number(2),
            Cell::Null,
            number(above),
            number(0),
            Cell::Text("In".into()),
            number(0),
            number(0),
            Cell::Text("y".into()),
        ];
        above = tables.add("moz_bookmarks", row).unwrap();
    }
    let mut items = Vec::new();
    for _ in 0..depth {
        items = vec![Item::Folder(Folder {
            title: "In".into(),
            items,
            added: 0,
        })];
    }
    let tree = Tree {
        toolbar: items,
        ..Tree::default()
    };
    (sqlite::write(&tables, &FORM).unwrap(), tree)
}

/// What one of the two programs takes, the other one has to understand.
#[test]
fn the_deepest_folders_get_through_in_both_directions() {
    testing::read_here("itself");
    let read = |database: &[u8]| {
        let (database, prefs) = (file(database), file(HEAD));
        bookmarks(&Open::from([
            (File::Bookmarks, &database),
            (File::Prefs, &prefs),
        ]))
    };
    let (database, tree) = deep(limits::DEPTH);
    assert_eq!(read(&database).unwrap().tree, tree);
    let (too_deep, _) = deep(limits::DEPTH + 1);
    assert_eq!(read(&too_deep), Err(Trouble::TooLarge));
    let wish = Wish {
        plan: Plan {
            changes: [(Key::MenuBar, Some(Value::Flag(false)))].into(),
            whole: [(Key::MenuBar, Value::Flag(false))].into(),
            bookmarks: Some(tree),
            ..Plan::default()
        },
        place: Place {
            home: "/home/t".into(),
            folder: "/home/t/p".into(),
        },
        ..Wish::default()
    };
    let new = prepare(&Open::new(), &wish).unwrap();
    let files: Vec<&File> = new.contents.keys().collect();
    assert_eq!(files, [&File::Prefs, &File::MenuBar, &File::Import]);
}

#[test]
fn a_file_that_lies_is_only_a_file_that_cant_be_read() {
    testing::read_here("itself");
    let prefs = file(HEAD);
    let of = |content: &[u8]| {
        let database = file(content);
        bookmarks(&Open::from([
            (File::Bookmarks, &database),
            (File::Prefs, &prefs),
        ]))
    };
    assert_eq!(of(b"").unwrap_err(), Trouble::Damaged);
    assert_eq!(of(&[0xff; 5000]).unwrap_err(), Trouble::Damaged);
    // The list of all tables names itself as the page below it.
    let mut lie = database(1);
    lie[100] = 5;
    lie[103..105].fill(0);
    lie[108..112].copy_from_slice(&1_u32.to_be_bytes());
    assert_eq!(of(&lie).unwrap_err(), Trouble::Damaged);
}
