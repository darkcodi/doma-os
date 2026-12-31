//! Reads the rows of a table out of a database of SQLite. Cargo keeps in one when it used a crate last.
//!
//! Only as much of [the format](https://sqlite.org/fileformat2.html) as that needs, for a file that is small enough for the memory.
//! Every number in the file can be wrong: then rows are missing, and nothing worse.

/// Pages of one table. A real one of Cargo has 40.
const PAGES: usize = 100_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Nothing,
    Number(i64),
    /// Text, or bytes that are none.
    Bytes(Vec<u8>),
}

impl Value {
    pub fn number(&self) -> Option<i64> {
        match self {
            Value::Number(number) => Some(*number),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        std::str::from_utf8(self.bytes()?).ok()
    }
}

/// The rows of a table, with the names of its columns in the order they have in them. A column with the number of its row is empty.
pub(crate) fn rows(file: &[u8], table: &str) -> Option<Vec<Vec<Value>>> {
    let database = Database::open(file)?;
    // The first page is a table with all tables: kind, name, table, page, and the sentence that made it.
    let tables = database.read(1);
    let page = tables.iter().find_map(|row| {
        let is_it = row.first()?.text() == Some("table") && row.get(1)?.text() == Some(table);
        is_it.then(|| row.get(3)?.number())?
    })?;
    Some(database.read(usize::try_from(page).ok()?))
}

struct Database<'a> {
    file: &'a [u8],
    page: usize,
    /// What a page has for its content. Some programs keep the last bytes for themselves.
    usable: usize,
}

impl<'a> Database<'a> {
    fn open(file: &'a [u8]) -> Option<Self> {
        file.starts_with(b"SQLite format 3\0").then_some(())?;
        let page = match short(file, 16)? {
            1 => 65536,
            size => size,
        };
        let usable = page.checked_sub(usize::from(*file.get(20)?))?;
        // 480 is the least that SQLite itself allows.
        (page.is_power_of_two() && usable >= 480).then_some(Database { file, page, usable })
    }

    fn page(&self, number: usize) -> Option<&'a [u8]> {
        let start = number.checked_sub(1)?.checked_mul(self.page)?;
        self.file.get(start..start.checked_add(self.usable)?)
    }

    fn read(&self, first: usize) -> Vec<Vec<Value>> {
        let mut rows = Vec::new();
        let mut next = vec![first];
        let mut left = PAGES;
        while let Some(number) = next.pop() {
            // Also ends a tree that leads back into itself.
            let Some(fewer) = left.checked_sub(1) else {
                break;
            };
            left = fewer;
            self.one(number, &mut next, &mut rows);
        }
        rows
    }

    fn one(&self, number: usize, next: &mut Vec<usize>, rows: &mut Vec<Vec<Value>>) -> Option<()> {
        let page = self.page(number)?;
        // The first page begins with what the whole file is.
        let start = if number == 1 { 100 } else { 0 };
        let kind = *page.get(start)?;
        let count = short(page, start + 3)?;
        let cells = start + if kind == 5 { 12 } else { 8 };
        for index in 0..count {
            let Some(cell) = short(page, cells + index * 2) else {
                break;
            };
            match kind {
                // Leads to more pages.
                5 => next.extend(long(page, cell)),
                13 => rows.extend(self.row(page, cell)),
                _ => return None,
            }
        }
        if kind == 5 {
            next.push(long(page, start + 8)?);
        }
        Some(())
    }

    fn row(&self, page: &[u8], at: usize) -> Option<Vec<Value>> {
        let (size, at) = varint(page, at)?;
        let (_, at) = varint(page, at)?;
        let size = usize::try_from(size)
            .ok()
            .filter(|size| *size <= self.file.len())?;
        // How much of a large row stays here, from "Cell Payload Overflow Pages".
        let most = self.usable - 35;
        let here = if size <= most {
            size
        } else {
            let least = (self.usable - 12) * 32 / 255 - 23;
            let some = least + (size - least) % (self.usable - 4);
            if some <= most { some } else { least }
        };
        let mut content = page.get(at..at + here)?.to_vec();
        let mut more = if here < size {
            long(page, at + here)?
        } else {
            0
        };
        while content.len() < size {
            let page = self.page(more)?;
            more = long(page, 0)?;
            let part = page.get(4..)?;
            content.extend(&part[..part.len().min(size - content.len())]);
        }
        values(&content)
    }
}

fn values(content: &[u8]) -> Option<Vec<Value>> {
    let (head, mut at) = varint(content, 0)?;
    let mut place = usize::try_from(head).ok()?;
    let head = place;
    let mut values = Vec::new();
    while at < head {
        let (kind, after) = varint(content, at)?;
        at = after;
        let size = match kind {
            0 | 8 | 9 => 0,
            1..=4 => kind as usize,
            5 => 6,
            6 | 7 => 8,
            12.. => usize::try_from((kind - 12) / 2).ok()?,
            _ => return None,
        };
        let bytes = content.get(place..place.checked_add(size)?)?;
        place += size;
        values.push(match kind {
            0 => Value::Nothing,
            8 => Value::Number(0),
            9 => Value::Number(1),
            1..=6 => {
                let sign = if bytes[0] & 0x80 == 0 { 0 } else { -1 };
                Value::Number(
                    bytes
                        .iter()
                        .fold(sign, |number, byte| (number << 8) | i64::from(*byte)),
                )
            }
            // A number with a fraction. Nobody here asks for one.
            7 => Value::Nothing,
            _ => Value::Bytes(bytes.to_vec()),
        });
    }
    Some(values)
}

