//! Made-up bookmarks in the tables of Firefox 162, and rows that no Firefox would write.

use super::*;
use crate::sqlite::{Form, Object, Tables, write};
use std::io::Write;

const fn table(name: &'static str, made_by: &'static str) -> Object {
    Object {
        kind: "table",
        name,
        table: name,
        fields: &[],
        made_by: Some(made_by),
    }
}

/// Without the indexes and the rest of the history, which nobody reads.
const FORM: Form = Form {
    user_version: 89,
    cookie: 45,
    has_log: true,
    has_map: false,
    objects: &[
        table(
            "moz_places",
            "CREATE TABLE moz_places (   id INTEGER PRIMARY KEY, url LONGVARCHAR, title LONGVARCHAR, rev_host LONGVARCHAR, \
             visit_count INTEGER DEFAULT 0)",
        ),
        table(
            "moz_bookmarks",
            "CREATE TABLE moz_bookmarks (  id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER DEFAULT NULL, parent INTEGER, \
             position INTEGER, title LONGVARCHAR, keyword_id INTEGER, folder_type TEXT, dateAdded INTEGER, lastModified INTEGER, \
             guid TEXT, syncStatus INTEGER NOT NULL DEFAULT 0, syncChangeCounter INTEGER NOT NULL DEFAULT 1)",
        ),
        table(
            "moz_keywords",
            "CREATE TABLE moz_keywords (  id INTEGER PRIMARY KEY AUTOINCREMENT, keyword TEXT UNIQUE, place_id INTEGER, post_data TEXT)",
        ),
    ],
};

const MENU_AT: i64 = 2;
const TOOLBAR_AT: i64 = 3;
const TAGS_AT: i64 = 4;
const OTHER_AT: i64 = 5;
const MOBILE_AT: i64 = 6;

fn text(text: &str) -> Cell {
    Cell::Text(text.into())
}

/// The tables of a Firefox that somebody uses.
struct Made(Tables);

impl Made {
    /// With the folders that are always there.
    fn new() -> Made {
        let mut made = Made(FORM.empty());
        for (at, (guid, title)) in [
            (TOP, ""),
            ("menu________", "menu"),
            ("toolbar_____", "toolbar"),
            (TAGS, "tags"),
            ("unfiled_____", "unfiled"),
            (MOBILE, "mobile"),
        ]
        .into_iter()
        .enumerate()
        {
            let above = i64::from(at > 0);
            let place = Cell::Null;
            made.row(
                [FOLDER, above, at as i64],
                place,
                title,
                1_798_747_436_808_000 + at as i64,
                guid,
            );
        }
        made
    }

    fn row(
        &mut self,
        [kind, parent, position]: [i64; 3],
        place: Cell,
        title: &str,
        added: i64,
        guid: &str,
    ) -> i64 {
        let number = Cell::Number;
        let row = vec![
            Cell::Null,
            number(kind),
            place,
            number(parent),
            number(position),
            if title.is_empty() {
                Cell::Null
            } else {
                text(title)
            },
            Cell::Null,
            Cell::Null,
            number(added),
            number(added + 7),
            text(guid),
            number(1),
            number(1),
        ];
        self.0.add("moz_bookmarks", row).unwrap()
    }

    fn place(&mut self, url: &str) -> i64 {
        let places = self.0.table("moz_places");
        if let Some((number, _)) = places.iter().find(|(_, row)| row[1].text() == url) {
            return *number;
        }
        let row = vec![
            Cell::Null,
            text(url),
            Cell::Null,
            Cell::Null,
            Cell::Number(3),
        ];
        self.0.add("moz_places", row).unwrap()
    }

    fn mark(&mut self, parent: i64, position: i64, title: &str, url: &str) -> i64 {
        let place = Cell::Number(self.place(url));
        self.row(
            [MARK, parent, position],
            place,
            title,
            1_700_000_000_999_999,
            "x",
        )
    }

    fn folder(&mut self, parent: i64, position: i64, title: &str) -> i64 {
        self.row(
            [FOLDER, parent, position],
            Cell::Null,
            title,
            1_600_000_000_000_000,
            "y",
        )
    }

    fn tag(&mut self, tag: &str, url: &str) {
        let folder = self.folder(TAGS_AT, 0, tag);
        self.mark(folder, 0, "", url);
    }

    fn keyword(&mut self, word: &str, url: &str, post: &str) {
        let place = Cell::Number(self.place(url));
        let row = vec![Cell::Null, text(word), place, text(post)];
        self.0.add("moz_keywords", row).unwrap();
    }

    fn file(&self) -> Vec<u8> {
        write(&self.0, &FORM).unwrap()
    }

    fn found(&self) -> Result<BookmarksNow, Trouble> {
        in_memory(&self.file())
    }
}

fn in_memory(file: &[u8]) -> Result<BookmarksNow, Trouble> {
    Rows::of(&Moment::in_memory(file)?)?.bookmarks()
}

