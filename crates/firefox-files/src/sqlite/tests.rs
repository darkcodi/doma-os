//! Databases of many shapes, a `-wal` with everything that can be wrong with it, and files that lie.

use super::record::big;
use super::*;
use crate::{sites, zoom};
use std::io::{Seek, Write};
use std::process::{Command, Stdio};

/// The same made-up numbers each time.
struct Dice(u64);

impl Dice {
    fn throw(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % sides
    }
}

/// What a form gets in it: rows with everything that Firefox puts there, short and long.
fn filled(form: &Form, rows: usize, long: usize, dice: &mut Dice) -> Tables {
    let mut tables = form.empty();
    tables.counter = 7;
    let names: Vec<String> = tables.tables.iter().map(|(name, _)| name.clone()).collect();
    for name in names {
        let object = form.objects.iter().find(|one| one.name == name).unwrap();
        // No comma is inside of a field in these.
        let kinds: Vec<&str> = object.made_by.unwrap().split(',').collect();
        for at in 0..rows {
            let mut row = vec![];
            for kind in &kinds {
                let text = format!("https://{at}.example/{}", "ä".repeat(dice.throw(long)));
                let is_text = kind.contains("TEXT");
                let has_something = kind.contains("NOT NULL") || kind.contains("PRIMARY");
                row.push(match dice.throw(6) {
                    _ if kind.contains("INTEGER PRIMARY") => Cell::Null,
                    0 if !has_something => Cell::Null,
                    1 if !is_text => Cell::Real(dice.throw(1 << 30) as f64 / 7.0),
                    2 if !has_something => Cell::Bytes(vec![at as u8; dice.throw(long)]),
                    3 | 4 if !is_text => Cell::Number(dice.throw(1 << 31) as i64 - 500),
                    _ => Cell::Text(text),
                });
            }
            tables.add(&name, row).unwrap();
        }
        // As after somebody has deleted some.
        let rows = tables.table_mut(&name).unwrap();
        rows.retain(|_| dice.throw(9) > 0);
    }
    tables
}

/// A `-wal` with some changes, each of which is some pages and the number of all pages afterwards.
struct Log {
    bytes: Vec<u8>,
    sum: (u32, u32),
    salt: [u8; 8],
}

impl Log {
    fn new(size: usize, salt: u8) -> Log {
        let salt = [salt; 8];
        let mut log = Log {
            bytes: Vec::new(),
            sum: (0, 0),
            salt,
        };
        for number in [0x377f_0682, 3_007_000, size as u32, 0] {
            log.bytes.extend(u32::to_be_bytes(number));
        }
        log.bytes.extend(salt);
        log.add_up(0);
        log.bytes.extend(log.sum.0.to_be_bytes());
        log.bytes.extend(log.sum.1.to_be_bytes());
        log
    }

    fn add_up(&mut self, from: usize) {
        let word = |bytes: &[u8]| (big(bytes) as u32).swap_bytes();
        for pair in self.bytes[from..].chunks(8) {
            self.sum.0 = self
                .sum
                .0
                .wrapping_add(word(&pair[..4]))
                .wrapping_add(self.sum.1);
            self.sum.1 = self
                .sum
                .1
                .wrapping_add(word(&pair[4..]))
                .wrapping_add(self.sum.0);
        }
    }

    fn page(&mut self, number: u32, page: &[u8], count: u32) {
        let from = self.bytes.len();
        self.bytes.extend(number.to_be_bytes());
        self.bytes.extend(count.to_be_bytes());
        self.add_up(from);
        let page_from = self.bytes.len();
        self.bytes.extend(page);
        self.add_up(page_from);
        let mut about = self.salt.to_vec();
        about.extend(self.sum.0.to_be_bytes());
        about.extend(self.sum.1.to_be_bytes());
        self.bytes.splice(page_from..page_from, about);
    }

    /// Everything that makes `new` out of `old`.
    fn change(&mut self, old: &[u8], new: &[u8], size: usize) {
        let count = new.len() / size;
        let page = |file: &[u8], at: usize| file.get(at * size..(at + 1) * size).map(Vec::from);
        let changed: Vec<usize> = (0..count)
            .filter(|at| page(old, *at) != page(new, *at))
            .collect();
        for at in &changed {
            let is_last = changed.last() == Some(at);
            let all = if is_last { count as u32 } else { 0 };
            self.page(*at as u32 + 1, &page(new, *at).unwrap(), all);
        }
    }
}

