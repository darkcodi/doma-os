//! The form of SQLite's files, as far as Firefox's three databases need it.
//!
//! - [`read`] and [`write()`] take a small one whole. SQLite's own rules for changing a file in place aren't here, and nothing of them is needed: a
//!   new file takes the place of the old one while Firefox is closed. That works only for a database that is [exactly as expected](Form).
//! - [`steady`] reads some pages of a large one **while Firefox writes into it**, without a lock and without a copy.
//!
//! There is no SQL and no SQLite. What a file has to be is in <https://sqlite.org/fileformat2.html>.

mod pages;
mod record;
#[cfg(test)]
mod tests;
mod writer;

use crate::Trouble;
use pages::{Main, Pages, read_at};
use record::Odd;
use std::fs::File;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The size of a page in all of Firefox's databases.
const PAGE: u16 = 32768;

/// What a field has.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Number(i64),
    Real(f64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Cell {
    /// Nothing if it is something else.
    pub fn text(&self) -> &str {
        match self {
            Cell::Text(text) => text,
            _ => "",
        }
    }

    /// 0 if it is something else.
    pub fn number(&self) -> i64 {
        match self {
            Cell::Number(number) => *number,
            _ => 0,
        }
    }
}

/// The number of a row, and its fields. A field that is the number of the row, such as `id`, is `Null`.
pub type Line = (i64, Vec<Cell>);

/// A small database, whole.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tables {
    /// By their name, in the order of the [`Form`].
    pub tables: Vec<(String, Vec<Line>)>,
    /// The counter in the head of the file. The next one has to be higher.
    pub counter: u32,
}

impl Tables {
    /// Its rows, in the order of their numbers.
    pub fn table(&self, name: &str) -> &[Line] {
        let table = self.tables.iter().find(|(one, _)| one == name);
        table.map_or(&[], |(_, rows)| rows)
    }

    pub fn table_mut(&mut self, name: &str) -> Result<&mut Vec<Line>, Trouble> {
        let table = self.tables.iter_mut().find(|(one, _)| one == name);
        table.map(|(_, rows)| rows).ok_or(Trouble::UnknownForm)
    }

    /// Puts a row at the end, and says its number.
    pub fn add(&mut self, name: &str, row: Vec<Cell>) -> Result<i64, Trouble> {
        let rows = self.table_mut(name)?;
        let last = rows.last().map_or(0, |(number, _)| *number);
        let number = last.max(0).checked_add(1).ok_or(Trouble::Damaged)?;
        rows.push((number, row));
        Ok(number)
    }
}

/// What a small database has to look like. Anything else is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Form {
    /// Everything in it, in the order of the file.
    pub objects: &'static [Object],
    pub user_version: u32,
    /// Bytes 40 to 43.
    pub cookie: u32,
    /// Whether it has a `-wal`.
    pub has_log: bool,
    /// Whether page 2 is a map of all pages.
    pub has_map: bool,
}

