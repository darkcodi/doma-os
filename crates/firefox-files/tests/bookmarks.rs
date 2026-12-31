//! Bookmarks through the program that reads Firefox's files, with its real limits: it may do no more with an open database than reading some of its
//! pages, looking when it was written, and waiting for a moment.

use doma_firefox::{Item, Mark, Tree};
use doma_firefox_files::reader::{Open, bookmarks, testing};
use doma_firefox_files::sqlite::{self, Cell, Form, Object};
use doma_firefox_files::{File, Trouble};
use std::io::Write;

#[test]
fn itself() {
    testing::reader();
}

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

/// Bookmarks on the toolbar, one behind the other.
fn database(count: i64) -> Vec<u8> {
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
    let (database, log, prefs) = (file(&database(count)), file(b""), file(b""));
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

#[test]
fn a_file_that_lies_is_only_a_file_that_cant_be_read() {
    testing::read_here("itself");
    let prefs = file(b"");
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