#[test]
fn what_was_written_is_read_again() {
    let mut dice = Dice(1);
    for form in [&sites::FORM, &zoom::FORM] {
        for size in [2048_u16, 4096, 8192, PAGE] {
            for (rows, long) in [
                (0, 1),
                (1, 1),
                (5, 40),
                (40, 3),
                (90, 900),
                (700, 20),
                (30, 9000),
            ] {
                let tables = filled(form, rows, long, &mut dice);
                let file = writer::write(&tables, form, size).unwrap();
                assert_eq!(file.len() % usize::from(size), 0);
                let read = read(&file, b"", form).unwrap();
                assert_eq!(
                    read.tables, tables.tables,
                    "{rows} rows, {long} long, {size}"
                );
                assert_eq!(read.counter, 8);
            }
        }
    }
}

#[test]
fn a_table_that_nobody_knows_is_left_alone() {
    const ONE_MORE: Form = Form {
        objects: &[
            sites::FORM.objects[0],
            sites::FORM.objects[1],
            sites::FORM.objects[2],
            sites::FORM.objects[3],
            zoom::FORM.objects[0],
        ],
        ..sites::FORM
    };
    const ANOTHER_TEXT: Form = Form {
        objects: &[
            Object {
                made_by: Some("CREATE TABLE  moz_perms (id INTEGER PRIMARY KEY)"),
                ..sites::FORM.objects[0]
            },
            sites::FORM.objects[1],
            sites::FORM.objects[2],
            sites::FORM.objects[3],
        ],
        ..sites::FORM
    };
    let newer = Form {
        user_version: 14,
        ..sites::FORM
    };
    let logged = Form {
        has_log: true,
        ..sites::FORM
    };
    for form in [ONE_MORE, ANOTHER_TEXT, newer, logged] {
        let file = write(&form.empty(), &form).unwrap();
        assert!(read(&file, b"", &form).is_ok());
        assert_eq!(read(&file, b"", &sites::FORM), Err(Trouble::UnknownForm));
    }
}

#[test]
fn the_newest_whole_change_in_the_log_counts() {
    let size = 2048;
    let form = &zoom::FORM;
    let mut dice = Dice(2);
    let states = [(5, 30), (60, 100), (9, 3000)];
    let states = states.map(|(rows, long)| filled(form, rows, long, &mut dice));
    let files = states
        .clone()
        .map(|tables| writer::write(&tables, form, size).unwrap());
    let mut log = Log::new(size.into(), 1);
    let mut ends = vec![log.bytes.len()];
    for at in 1..files.len() {
        log.change(&files[at - 1], &files[at], size.into());
        ends.push(log.bytes.len());
    }
    let whole = |log: &[u8]| read(&files[0], log, form).unwrap().tables;
    assert_eq!(whole(b""), states[0].tables);
    // Cut off anywhere: what is finished until then.
    for cut in (0..log.bytes.len()).step_by(997).chain(ends.clone()) {
        let done = ends.iter().rposition(|end| *end <= cut).unwrap_or(0);
        assert_eq!(whole(&log.bytes[..cut]), states[done].tables, "{cut}");
    }
    // Begun anew, with old frames behind it.
    let mut anew = Log::new(size.into(), 2);
    anew.change(&files[0], &files[2], size.into());
    let long = anew.bytes.len();
    let mut both = log.bytes.clone();
    both.splice(..long.min(log.bytes.len()), anew.bytes);
    assert_eq!(whole(&both), states[2].tables);
}