fn short(bytes: &[u8], at: usize) -> Option<usize> {
    let bytes = bytes.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_be_bytes(bytes.try_into().ok()?)))
}

fn long(bytes: &[u8], at: usize) -> Option<usize> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?) as usize)
}

/// A number that takes as many bytes as it needs, 9 at most.
fn varint(bytes: &[u8], at: usize) -> Option<(u64, usize)> {
    let mut number = 0u64;
    for index in 0..9 {
        let byte = *bytes.get(at + index)?;
        if index == 8 {
            return Some(((number << 8) | u64::from(byte), at + 9));
        }
        number = (number << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some((number, at + index + 1));
        }
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A database as SQLite writes it, with one table of rows with a number, a text, another number and a time. Each row is on a
    /// page of its own, so that there is a page that leads to them.
    pub(crate) fn database(table: &str, rows: &[(i64, &str, i64, i64)]) -> Vec<u8> {
        let small = |number: usize| {
            assert!(number < 1 << 14);
            [(number >> 7) as u8 | 0x80, number as u8 & 0x7f]
        };
        let record = |values: &[Value]| {
            let (mut head, mut body) = (Vec::new(), Vec::new());
            for value in values {
                match value {
                    Value::Nothing => head.extend(small(0)),
                    Value::Number(number) => {
                        head.extend(small(6));
                        body.extend(number.to_be_bytes());
                    }
                    Value::Bytes(bytes) => {
                        head.extend(small(13 + 2 * bytes.len()));
                        body.extend(bytes);
                    }
                }
            }
            let mut all = small(head.len() + 2).to_vec();
            all.extend(head);
            all.extend(body);
            all
        };
        let page = |start: usize, number: usize, record: Vec<u8>| {
            let mut page = vec![0; 1024];
            let mut cell = small(record.len()).to_vec();
            cell.extend(small(number));
            cell.extend(record);
            let at = 1024 - cell.len();
            page[at..].copy_from_slice(&cell);
            page[start] = 13;
            page[start + 4] = 1;
            page[start + 8..start + 10].copy_from_slice(&(at as u16).to_be_bytes());
            page
        };
        let text = |text: &str| Value::Bytes(text.into());
        let master = [
            text("table"),
            text(table),
            text(table),
            Value::Number(2),
            text("CREATE"),
        ];
        let mut file = page(100, 1, record(&master));
        file[..16].copy_from_slice(b"SQLite format 3\0");
        file[16..18].copy_from_slice(&1024u16.to_be_bytes());
        let mut leads = vec![0; 1024];
        leads[0] = 5;
        leads[4] = rows.len() as u8 - 1;
        for index in 0..rows.len() {
            let to = (index as u32 + 3).to_be_bytes();
            if index + 1 == rows.len() {
                leads[8..12].copy_from_slice(&to);
            } else {
                let at = 1000 - index * 8;
                leads[at..at + 4].copy_from_slice(&to);
                leads[12 + index * 2..14 + index * 2].copy_from_slice(&(at as u16).to_be_bytes());
            }
        }
        file.extend(leads);
        for (index, (a, name, b, c)) in rows.iter().enumerate() {
            let values = [
                Value::Number(*a),
                text(name),
                Value::Number(*b),
                Value::Number(*c),
            ];
            file.extend(page(0, index + 1, record(&values)));
        }
        file
    }

    #[test]
    fn rows_come_out_as_they_went_in() {
        let file = database(
            "registry_crate",
            &[
                (1, "a-1.0.0.crate", -5, 1_798_000_000),
                (1, "b-2.0.0.crate", 7, 8),
            ],
        );
        let mut all = rows(&file, "registry_crate").unwrap();
        all.sort_by_key(|row| row[1].text().unwrap().to_owned());
        assert_eq!(all.len(), 2);
        assert_eq!(all[0][1].text(), Some("a-1.0.0.crate"));
        assert_eq!(all[0][2].number(), Some(-5));
        assert_eq!(all[0][3].number(), Some(1_798_000_000));
        assert_eq!(rows(&file, "other"), None);
        assert_eq!(rows(b"SQLite format 3\0", "other"), None);
    }

    #[test]
    fn a_damaged_database_only_has_fewer_rows() {
        let file = database("t", &[(1, "a", 2, 3), (4, "b", 5, 6), (7, "c", 8, 9)]);
        for at in 0..file.len() {
            for byte in [0, 1, 5, 13, 0x7f, 0x80, 0xff] {
                let mut changed = file.clone();
                changed[at] = byte;
                let _ = rows(&changed, "t");
            }
        }
        for end in (0..file.len()).step_by(7) {
            let _ = rows(&file[..end], "t");
        }
    }
}
