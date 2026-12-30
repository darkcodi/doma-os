//! One immutable batch. The file contains (1) the individual headers and
//! messages, (2) delta-coded positions for each word, (3) sorted dictionary
//! pages and (4) a small directory at the end. Only the directory stays in
//! memory. A second spelling in reverse points at the same positions and
//! lets a typo at the start of a word use the untouched end for lookup.
use super::{Error, Header, Manifest, Result, SearchRecord, path, query, storage_error, unique};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufWriter, Write},
    os::unix::fs::FileExt,
    path::Path,
};

const MAX_READ: usize = 128 * 1024 * 1024;
const ROW_SHIFT: u32 = 36;

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Span(u64, u32);

#[derive(Serialize, Deserialize)]
pub(super) struct Row {
    pub uid: u32,
    pub number: u64,
    pub date: i64,
    header: Span,
    record: Span,
}

type Dictionary = Vec<(String, Span)>;

#[derive(Serialize, Deserialize)]
struct Directory {
    account: String,
    validity: u32,
    rows: Vec<Row>,
    pages: Dictionary,
}

pub(super) struct Pack {
    pub id: u64,
    pub bytes: u64,
    file: File,
    directory: Directory,
}

struct Writer {
    writer: BufWriter<File>,
    end: u64,
}

impl Writer {
    fn bytes(&mut self, bytes: &[u8]) -> Result<Span> {
        if bytes.len() > MAX_READ {
            return Err(Error::TooLarge);
        }
        let span = Span(self.end, bytes.len() as u32);
        self.writer.write_all(bytes).map_err(storage_error)?;
        self.end += bytes.len() as u64;
        Ok(span)
    }

    fn json(&mut self, value: &(impl Serialize + ?Sized)) -> Result<Span> {
        self.bytes(&serde_json::to_vec(value).map_err(storage_error)?)
    }
}

fn read(file: &File, span: Span) -> Result<Vec<u8>> {
    if span.1 as usize > MAX_READ {
        return Err(Error::Storage);
    }
    let mut bytes = vec![0; span.1 as usize];
    file.read_exact_at(&mut bytes, span.0)
        .map_err(storage_error)?;
    Ok(bytes)
}

fn json<T: DeserializeOwned>(file: &File, span: Span) -> Result<T> {
    serde_json::from_slice(&read(file, span)?).map_err(storage_error)
}

#[derive(Default)]
struct Positions {
    last: u64,
    bytes: Vec<u8>,
}

impl Positions {
    fn push(&mut self, at: u64) {
        let mut n = at - self.last;
        self.last = at;
        while n >= 128 {
            self.bytes.push(n as u8 | 128);
            n >>= 7;
        }
        self.bytes.push(n as u8);
    }
}

fn visit(bytes: &[u8], fields: u8, mut hit: impl FnMut(u64)) -> Result<()> {
    let (mut position, mut delta, mut shift) = (0u64, 0u64, 0);
    for &byte in bytes {
        if shift > 56 {
            return Err(Error::Storage);
        }
        delta |= u64::from(byte & 127) << shift;
        if byte & 128 != 0 {
            shift += 7;
        } else {
            position = position.checked_add(delta).ok_or(Error::Storage)?;
            let field = (position >> 32) & 15;
            if field < 8 && fields & (1 << field) != 0 {
                hit(position);
            }
            delta = 0;
            shift = 0;
        }
    }
    if shift != 0 {
        return Err(Error::Storage);
    }
    Ok(())
}

impl Pack {
    pub(super) fn rows(&self) -> &[Row] {
        &self.directory.rows
    }