#[test]
fn a_log_that_lies_never_makes_up_a_state() {
    let size = 2048;
    let form = &sites::FORM;
    let form = &Form {
        has_log: true,
        ..*form
    };
    let mut dice = Dice(3);
    let states = [4, 7].map(|rows| filled(form, rows, 30, &mut dice));
    let files = states
        .clone()
        .map(|tables| writer::write(&tables, form, size).unwrap());
    let mut log = Log::new(size.into(), 1);
    log.change(&files[0], &files[1], size.into());
    for at in 0..log.bytes.len() {
        let mut lie = log.bytes.clone();
        lie[at] ^= 0x41;
        match read(&files[0], &lie, form) {
            Ok(read) => assert_eq!(read.tables, states[0].tables, "{at}"),
            Err(why) => assert!(at < 32 && why == Trouble::UnknownForm, "{at} {why:?}"),
        }
    }
    // The checksums are right, and everything else is wrong.
    let page = &files[1][..usize::from(size)];
    for (number, count) in [(1, u32::MAX), (1, 1), (u32::MAX, 5), (0, 5), (2, 5)] {
        let mut log = Log::new(size.into(), 1);
        log.page(number, page, count);
        let _ = read(&files[0], &log.bytes, form);
    }
}

/// Each byte of a small file is another one. Whatever comes out, it comes soon, and nobody panics.
#[test]
fn each_byte_can_be_a_lie() {
    let mut dice = Dice(4);
    let mut form = zoom::FORM;
    form.has_map = false;
    let tables = filled(&form, 3, 300, &mut dice);
    let file = writer::write(&tables, &form, 2048).unwrap();
    assert!(file.len() < 60_000, "{}", file.len());
    let mut refused = 0;
    let mut lie = file.clone();
    for at in 0..file.len() {
        // Most of what is 0 is empty.
        let values = [0xff, file[at] ^ 1, file[at] ^ 0x80, 0];
        let count = if file[at] == 0 { 1 } else { 4 };
        for value in &values[..count] {
            lie[at] = *value;
            refused += usize::from(read(&lie, b"", &form).is_err());
        }
        lie[at] = file[at];
        if at < 2048 {
            assert!(read(&file[..at], b"", &form).is_err());
        }
    }
    assert!(refused > 300, "{refused}");
}

/// The first page of a table by its place among all of them, in a file of [`writer`].
fn root(file: &mut [u8], size: usize, at: usize) -> &mut [u8] {
    &mut file[(1 + at) * size..(2 + at) * size]
}

#[test]
fn no_loop_goes_on_for_ever() {
    let form = &sites::FORM;
    let size = 2048;
    let tables = filled(form, 400, 4, &mut Dice(5));
    let file = writer::write(&tables, form, size as u16).unwrap();
    // The first page of `moz_perms` is above others, and names itself.
    let mut lie = file.clone();
    let page = root(&mut lie, size, 0);
    assert_eq!(page[0], 5);
    page[8..12].copy_from_slice(&2_u32.to_be_bytes());
    assert_eq!(read(&lie, b"", form), Err(Trouble::Damaged));
    // Two pages that name each other.
    let mut lie = file.clone();
    let [one, other] = [2_u32, 3].map(u32::to_be_bytes);
    root(&mut lie, size, 0)[8..12].copy_from_slice(&other);
    root(&mut lie, size, 1)[..1].copy_from_slice(&[5]);
    root(&mut lie, size, 1)[3..12].copy_from_slice(&[0; 9]);
    root(&mut lie, size, 1)[8..12].copy_from_slice(&one);
    assert_eq!(read(&lie, b"", form), Err(Trouble::Damaged));
    // A row that says it is very long, in a page that says it goes on in itself.
    let mut tables = form.empty();
    let mut row = vec![Cell::Null; 7];
    row[1] = Cell::Text("x".repeat(9000));
    tables.add("moz_perms", row).unwrap();
    let mut lie = writer::write(&tables, form, size as u16).unwrap();
    // What doesn't fit begins behind the first page of everything, which is the sixth.
    lie[5 * size..5 * size + 4].copy_from_slice(&6_u32.to_be_bytes());
    for (long, expected) in [
        (100_000, Trouble::Damaged),
        (400_000_000, Trouble::TooLarge),
        (u64::MAX, Trouble::TooLarge),
    ] {
        let mut row = Vec::new();
        record::put_varint(long, &mut row);
        record::put_varint(1, &mut row);
        // The page that comes again and again ends like this.
        row.resize(size - 8 - 10, 0xff);
        row.extend(6_u32.to_be_bytes());
        let page = root(&mut lie, size, 0);
        let place = size - row.len();
        page[8..10].copy_from_slice(&(place as u16).to_be_bytes());
        page[place..].copy_from_slice(&row);
        assert_eq!(read(&lie, b"", form), Err(expected), "{long}");
    }
}

