//! The pages of a database, with what its `-wal` says about them, and the trees of tables in them.
//!
//! **Each number in here can be a lie.** So nothing is taken before it was looked at, a page that comes twice in one tree is damage, and there is a
//! limit for how much is put together at all.

use super::Cell;
use super::record::{self, Odd, big, four, varint};
use crate::Trouble;
use rustix::io::pread;
use std::cell::{Cell as Count, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::rc::Rc;

/// So many rows of a table. Somebody with 23,000 bookmarks and ten tags for each has half of it.
const ROWS: usize = 500_000;
/// So many bytes of rows, all together. The rows of a small database are as large as its file at most.
const BYTES: usize = 128 << 20;
/// So many bytes of pages stay in memory, or a large history would be there whole after a while.
const KEPT: usize = 32 << 20;
/// A tree with more floors has more rows than there are numbers.
const FLOORS: usize = 24;

/// Where the pages are that the `-wal` doesn't have.
#[derive(Debug, Clone, Copy)]
pub(super) enum Main<'a> {
    /// All of the file, in memory.
    Here(&'a [u8]),
    Open(&'a File),
}

impl Main<'_> {
    /// Fills all of `into`, or it is damaged.
    fn read(self, at: u64, into: &mut [u8]) -> Result<(), Trouble> {
        match self {
            Main::Here(bytes) => {
                let from = usize::try_from(at).map_err(|_| Trouble::Damaged)?;
                let end = from.checked_add(into.len()).ok_or(Trouble::Damaged)?;
                into.copy_from_slice(bytes.get(from..end).ok_or(Trouble::Damaged)?);
                Ok(())
            }
            Main::Open(file) => match read_at(file, at, into)? {
                all if all == into.len() => Ok(()),
                _ => Err(Trouble::Damaged),
            },
        }
    }

    fn length(self) -> Result<u64, Trouble> {
        Ok(match self {
            Main::Here(bytes) => bytes.len() as u64,
            Main::Open(file) => {
                let state = rustix::fs::fstat(file).map_err(|_| Trouble::Damaged)?;
                u64::try_from(state.st_size).map_err(|_| Trouble::Damaged)?
            }
        })
    }
}

/// As much as there is, without moving the place at which somebody else reads the same file.
pub(super) fn read_at(file: &File, mut at: u64, mut into: &mut [u8]) -> Result<usize, Trouble> {
    let wanted = into.len();
    while !into.is_empty() {
        let read = rustix::io::retry_on_intr(|| pread(file, &mut *into, at));
        match read.map_err(|_| Trouble::Damaged)? {
            0 => break,
            long => {
                into = &mut into[long..];
                at += long as u64;
            }
        }
    }
    Ok(wanted - into.len())
}

#[derive(Debug)]
pub(super) struct Pages<'a> {
    main: Main<'a>,
    size: usize,
    /// How many there are.
    count: u32,
    log: &'a [u8],
    /// Where in the log the newest one of a page begins.
    newer: HashMap<u32, usize>,
    kept: RefCell<HashMap<u32, Rc<[u8]>>>,
    bytes: Count<usize>,
}

/// The entries of one page of a table.
struct Entries<'p> {
    page: &'p [u8],
    /// Whether rows are in it. Otherwise there are more pages below it.
    is_leaf: bool,
    /// Where the list begins that says where each entry is.
    list: usize,
    count: usize,
}

impl<'p> Entries<'p> {
    /// `root`: the first page of the table.
    fn of(number: u32, page: &'p [u8], root: u32) -> Result<Entries<'p>, Trouble> {
        let start = if number == 1 { 100 } else { 0 };
        let is_leaf = match page[start] {
            0x0d => true,
            0x05 => false,
            _ => return Err(Trouble::Damaged),
        };
        let entries = Entries {
            page,
            is_leaf,
            list: start + if is_leaf { 8 } else { 12 },
            count: big(&page[start + 3..start + 5]) as usize,
        };
        // Only a table without rows has a page without entries, its first one, and page 1 can be above another one without any, because it has less
        // room. Everywhere else, rows are missing, and nobody has deleted them.
        let has_entries = entries.count > 0 || number == root && (is_leaf || number == 1);
        let fits = entries.list + 2 * entries.count <= page.len();
        (has_entries && fits)
            .then_some(entries)
            .ok_or(Trouble::Damaged)
    }

    fn entry(&self, at: usize) -> Result<&'p [u8], Trouble> {
        let place = self.list + 2 * at;
        let place = big(&self.page[place..place + 2]) as usize;
        self.page.get(place..).ok_or(Trouble::Damaged)
    }