    pub(super) fn create<'a>(
        dir: &Path,
        m: &Manifest,
        records: impl Iterator<Item = &'a SearchRecord>,
    ) -> Result<Self> {
        let id = unique()?;
        let temp = tempfile::NamedTempFile::new_in(dir).map_err(storage_error)?;
        let mut writer = Writer {
            writer: BufWriter::new(temp.as_file().try_clone().map_err(storage_error)?),
            end: 0,
        };
        let mut rows = Vec::new();
        let mut terms = HashMap::<String, Positions>::new();
        for (i, record) in records.enumerate() {
            let header = &record.message.header;
            rows.push(Row {
                uid: header.id.uid,
                number: record.number,
                date: header.date,
                header: writer.json(header)?,
                record: writer.json(record)?,
            });
            query::index(record, |word, field, pos| {
                let entry = if let Some(p) = terms.get_mut(word) {
                    p
                } else {
                    terms.entry(word.to_owned()).or_default()
                };
                entry.push((i as u64) << ROW_SHIFT | u64::from(field) << 32 | u64::from(pos));
            });
        }
        let mut dictionary = Vec::with_capacity(terms.len());
        for (word, positions) in terms {
            let location = writer.bytes(&positions.bytes)?;
            // A four-letter query can be one deletion away from three letters.
            if word.len() >= 3 && word.chars().all(char::is_alphabetic) {
                dictionary.push((
                    std::iter::once('\0').chain(word.chars().rev()).collect(),
                    location,
                ));
            }
            dictionary.push((word, location));
        }
        dictionary.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let mut pages = Vec::new();
        for chunk in dictionary.chunks(64) {
            pages.push((chunk[0].0.clone(), writer.json(chunk)?));
        }
        let directory = Directory {
            account: m.account.clone(),
            validity: m.validity,
            rows,
            pages,
        };
        let footer = writer.json(&directory)?;
        writer.bytes(&footer.1.to_le_bytes())?;
        writer.writer.flush().map_err(storage_error)?;
        temp.as_file().sync_all().map_err(storage_error)?;
        let file = temp
            .persist_noclobber(path(dir, id))
            .map_err(storage_error)?;
        Ok(Self {
            id,
            bytes: writer.end,
            file,
            directory,
        })
    }

    pub(super) fn open(dir: &Path, id: u64, m: &Manifest) -> Result<Self> {
        let file = File::open(path(dir, id)).map_err(storage_error)?;
        let bytes = file.metadata().map_err(storage_error)?.len();
        let end = bytes.checked_sub(4).ok_or(Error::Storage)?;
        let mut size = [0; 4];
        file.read_exact_at(&mut size, end).map_err(storage_error)?;
        let size = u32::from_le_bytes(size);
        let start = end.checked_sub(u64::from(size)).ok_or(Error::Storage)?;
        let directory: Directory = json(&file, Span(start, size))?;
        if directory.account != m.account || directory.validity != m.validity {
            return Err(Error::Storage);
        }
        Ok(Self {
            id,
            bytes,
            file,
            directory,
        })
    }

    fn validate(&self, header: &Header, row: &Row, m: &Manifest) -> Result<()> {
        let id = &header.id;
        if !id.all_mail
            || id.account != m.account
            || id.validity != m.validity
            || id.uid != row.uid
            || header.date != row.date
        {
            return Err(Error::Storage);
        }
        Ok(())
    }

    pub(super) fn header(&self, row: &Row, m: &Manifest) -> Result<Header> {
        let header = json(&self.file, row.header)?;
        self.validate(&header, row, m)?;
        Ok(header)
    }

    pub(super) fn record(&self, row: &Row, m: &Manifest) -> Result<SearchRecord> {
        let record: SearchRecord = json(&self.file, row.record)?;
        self.validate(&record.message.header, row, m)?;
        if record.number != row.number {
            return Err(Error::Storage);
        }
        Ok(record)
    }

    fn occurrences(
        &self,
        clause: &query::Clause,
        word: &str,
        current: &impl Fn() -> bool,
        mut hit: impl FnMut(u64),
    ) -> Result<()> {
        let fuzzy = !clause.exact && query::fuzzy(word);
        let mut prefixes = vec![word.to_string()];
        if fuzzy {
            // One edit, including a swap, cannot affect both ends.
            let n = if word.chars().count() >= 5 { 2 } else { 1 };
            prefixes[0] = word.chars().take(n).collect();
            prefixes.push(
                std::iter::once('\0')
                    .chain(word.chars().rev().take(n))
                    .collect(),
            );
        }
        let pages = &self.directory.pages;
        for prefix in prefixes {
            let first = pages
                .partition_point(|(k, _)| k <= &prefix)
                .saturating_sub(1);
            'pages: for (_, span) in &pages[first..] {
                if !current() {
                    return Err(Error::Cancelled);
                }
                let entries: Dictionary = json(&self.file, *span)?;
                for (key, source) in entries {
                    if key < prefix {
                        continue;
                    }
                    if !key.starts_with(&prefix) {
                        break 'pages;
                    }
                    let backwards = key.starts_with('\0');
                    let candidate = if backwards {
                        key[1..].chars().rev().collect::<String>()
                    } else {
                        key
                    };
                    if candidate == word
                        || (!clause.exact && candidate.starts_with(word))
                        || (fuzzy && query::near(word, &candidate))
                    {
                        visit(&read(&self.file, source)?, clause.fields, &mut hit)?;
                    }
                    if clause.exact {
                        break 'pages;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn matches(
        &self,
        clauses: &[query::Clause],
        current: &impl Fn() -> bool,
    ) -> Result<Vec<bool>> {
        let mut matches = vec![true; self.rows().len()];
        for clause in clauses {
            let mut found = vec![false; matches.len()];
            let mut mark = |pos: u64| {
                if let Some(v) = found.get_mut((pos >> ROW_SHIFT) as usize) {
                    *v = true;
                }
            };
            if clause.words.len() == 1 {
                self.occurrences(clause, &clause.words[0], current, mark)?;
            } else {
                let mut starts = Vec::new();
                self.occurrences(clause, &clause.words[0], current, |p| starts.push(p))?;
                for (i, word) in clause.words.iter().enumerate().skip(1) {
                    if starts.is_empty() {
                        break;
                    }
                    let mut rest = Vec::new();
                    self.occurrences(clause, word, current, |p| rest.push(p))?;
                    starts.retain(|p| rest.binary_search(&(p + i as u64)).is_ok());
                }
                for pos in starts {
                    mark(pos);
                }
            }
            for (keep, yes) in matches.iter_mut().zip(found) {
                *keep &= yes;
            }
            if !matches.iter().any(|v| *v) {
                break;
            }
        }
        Ok(matches)
    }
}