fn mark(title: &str, url: &str) -> Mark {
    Mark {
        title: title.into(),
        url: url.into(),
        added: 1_700_000_000,
        ..Mark::default()
    }
}

#[test]
fn the_tree_is_as_somebody_sees_it() {
    let mut made = Made::new();
    let rust = "https://www.rust-lang.org/";
    let search = "https://example.org/?q=%s";
    // The places on purpose not in the order of the rows.
    made.mark(TOOLBAR_AT, 2, " Rust ", rust);
    made.row([LINE, TOOLBAR_AT, 1], Cell::Null, "", 5, "z");
    made.mark(TOOLBAR_AT, 0, "Doma", "https://doma.example");
    let work = made.folder(MENU_AT, 0, "Work");
    let empty = made.folder(work, 1, "");
    made.mark(work, 0, "Search", search);
    made.mark(OTHER_AT, 0, "Again", rust);
    made.tag("dev", rust);
    made.tag("Aa", rust);
    made.keyword("s", search, "a=%s");
    // One for an address that is no bookmark.
    made.keyword("old", "https://old.example/", "");
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(&made.file()).unwrap();
    let prefs = Prefs::from([(
        "browser.places.importBookmarksHTML".into(),
        Value::Flag(true),
    )]);
    let now = read(&file, None, &prefs).unwrap();
    let tagged = |title| {
        Item::Mark(Mark {
            tags: vec!["Aa".into(), "dev".into()],
            ..mark(title, rust)
        })
    };
    let folder = |title: &str, items| {
        Item::Folder(Folder {
            title: title.into(),
            items,
            added: 1_600_000_000,
        })
    };
    let with_word = Mark {
        keywords: vec![Keyword {
            word: "s".into(),
            post: "a=%s".into(),
        }],
        ..mark("Search", search)
    };
    let tree = Tree {
        toolbar: vec![
            Item::Mark(mark("Doma", "https://doma.example/")),
            Item::Line,
            tagged("Rust"),
        ],
        menu: vec![folder(
            "Work",
            vec![Item::Mark(with_word), folder("", vec![])],
        )],
        other: vec![tagged("Again")],
    };
    let expected = BookmarksNow {
        tree,
        made: 1_798_747_436_808_000,
        mobile_changed: 1_798_747_436_808_012,
        import_waits: true,
        ..BookmarksNow::default()
    };
    assert_eq!(now, expected);
    assert!(empty > work);
}

#[test]
fn what_an_import_would_lose_is_known_before() {
    let fine = "https://example.org/";
    let long_tag = "x".repeat(101);
    let long_url = format!("https://example.org/{}", "x".repeat(ADDRESS));
    let longer_url = format!("ssh://example.org/{}", "^".repeat(ADDRESS / 2));
    type Case<'c> = (&'c str, &'c dyn Fn(&mut Made));
    let cases: [Case<'_>; 11] = [
        ("no address", &|made| {
            _ = made.mark(MENU_AT, 0, "", "http://")
        }),
        ("a long one", &|made| {
            _ = made.mark(MENU_AT, 0, "", &long_url)
        }),
        ("one that gets longer in the file", &|made| {
            _ = made.mark(MENU_AT, 0, "", &longer_url)
        }),
        ("a way to a folder that gets another name", &|made| {
            made.row([FOLDER, MENU_AT, 0], Cell::Null, "Work", 0, "zKTm5d1MG46d");
            let way = "place:sort=1&parent=zKTm5d1MG46d";
            made.mark(MENU_AT, 1, "", way);
        }),
        ("two words from before Firefox knew better", &|made| {
            made.mark(MENU_AT, 0, "", fine);
            made.keyword("a", fine, "");
            made.keyword("b", fine, "");
        }),
        ("a comma", &|made| made.tag("a,b", fine)),
        ("a long tag", &|made| made.tag(&long_tag, fine)),
        ("two words", &|made| {
            made.keyword("a", fine, "");
            made.keyword("b", fine, "x=%s");
        }),
        ("a kind from later", &|made| {
            made.row([9, MENU_AT, 0], Cell::Null, "", 0, "z");
        }),
        ("no place", &|made| {
            made.row([MARK, MENU_AT, 0], Cell::Number(999), "", 0, "z");
        }),
        ("no number", &|made| {
            made.row([MARK, MENU_AT, 0], Cell::Null, "", 0, "z");
        }),
    ];
    for (name, change) in cases {
        let mut made = Made::new();
        made.mark(TOOLBAR_AT, 0, "Fine", fine);
        assert!(!made.found().unwrap().cant_be_carried);
        change(&mut made);
        let now = made.found().unwrap();
        assert!(now.cant_be_carried, "{name}");
        assert!(!now.tree.toolbar.is_empty(), "{name}");
    }
    // Each of two bookmarks carries one.
    let mut made = Made::new();
    made.mark(TOOLBAR_AT, 0, "Fine", fine);
    made.mark(MENU_AT, 0, "Too", fine);
    made.keyword("a", fine, "");
    made.keyword("b", fine, "x=%s");
    // The folders that are always there keep their names, and what leads nowhere has nothing to lose.
    made.mark(MENU_AT, 1, "", "place:parent=toolbar_____&sort=8");
    made.mark(MENU_AT, 2, "", "place:parent=zKTm5d1MG46d");
    made.mark(MENU_AT, 3, "", "https://example.org/?parent=y");
    made.folder(MENU_AT, 4, "Its name is y");
    assert!(!made.found().unwrap().cant_be_carried);
    assert!(!made.found().unwrap().has_mobile);
    made.mark(MOBILE_AT, 0, "On the phone", fine);
    let now = made.found().unwrap();
    assert!(now.has_mobile && now.tree.marks().len() == 5);
}