impl Form {
    /// The same database without a row.
    pub fn empty(&self) -> Tables {
        let tables = self
            .objects
            .iter()
            .filter(|object| object.kind == "table")
            .map(|object| (object.name.into(), Vec::new()));
        Tables {
            tables: tables.collect(),
            counter: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Object {
    /// `table` or `index`.
    pub kind: &'static str,
    pub name: &'static str,
    /// The one that it belongs to.
    pub table: &'static str,
    /// For an index: which fields, by their place in the table.
    pub fields: &'static [usize],
    /// `None`: SQLite has made it by itself.
    pub made_by: Option<&'static str>,
}

/// All of a small database, with what its `-wal` says. Whoever writes it again gets a database that has nothing more and nothing less in it, so
/// each `CREATE` has to be the known one, letter by letter.
pub fn read(file: &[u8], log: &[u8], form: &Form) -> Result<Tables, Trouble> {
    let pages = Pages::of(Main::Here(file), log)?;
    let objects = pages.objects()?;
    let is_known = pages.head(60)? == form.user_version
        && pages.has_log()? == form.has_log
        && objects.len() == form.objects.len();
    if !is_known {
        return Err(Trouble::UnknownForm);
    }
    let mut tables = Vec::new();
    for object in form.objects {
        let root = objects.iter().find_map(|found| {
            let is_it = [object.kind, object.name, object.table]
                .iter()
                .zip(found)
                .all(|(text, cell)| cell.text() == *text);
            let is_as_made = match (&found[4], object.made_by) {
                (Cell::Null, None) => true,
                (Cell::Text(found), Some(made_by)) => found == made_by,
                _ => false,
            };
            (is_it && is_as_made).then(|| found[3].number())
        });
        let root = root.ok_or(Trouble::UnknownForm)?;
        if object.kind != "table" {
            continue;
        }
        let fields = fields(object.made_by.unwrap_or_default()).len();
        let all: Vec<usize> = (0..fields).collect();
        let mut rows = Vec::new();
        pages.rows(first_page(root)?, |number, row| {
            let (row, count) = record::read(row, &all, Odd::Refused)?;
            rows.push((number, row));
            (count == fields).then_some(()).ok_or(Trouble::Damaged)
        })?;
        tables.push((object.name.into(), rows));
    }
    Ok(Tables {
        tables,
        counter: pages.head(24)?,
    })
}

/// A whole new file, with the next counter.
pub fn write(tables: &Tables, form: &Form) -> Result<Vec<u8>, Trouble> {
    writer::write(tables, form, PAGE)
}

fn first_page(root: i64) -> Result<u32, Trouble> {
    u32::try_from(root).map_err(|_| Trouble::Damaged)
}

/// The names in `CREATE TABLE name (…)`, in their order and in small letters. Something like `UNIQUE (a, b)` at the end is one, too, and does no
/// harm there.
fn fields(made_by: &str) -> Vec<String> {
    let mut depth = 0;
    let mut fields = vec![String::new()];
    for c in made_by.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 1 => fields.push(String::new()),
            _ => {}
        }
        if let Some(field) = fields.last_mut().filter(|_| depth == 1) {
            field.push(c);
        }
    }
    let name = |field: &String| {
        let words = field.trim_start_matches(['(', ',']);
        let name = words.split_whitespace().next().unwrap_or_default();
        name.trim_matches(['"', '`', '[', ']']).to_lowercase()
    };
    fields.iter().map(name).collect()
}

/// One moment of a large database.
#[derive(Debug)]
pub struct Moment<'a> {
    pages: Pages<'a>,
}

/// One of its tables, with the fields that somebody wants.
#[derive(Debug)]
pub struct Table<'m> {
    pages: &'m Pages<'m>,
    root: u32,
    fields: Vec<usize>,
}

impl Moment<'_> {
    /// One that is over already, for tests that change each byte of it.
    #[cfg(test)]
    pub(crate) fn in_memory(file: &[u8]) -> Result<Moment<'_>, Trouble> {
        let pages = Pages::of(Main::Here(file), &[])?;
        Ok(Moment { pages })
    }

    /// The `user_version`, which says which form it is.
    pub fn version(&self) -> Result<u32, Trouble> {
        self.pages.head(60)
    }

    /// A table, and some of its fields by their names, in small letters.
    pub fn table(&self, name: &str, wanted: &[&str]) -> Result<Table<'_>, Trouble> {
        let objects = self.pages.objects()?;
        let is_it = |object: &&Vec<Cell>| object[0].text() == "table" && object[1].text() == name;
        let object = objects.iter().find(is_it).ok_or(Trouble::UnknownForm)?;
        let there = fields(object[4].text());
        let place = |field: &&str| there.iter().position(|one| one == field);
        let fields: Option<Vec<usize>> = wanted.iter().map(place).collect();
        Ok(Table {
            pages: &self.pages,
            root: first_page(object[3].number())?,
            fields: fields.ok_or(Trouble::UnknownForm)?,
        })
    }
}

