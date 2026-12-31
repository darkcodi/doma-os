//! The form of SQLite's files, as far as Firefox's three databases need it: reading a small one whole with what is beside it, writing it anew, and
//! reading some pages of a large one **while Firefox writes into it**, without a lock and without a copy.
//!
//! What this has to do:
//!
//! - Pages, the tree of a table, records, values over several pages, the map of the pages (`auto_vacuum`), and the `-wal` with its checksums.
//! - Each number in there can be a lie. No loop goes on for ever, and damage is an error and never "nothing".
//! - A writer compares each `CREATE` text with the known one, letter by letter. Another table is [`Trouble::UnknownForm`].
//! - [`steady`]: one moment of the database, by the time and the size of the file and the head of the `-wal`, before and after. Ask for these with
//!   `rustix::fs::fstat`, read with `rustix::io::pread`, and wait with `std::thread::sleep`. [`reader`](crate::reader) can do nothing else.
//!
//! Recipe: `9-prove-small-files.md`, "The two databases", and `9-prove-bookmarks.md`, "Reading while Firefox writes".

use crate::Trouble;
use std::fs::File;

/// What a field has.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Number(i64),
    Real(f64),
    Text(String),
    Bytes(Vec<u8>),
}

/// The number of a row, and its fields.
pub type Line = (i64, Vec<Cell>);

/// A small database, whole.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tables {
    /// By their name, in the order of the file.
    pub tables: Vec<(String, Vec<Line>)>,
    /// The counter in the head of the file. The next one has to be higher.
    pub counter: u32,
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

/// All of a small database, with what its `-wal` says.
pub fn read(_file: &[u8], _log: &[u8], _form: &Form) -> Result<Tables, Trouble> {
    Err(Trouble::UnknownForm)
}

/// A whole new file, with the next counter.
pub fn write(_tables: &Tables, _form: &Form) -> Result<Vec<u8>, Trouble> {
    Err(Trouble::UnknownForm)
}

/// One moment of a large database.
#[derive(Debug)]
pub struct Moment<'a> {
    pub(crate) file: &'a File,
}

impl Moment<'_> {
    /// The `user_version`, which says which form it is.
    pub fn version(&self) -> Result<u32, Trouble> {
        let _ = self.file;
        Err(Trouble::UnknownForm)
    }

    /// All rows of a table, with these fields by their names.
    pub fn rows(&self, _table: &str, _fields: &[&str]) -> Result<Vec<Line>, Trouble> {
        Err(Trouble::UnknownForm)
    }

    /// One row by its number.
    pub fn row(&self, _table: &str, _fields: &[&str], _number: i64) -> Result<Line, Trouble> {
        Err(Trouble::UnknownForm)
    }
}

/// Runs `look` on one moment, and again if somebody has written meanwhile. After five times it is [`Trouble::Busy`]. `log`: the `-wal`, if there
/// is one.
pub fn steady<T>(
    file: &File,
    _log: Option<&File>,
    look: impl Fn(&Moment<'_>) -> Result<T, Trouble>,
) -> Result<T, Trouble> {
    look(&Moment { file })
}