#[test]
fn folders_that_lie_in_themselves_end() {
    let mut made = Made::new();
    let folder = made.folder(TOOLBAR_AT, 0, "In");
    for at in 0..50 {
        made.mark(folder, at, "", "https://example.org/");
    }
    let rows = made.0.table_mut("moz_bookmarks").unwrap();
    rows[TOOLBAR_AT as usize - 1].1[3] = Cell::Number(folder);
    assert_eq!(made.found(), Err(Trouble::Damaged));
    // Nobody gets there from the top, and Firefox doesn't show it either.
    let mut made = Made::new();
    let folder = made.folder(MENU_AT, 0, "Lost");
    let rows = made.0.table_mut("moz_bookmarks").unwrap();
    rows[folder as usize - 1].1[3] = Cell::Number(folder);
    assert_eq!(made.found().unwrap().tree, Tree::default());
}

#[test]
fn too_much_is_unknown_and_never_cut_off() {
    let deep = |depth: usize| {
        let mut made = Made::new();
        let mut folder = MENU_AT;
        for _ in 0..depth {
            folder = made.folder(folder, 0, "In");
        }
        made.found().map(|_| ())
    };
    assert_eq!(deep(limits::DEPTH), Ok(()));
    assert_eq!(deep(limits::DEPTH + 1), Err(Trouble::TooLarge));
    let many = |count: usize, url: &str| {
        let mut made = Made::new();
        let place = made.place(url);
        for at in 0..count {
            let about = [MARK, MENU_AT, at as i64];
            made.row(about, Cell::Number(place), "", 0, "x");
        }
        made.found().map(|_| ())
    };
    let fine = "https://example.org/";
    assert_eq!(many(limits::BOOKMARKS, fine), Ok(()));
    assert_eq!(many(limits::BOOKMARKS + 1, fine), Err(Trouble::TooLarge));
    // One long address, and thousands who have it.
    let long = format!("{fine}{}", "x".repeat(60_000));
    assert_eq!(many(1200, &long), Err(Trouble::TooLarge));
}

#[test]
fn a_firefox_that_nobody_knows_is_left_alone() {
    let made = Made::new();
    for (version, is_known) in [
        (85, false),
        (86, true),
        (87, false),
        (89, true),
        (90, false),
    ] {
        let form = Form {
            user_version: version,
            ..FORM
        };
        let found = in_memory(&write(&made.0, &form).unwrap());
        assert_eq!(found.is_ok(), is_known, "{version}");
    }
    for missing in 0..6 {
        let mut made = Made::new();
        made.0.table_mut("moz_bookmarks").unwrap()[missing].1[10] = text("other");
        assert_eq!(made.found(), Err(Trouble::Damaged), "{missing}");
    }
    assert_eq!(in_memory(b""), Err(Trouble::Damaged));
    // Without a `-wal`, a journal could say that half of it isn't true.
    let form = Form {
        has_log: false,
        ..FORM
    };
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(&write(&made.0, &form).unwrap()).unwrap();
    let found = read(&file, None, &Prefs::new());
    assert_eq!(found, Err(Trouble::UnknownForm));
}

/// Each byte is another one. Whatever comes out, nobody panics.
#[test]
fn each_byte_can_be_a_lie() {
    let mut made = Made::new();
    let work = made.folder(TOOLBAR_AT, 0, "Work");
    made.mark(work, 0, "Rust", "https://www.rust-lang.org/");
    made.mark(MENU_AT, 0, "Doma", "https://doma.example/");
    made.tag("dev", "https://www.rust-lang.org/");
    made.keyword("r", "https://www.rust-lang.org/", "");
    let file = made.file();
    let expected = in_memory(&file).unwrap();
    let (mut refused, mut others) = (0, 0);
    let mut lie = file.clone();
    for at in 0..file.len() {
        if file[at] == 0 && at % 101 != 0 {
            continue;
        }
        for value in [0, 0xff, file[at] ^ 1, file[at] ^ 0x80] {
            lie[at] = value;
            match in_memory(&lie) {
                Ok(now) => others += usize::from(now != expected),
                Err(_) => refused += 1,
            }
        }
        lie[at] = file[at];
    }
    assert!(refused > 300 && others > 300, "{refused} {others}");
}