impl Table<'_> {
    /// All rows, in the order of their numbers. Text that isn't UTF-8 has U+FFFD in it.
    pub fn rows(&self) -> Result<Vec<Line>, Trouble> {
        let mut rows = Vec::new();
        self.pages.rows(self.root, |number, row| {
            rows.push((number, record::read(row, &self.fields, Odd::Replaced)?.0));
            Ok(())
        })?;
        Ok(rows)
    }

    /// One row by its number, if there is one.
    pub fn row(&self, number: i64) -> Result<Option<Vec<Cell>>, Trouble> {
        let row = self.pages.row(self.root, number)?;
        let read = |row: Vec<u8>| Ok(record::read(&row, &self.fields, Odd::Replaced)?.0);
        row.map(read).transpose()
    }
}

/// So often somebody may write while we read. With the rests between, that is about two seconds.
const TRIES: u32 = 20;
/// Damage counts only if nobody has written meanwhile, and only after it was there so often.
const DAMAGED: u32 = 5;
/// The clock of files stands still for as long as this, on kernels before 6.13. Within that, somebody could write twice and nobody would see it.
const TICK: Duration = Duration::from_millis(12);

/// If it is the same afterwards, nobody has written into the file.
#[derive(PartialEq)]
struct Stamp {
    size: i64,
    written: (i64, i64),
}

fn stamp(file: &File) -> Result<Stamp, Trouble> {
    let state = rustix::fs::fstat(file).map_err(|_| Trouble::Damaged)?;
    Ok(Stamp {
        size: state.st_size,
        written: (state.st_mtime, state.st_mtime_nsec as i64),
    })
}

/// The stamp, once each further change gives the file another one.
fn settled(file: &File) -> Result<Stamp, Trouble> {
    let stamp = stamp(file)?;
    let written = u64::try_from(stamp.written.0).unwrap_or(0);
    let written = Duration::new(written, stamp.written.1 as u32);
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    // It can also be from the future, if somebody has set the clock.
    let age = now.unwrap_or_default().checked_sub(written);
    if age.is_none_or(|age| age < TICK) {
        std::thread::sleep(TICK);
    }
    Ok(stamp)
}

/// All of the `-wal`.
fn whole(log: &File) -> Result<Vec<u8>, Trouble> {
    let most = crate::File::BookmarksLog.most();
    let mut bytes = Vec::new();
    loop {
        let from = bytes.len();
        bytes.resize(from + (1 << 20), 0);
        let long = read_at(log, from as u64, &mut bytes[from..])?;
        bytes.truncate(from + long);
        if bytes.len() > most {
            return Err(Trouble::TooLarge);
        }
        if long == 0 {
            return Ok(bytes);
        }
    }
}

/// Runs `look` on one moment, and again if somebody has written meanwhile. `log`: the `-wal`, if there is one.
///
/// Firefox writes into the file itself only when it brings over what is in the `-wal`. So whatever changes there is in the `-wal` that we have,
/// and does no harm, or it is newer. Then the time of the file is another one. And before the `-wal` is begun anew, it gets another head. If both
/// are the same afterwards, everything belongs together.
pub fn steady<T>(
    file: &File,
    log: Option<&File>,
    look: impl Fn(&Moment<'_>) -> Result<T, Trouble>,
) -> Result<T, Trouble> {
    let mut damaged = 0;
    for again in 0..TRIES {
        let before = settled(file)?;
        let bytes = log.map_or(Ok(Vec::new()), whole)?;
        let found = Pages::of(Main::Open(file), &bytes).and_then(|pages| {
            // Without a `-wal`, a journal would say what is half done, and nobody here reads that.
            match pages.has_log()? {
                true => look(&Moment { pages }),
                false => Err(Trouble::UnknownForm),
            }
        });
        let mut head = [0; 32];
        let long = log.map_or(Ok(0), |log| read_at(log, 0, &mut head))?;
        let is_same = stamp(file)? == before && bytes.get(..32).unwrap_or(&bytes) == &head[..long];
        match found {
            Err(Trouble::Damaged) if is_same && damaged + 1 < DAMAGED => damaged += 1,
            found if is_same => return found,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(1 << again.min(7)));
    }
    Err(Trouble::Busy)
}