/// SQLite calls such a file damaged, too. For us it would be one from which somebody has deleted everything.
#[test]
fn a_page_without_entries_is_no_empty_table() {
    let form = &sites::FORM;
    let size = 2048;
    let file = writer::write(&filled(form, 400, 4, &mut Dice(7)), form, size as u16).unwrap();
    // The first page of `moz_perms` is above others. Behind all first pages come those below it.
    let mut first = file.clone();
    let page = root(&mut first, size, 0);
    assert_eq!(page[0], 5);
    page[3..5].fill(0);
    let mut below = file.clone();
    let page = root(&mut below, size, form.objects.len());
    assert_eq!(page[0], 13);
    page[3..5].fill(0);
    for lie in [&first, &below] {
        assert_eq!(read(lie, b"", form), Err(Trouble::Damaged));
        let moment = Moment::in_memory(lie).unwrap();
        let table = moment.table("moz_perms", &["type"]).unwrap();
        assert_eq!(table.row(1), Err(Trouble::Damaged));
    }
    let empty = write(&form.empty(), form).unwrap();
    assert_eq!(read(&empty, b"", form).unwrap().table("moz_perms"), []);
}

fn on_disk(bytes: &[u8]) -> File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(bytes).unwrap();
    file
}

fn replace(mut file: &File, bytes: &[u8]) {
    file.rewind().unwrap();
    file.write_all(bytes).unwrap();
    file.set_len(bytes.len() as u64).unwrap();
}

/// How many rows a table has, and the text in the last of them.
fn look(moment: &Moment<'_>) -> Result<(usize, String), Trouble> {
    let table = moment.table("settings", &["name", "id"])?;
    let rows = table.rows()?;
    let last = rows.last().map_or(0, |(number, _)| *number);
    let row = table.row(last)?.ok_or(Trouble::Damaged)?;
    assert_eq!(table.row(last + 1), Ok(None));
    assert_eq!(table.row(-1), Ok(None));
    Ok((rows.len(), row[0].text().into()))
}

#[test]
fn somebody_who_writes_meanwhile_is_noticed() {
    let form = &zoom::FORM;
    let size = PAGE;
    let of = |count: usize| {
        let mut tables = form.empty();
        for at in 1..=count {
            let row = vec![Cell::Null, Cell::Text(format!("{at} of {count}"))];
            tables.add("settings", row).unwrap();
        }
        writer::write(&tables, form, size).unwrap()
    };
    let (old, new) = (of(5), of(3000));
    let mut log = Log::new(size.into(), 1);
    log.change(&old, &new, size.into());
    let tries = std::cell::Cell::new(0);
    let count = || {
        tries.set(tries.get() + 1);
        tries.get()
    };
    // Only in the log: that is a whole change.
    let (file, wal) = (on_disk(&old), on_disk(&log.bytes));
    let expected = (3000, String::from("3000 of 3000"));
    assert_eq!(steady(&file, Some(&wal), look), Ok(expected.clone()));
    assert_eq!(steady(&file, None, look), Ok((5, "5 of 5".into())));
    // Firefox brings it into the file while somebody reads.
    let found = steady(&file, None, |moment| {
        let found = look(moment);
        if count() == 1 {
            replace(&file, &new);
        }
        found
    });
    assert_eq!((found, tries.replace(0)), (Ok(expected.clone()), 2));
    // It begins the log anew. What was damaged by that is none.
    let found = steady(&file, Some(&wal), |moment| {
        if count() == 1 {
            replace(&wal, &Log::new(size.into(), 2).bytes);
            return Err(Trouble::Damaged);
        }
        look(moment)
    });
    assert_eq!((found, tries.replace(0)), (Ok(expected), 2));
    // It never stops.
    let found = steady(&file, Some(&wal), |moment| {
        replace(&wal, &Log::new(size.into(), count() as u8).bytes);
        look(moment)
    });
    assert_eq!((found, tries.replace(0)), (Err(Trouble::Busy), TRIES));
    // Nobody writes, and it is damaged nevertheless.
    let found: Result<(), Trouble> = steady(&file, None, |_| {
        count();
        Err(Trouble::Damaged)
    });
    assert_eq!((found, tries.replace(0)), (Err(Trouble::Damaged), DAMAGED));
}