    /// The number of a row, how long the row is, and where it begins. For a page above others, the highest number in the page below.
    fn row(&self, at: usize) -> Result<(i64, usize, &'p [u8]), Trouble> {
        let entry = self.entry(at)?;
        if !self.is_leaf {
            let (number, _) = varint(entry.get(4..).ok_or(Trouble::Damaged)?)?;
            return Ok((number as i64, 0, entry));
        }
        let (long, first) = varint(entry)?;
        let (number, second) = varint(&entry[first..])?;
        let long = usize::try_from(long).map_err(|_| Trouble::Damaged)?;
        Ok((number as i64, long, &entry[first + second..]))
    }

    /// The page below an entry. Behind the last entry there is one more.
    fn below(&self, at: usize) -> Result<u32, Trouble> {
        match at < self.count {
            true => four(self.entry(at)?, 0),
            false => four(self.page, self.list - 4),
        }
    }
}

impl<'a> Pages<'a> {
    pub(super) fn of(main: Main<'a>, log: &'a [u8]) -> Result<Pages<'a>, Trouble> {
        let mut head = [0; 100];
        main.read(0, &mut head)?;
        if head[..16] != *b"SQLite format 3\0" {
            return Err(Trouble::Damaged);
        }
        let size = match big(&head[16..18]) as usize {
            1 => 65536,
            size if size.is_power_of_two() && size >= 512 => size,
            _ => return Err(Trouble::Damaged),
        };
        // Room at the end of each page, for others who encrypt.
        if head[20] != 0 {
            return Err(Trouble::UnknownForm);
        }
        // Another process can be making the file longer.
        let count = main.length()? / size as u64;
        let mut pages = Pages {
            main,
            size,
            count: u32::try_from(count).map_err(|_| Trouble::TooLarge)?,
            log,
            newer: HashMap::new(),
            kept: RefCell::default(),
            bytes: Count::new(0),
        };
        pages.take_log()?;
        // UTF-8.
        match pages.head(56)? {
            1 => Ok(pages),
            _ => Err(Trouble::UnknownForm),
        }
    }

    /// Finds the pages that are in the log: whole changes in their order, up to the first one that isn't finished. A log that begins otherwise than
    /// it should counts for nothing, as for SQLite.
    fn take_log(&mut self) -> Result<(), Trouble> {
        let log = self.log;
        let Some((head, frames)) = log.split_at_checked(32) else {
            return Ok(());
        };
        let magic = big(&head[..4]);
        if magic | 1 != 0x377f_0683 {
            return Ok(());
        }
        let word = |bytes: &[u8]| {
            let word = big(bytes) as u32;
            if magic & 1 == 1 {
                word
            } else {
                word.swap_bytes()
            }
        };
        let sum = |mut sum: (u32, u32), bytes: &[u8]| {
            for pair in bytes.as_chunks::<8>().0 {
                sum.0 = sum.0.wrapping_add(word(&pair[..4])).wrapping_add(sum.1);
                sum.1 = sum.1.wrapping_add(word(&pair[4..])).wrapping_add(sum.0);
            }
            sum
        };
        let says = |bytes: &[u8]| (big(&bytes[..4]) as u32, big(&bytes[4..8]) as u32);
        let mut state = sum((0, 0), &head[..24]);
        if state != says(&head[24..32]) {
            return Ok(());
        }
        if big(&head[4..8]) != 3_007_000 || big(&head[8..12]) != self.size as u64 {
            return Err(Trouble::UnknownForm);
        }
        let mut open = Vec::new();
        for (at, frame) in frames.chunks_exact(24 + self.size).enumerate() {
            let (about, page) = frame.split_at(24);
            let number = big(&about[..4]) as u32;
            // From before the log was begun anew.
            if number == 0 || about[8..16] != head[16..24] {
                break;
            }
            state = sum(sum(state, &about[..8]), page);
            if state != says(&about[16..24]) {
                break;
            }
            open.push((number, 32 + at * (24 + self.size) + 24));
            // The last page of a change says how many pages there are from then on.
            let count = big(&about[4..8]) as u32;
            if count != 0 {
                self.count = count;
                self.newer.extend(open.drain(..));
            }
        }
        Ok(())
    }

    /// Four bytes in the head of the file.
    pub(super) fn head(&self, at: usize) -> Result<u32, Trouble> {
        four(&self.page(1)?, at)
    }

    /// Whether the head says that changes go into a `-wal` first.
    pub(super) fn has_log(&self) -> Result<bool, Trouble> {
        match self.page(1)?[18..20] {
            [1, 1] => Ok(false),
            [2, 2] => Ok(true),
            _ => Err(Trouble::UnknownForm),
        }
    }

    fn page(&self, number: u32) -> Result<Rc<[u8]>, Trouble> {
        if number == 0 || number > self.count {
            return Err(Trouble::Damaged);
        }
        if let Some(page) = self.kept.borrow().get(&number) {
            return Ok(page.clone());
        }
        let page: Rc<[u8]> = match self.newer.get(&number) {
            Some(from) => self.log[*from..from + self.size].into(),
            None => {
                let mut page = vec![0; self.size];
                let at = u64::from(number - 1) * self.size as u64;
                self.main.read(at, &mut page)?;
                page.into()
            }
        };
        let mut kept = self.kept.borrow_mut();
        if kept.len() * self.size >= KEPT {
            kept.clear();
        }
        kept.insert(number, page.clone());
        Ok(page)
    }

    /// A row that begins with these bytes. What doesn't fit into its page is in others, each of which names the next.
    fn whole(&self, start: &[u8], long: usize) -> Result<Vec<u8>, Trouble> {
        let bytes = self.bytes.get().saturating_add(long);
        if bytes > BYTES {
            return Err(Trouble::TooLarge);
        }
        self.bytes.set(bytes);
        let here = fits(long, self.size, false);
        let mut row = start.get(..here).ok_or(Trouble::Damaged)?.to_vec();
        let mut next = match here < long {
            true => four(start, here)?,
            false => 0,
        };
        while row.len() < long {
            let page = self.page(next)?;
            let more = (long - row.len()).min(self.size - 4);
            row.extend_from_slice(&page[4..4 + more]);
            next = four(&page, 0)?;
        }
        Ok(row)
    }

    /// All rows of a table, in the order of their numbers. `take` gets each of them.
    pub(super) fn rows(
        &self,
        root: u32,
        mut take: impl FnMut(i64, &[u8]) -> Result<(), Trouble>,
    ) -> Result<(), Trouble> {
        let mut waiting = vec![root];
        let mut seen = HashSet::new();
        let mut count = 0;
        let mut last = None;
        while let Some(number) = waiting.pop() {
            if !seen.insert(number) {
                return Err(Trouble::Damaged);
            }
            let page = self.page(number)?;
            let entries = Entries::of(number, &page, root)?;
            if !entries.is_leaf {
                // The first one has to come out first.
                for at in (0..=entries.count).rev() {
                    waiting.push(entries.below(at)?);
                }
                if waiting.len() > self.count as usize {
                    return Err(Trouble::Damaged);
                }
                continue;
            }
            count += entries.count;
            if count > ROWS {
                return Err(Trouble::TooLarge);
            }
            for at in 0..entries.count {
                let (number, long, start) = entries.row(at)?;
                if last.is_some_and(|last| last >= number) {
                    return Err(Trouble::Damaged);
                }
                last = Some(number);
                take(number, &self.whole(start, long)?)?;
            }
        }
        Ok(())
    }

    /// One row by its number, if there is one.
    pub(super) fn row(&self, root: u32, wanted: i64) -> Result<Option<Vec<u8>>, Trouble> {
        let mut number = root;
        for _ in 0..FLOORS {
            let page = self.page(number)?;
            let entries = Entries::of(number, &page, root)?;
            // The first one that is at least as high.
            let (mut low, mut high) = (0, entries.count);
            while low < high {
                let middle = (low + high) / 2;
                match entries.row(middle)?.0 < wanted {
                    true => low = middle + 1,
                    false => high = middle,
                }
            }
            if !entries.is_leaf {
                number = entries.below(low)?;
                continue;
            }
            if low == entries.count {
                return Ok(None);
            }
            let (found, long, start) = entries.row(low)?;
            return match found == wanted {
                true => self.whole(start, long).map(Some),
                false => Ok(None),
            };
        }
        Err(Trouble::Damaged)
    }

    /// The list of everything in the database: kind, name, table, first page, and the text that made it.
    pub(super) fn objects(&self) -> Result<Vec<Vec<Cell>>, Trouble> {
        let mut objects = Vec::new();
        self.rows(1, |_, row| {
            let (object, count) = record::read(row, &[0, 1, 2, 3, 4], Odd::Refused)?;
            objects.push(object);
            (count == 5).then_some(()).ok_or(Trouble::Damaged)
        })?;
        Ok(objects)
    }
}

/// How many bytes of a row, or of an entry of an index, are in the page itself.
pub(super) fn fits(long: usize, size: usize, is_index: bool) -> usize {
    let most = match is_index {
        true => (size - 12) * 64 / 255 - 23,
        false => size - 35,
    };
    if long <= most {
        return long;
    }
    let least = (size - 12) * 32 / 255 - 23;
    let here = least + (long - least) % (size - 4);
    if here <= most { here } else { least }
}