/// `sqlite3` answers one question about a file.
fn asked(program: &std::ffi::OsStr, file: &std::path::Path, question: &str) -> String {
    let mut sqlite = Command::new(program)
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("DOMA_SQLITE names the sqlite3 program");
    let mut words = sqlite.stdin.take().unwrap();
    words.write_all(question.as_bytes()).unwrap();
    drop(words);
    let said = sqlite.wait_with_output().unwrap();
    assert!(said.status.success());
    String::from_utf8(said.stdout).unwrap()
}

/// Files of many shapes for SQLite itself, and back after it has written into them. `DOMA_SQLITE` names it, version 3.50 or newer.
#[test]
#[ignore = "needs the sqlite3 program in DOMA_SQLITE"]
fn sqlite_says_the_same() {
    let program = std::env::var_os("DOMA_SQLITE").expect("DOMA_SQLITE names sqlite3");
    let folder = tempfile::tempdir().unwrap();
    let mut dice = Dice(6);
    let shapes = [
        (0, 1),
        (3, 5),
        (40, 3),
        (90, 900),
        (900, 12),
        (60, 9000),
        (3000, 60),
    ];
    for (form, names) in [
        (&sites::FORM, ["moz_perms", "moz_origin_interactions"]),
        (&zoom::FORM, ["prefs", "settings"]),
    ] {
        for size in [2048, 4096, PAGE] {
            for (rows, long) in shapes {
                let about = format!("{} rows, {long} long, {size}, {}", rows, names[0]);
                let tables = filled(form, rows, long, &mut dice);
                let path = folder.path().join("one.sqlite");
                std::fs::write(&path, writer::write(&tables, form, size).unwrap()).unwrap();
                let ask = |question: &str| asked(&program, &path, question);
                assert_eq!(ask("pragma integrity_check;"), "ok\n", "{about}");
                // Each field with its kind, as SQLite sees it.
                for (name, rows) in &tables.tables {
                    let object = form.objects.iter().find(|one| one.name == name).unwrap();
                    let fields = fields(object.made_by.unwrap());
                    let hex = |bytes: &[u8]| -> String {
                        bytes.iter().map(|byte| format!("{byte:02X}")).collect()
                    };
                    let mut expected = String::new();
                    for (number, row) in rows {
                        expected += &number.to_string();
                        for (at, cell) in row.iter().enumerate() {
                            expected += &match cell {
                                Cell::Null if at == 0 => format!("|integer {number}"),
                                Cell::Null => "|null ".into(),
                                Cell::Number(number) => format!("|integer {number}"),
                                Cell::Real(real) => format!("|real {}", hex(&real.to_be_bytes())),
                                Cell::Text(text) => format!("|text {}", hex(text.as_bytes())),
                                Cell::Bytes(bytes) => format!("|blob {}", hex(bytes)),
                            };
                        }
                        expected.push('\n');
                    }
                    let field = |field: &String| {
                        format!(
                            "typeof({field}) || ' ' || case typeof({field}) when 'real' then hex(ieee754_to_blob({field})) \
                             when 'integer' then {field} else hex({field}) end"
                        )
                    };
                    let list: Vec<String> = fields.iter().map(field).collect();
                    let list = list.join(", ");
                    let said = ask(&format!("select rowid, {list} from {name} order by rowid;"));
                    assert!(said == expected, "{about}, {name}");
                }
                // It goes on writing in our file, with its own ways to divide pages.
                let [first, second] = names;
                ask(&format!(
                    "pragma journal_mode; delete from {first} where rowid % 3 = 0; \
                     update {second} set rowid = rowid + 100000 where rowid % 2 = 0; \
                     pragma incremental_vacuum; pragma wal_checkpoint;"
                ));
                assert_eq!(ask("pragma integrity_check;"), "ok\n", "{about}");
                let after = read(&std::fs::read(&path).unwrap(), b"", form).unwrap();
                let numbers = |name| -> String {
                    let rows = after.table(name).iter();
                    rows.map(|(number, _)| format!("{number}\n")).collect()
                };
                for name in names {
                    let question = format!("select rowid from {name} order by rowid;");
                    assert_eq!(ask(&question), numbers(name), "{about}");
                }
                std::fs::remove_file(path).unwrap();
            }
        }
    }
}
