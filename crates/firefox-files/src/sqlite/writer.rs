//! A small database as a whole new file: the rows of each table, its indexes, the list of all of them, and the map of the pages.

use super::pages::fits;
use super::record::{self, put_varint};
use super::{Cell, Form, Object, Tables};
use crate::Trouble;
use doma_firefox::limits;

/// The version of SQLite in Firefox 162, for whoever looks into the head of the file.
const SQLITE: u32 = 3_053_004;

/// What the map says about a page.
const ROOT: u8 = 1;
/// The first page with what doesn't fit into another one.
const MORE: u8 = 3;
const EVEN_MORE: u8 = 4;
const BELOW: u8 = 5;

/// One row, or one entry of an index.
struct Entry {
    /// `None` in an index.
    number: Option<i64>,
    bytes: Vec<u8>,
    /// The first page with the rest of it, or 0.
    more: u32,
}

/// A page, and what stands behind it in the page above: the highest number in it, or an entry of the index. The last one has none.
type Child = (u32, Option<Entry>);

struct Out {
    size: usize,
    has_map: bool,
    pages: Vec<Vec<u8>>,
    /// Its kind and the page that names it.
    map: Vec<(u8, u32)>,
}

impl Out {
    /// How many pages one page of the map is about.
    fn step(&self) -> usize {
        self.size / 5
    }

    fn is_map(&self, number: usize) -> bool {
        self.has_map && number >= 2 && (number - 2).is_multiple_of(self.step() + 1)
    }

    fn new_page(&mut self) -> u32 {
        loop {
            self.pages.push(vec![0; self.size]);
            self.map.push((0, 0));
            let number = self.pages.len();
            if !self.is_map(number) {
                return number as u32;
            }
        }
    }

    fn page(&mut self, number: u32) -> &mut [u8] {
        &mut self.pages[number as usize - 1]
    }

    fn set_map(&mut self, number: u32, kind: u8, above: u32) {
        self.map[number as usize - 1] = (kind, above);
    }

    /// An entry with as much of the row as belongs into its page. The rest goes into pages of its own.
    fn entry(&mut self, number: Option<i64>, row: &[u8]) -> Entry {
        let mut bytes = Vec::new();
        put_varint(row.len() as u64, &mut bytes);
        if let Some(number) = number {
            put_varint(number as u64, &mut bytes);
        }
        let (here, rest) = row.split_at(fits(row.len(), self.size, number.is_none()));
        bytes.extend_from_slice(here);
        let (mut more, mut last) = (0, 0);
        for part in rest.chunks(self.size - 4) {
            let page = self.new_page();
            self.page(page)[4..4 + part.len()].copy_from_slice(part);
            match last {
                0 => {
                    more = page;
                    self.set_map(page, MORE, 0);
                }
                _ => {
                    self.page(last)[..4].copy_from_slice(&page.to_be_bytes());
                    self.set_map(page, EVEN_MORE, last);
                }
            }
            last = page;
        }
        if more > 0 {
            bytes.extend_from_slice(&more.to_be_bytes());
        }
        // SQLite needs that much room to take it out again.
        bytes.resize(bytes.len().max(4), 0);
        Entry {
            number,
            bytes,
            more,
        }
    }

    /// Writes one page. `right` is the last page below it, or 0 if none are.
    fn fill(&mut self, number: u32, kind: u8, entries: &[Entry], right: u32) {
        let start = if number == 1 { 100 } else { 0 };
        let mut end = self.size;
        let mut at = start + if right > 0 { 12 } else { 8 };
        let page = self.page(number);
        page[start] = kind;
        page[start + 3..start + 5].copy_from_slice(&(entries.len() as u16).to_be_bytes());
        if right > 0 {
            page[start + 8..start + 12].copy_from_slice(&right.to_be_bytes());
        }
        for entry in entries {
            end -= entry.bytes.len();
            page[end..end + entry.bytes.len()].copy_from_slice(&entry.bytes);
            page[at..at + 2].copy_from_slice(&(end as u16).to_be_bytes());
            at += 2;
        }
        page[start + 5..start + 7].copy_from_slice(&(end as u16).to_be_bytes());
        for entry in entries.iter().filter(|entry| entry.more > 0) {
            self.set_map(entry.more, MORE, number);
        }
    }

    /// A whole tree, from the lowest pages up. The entries are in their order.
    fn tree(&mut self, root: u32, entries: Vec<Entry>, is_index: bool) -> Result<(), Trouble> {
        let leaf = if is_index { 0x0a } else { 0x0d };
        let lengths: Vec<usize> = entries.iter().map(|entry| entry.bytes.len() + 2).collect();
        let head = if root == 1 { 108 } else { 8 };
        if lengths.iter().sum::<usize>() + head <= self.size {
            self.fill(root, leaf, &entries, 0);
            return Ok(());
        }
        if root == 1 {
            return Err(Trouble::UnknownForm);
        }
        let mut children: Vec<Child> = Vec::new();
        let mut entries = entries.into_iter();
        let mut from = 0;
        while from < lengths.len() {
            let mut to = from + as_many(&lengths[from..], self.size - 8);
            // One entry goes up, and one has to be left for the last page.
            if is_index && to + 1 == lengths.len() {
                to -= 1;
            }
            let here: Vec<Entry> = entries.by_ref().take(to - from).collect();
            let page = self.new_page();
            self.fill(page, leaf, &here, 0);
            from = to;
            let divider = match (to == lengths.len(), is_index) {
                (true, _) => None,
                (false, true) => {
                    from += 1;
                    entries.next()
                }
                (false, false) => here.last().map(|last| Entry {
                    number: last.number,
                    bytes: Vec::new(),
                    more: 0,
                }),
            };
            children.push((page, divider));
        }
        self.above(root, children, is_index);
        Ok(())
    }

    /// The pages above others, floor by floor, until the rest fits into the root.
    fn above(&mut self, root: u32, mut children: Vec<Child>, is_index: bool) {
        loop {
            let long = |divider: &Entry| match divider.number {
                Some(number) => {
                    let mut bytes = Vec::new();
                    put_varint(number as u64, &mut bytes);
                    bytes.len()
                }
                None => divider.bytes.len(),
            };
            let long = |(_, divider): &Child| divider.as_ref().map_or(0, |one| long(one) + 6);
            let lengths: Vec<usize> = children.iter().map(long).collect();
            if lengths.iter().sum::<usize>() + 12 <= self.size {
                self.node(root, children, is_index);
                return;
            }
            let mut below = children.into_iter();
            children = Vec::new();
            let mut from = 0;
            while from < lengths.len() {
                // What stands behind the last child of a page goes up, so there is always room for one child more.
                let mut to = from + as_many(&lengths[from..], self.size - 12);
                to = (to + 1).min(lengths.len());
                // A page has at least two of them.
                if to + 1 == lengths.len() {
                    to -= 1;
                }
                let here = below.by_ref().take(to - from).collect();
                let page = self.new_page();
                let up = self.node(page, here, is_index);
                children.push((page, up));
                from = to;
            }
        }
    }

    /// One page above others. What stands behind its last child comes back.
    fn node(&mut self, number: u32, mut children: Vec<Child>, is_index: bool) -> Option<Entry> {
        for (child, _) in &children {
            self.set_map(*child, BELOW, number);
        }
        let (right, up) = children.pop()?;
        let entries: Vec<Entry> = children
            .into_iter()
            .filter_map(|(child, divider)| {
                let mut divider = divider?;
                let mut bytes = child.to_be_bytes().to_vec();
                match divider.number {
                    Some(number) => put_varint(number as u64, &mut bytes),
                    None => bytes.append(&mut divider.bytes),
                }
                Some(Entry { bytes, ..divider })
            })
            .collect();
        let kind = if is_index { 0x02 } else { 0x05 };
        self.fill(number, kind, &entries, right);
        up
    }
}

/// How many of these fit into so much room.
fn as_many(lengths: &[usize], room: usize) -> usize {
    let mut used = 0;
    let fit = lengths.iter().take_while(|long| {
        used += **long;
        used <= room
    });
    fit.count()
}

/// The entries of a table or an index, in their order.
fn entries(out: &mut Out, tables: &Tables, object: &Object) -> Result<Vec<Entry>, Trouble> {
    let rows = tables.table(object.table);
    let is_index = object.kind == "index";
    if !is_index {
        if !rows.is_sorted_by(|(one, _), (other, _)| one < other) {
            return Err(Trouble::NotTheSame);
        }
        let entry = |(number, row): &(i64, Vec<Cell>)| {
            let row = record::write(row);
            out.entry(Some(*number), &row)
        };
        return Ok(rows.iter().map(entry).collect());
    }
    let mut keys = Vec::new();
    for (number, row) in rows {
        let fields = object.fields.iter().map(|field| row.get(*field).cloned());
        let key: Option<Vec<Cell>> = fields.chain([Some(Cell::Number(*number))]).collect();
        keys.push(key.ok_or(Trouble::NotTheSame)?);
    }
    keys.sort_by(|one, other| record::order(one, other));
    // One that SQLite has made by itself is there so that nothing comes twice.
    let is_twice = |pair: &[Vec<Cell>]| {
        let fields = ..object.fields.len();
        record::order(&pair[0][fields], &pair[1][fields]).is_eq()
    };
    if object.made_by.is_none() && keys.windows(2).any(is_twice) {
        return Err(Trouble::Damaged);
    }
    let keys = keys.iter().map(|key| out.entry(None, &record::write(key)));
    Ok(keys.collect())
}

/// `size` is that of a page.
pub(super) fn write(tables: &Tables, form: &Form, size: u16) -> Result<Vec<u8>, Trouble> {
    let mut out = Out {
        size: size.into(),
        has_map: form.has_map,
        pages: Vec::new(),
        map: Vec::new(),
    };
    let list = out.new_page();
    // All roots come first, because SQLite looks for them there if there is a map.
    let roots: Vec<u32> = form.objects.iter().map(|_| out.new_page()).collect();
    for (object, root) in form.objects.iter().zip(&roots) {
        out.set_map(*root, ROOT, 0);
        let entries = entries(&mut out, tables, object)?;
        out.tree(*root, entries, object.kind == "index")?;
    }
    let mut objects = Vec::new();
    for ((object, root), number) in form.objects.iter().zip(&roots).zip(1..) {
        let text = |text: &str| Cell::Text(text.into());
        let row = record::write(&[
            text(object.kind),
            text(object.name),
            text(object.table),
            Cell::Number((*root).into()),
            object.made_by.map_or(Cell::Null, text),
        ]);
        objects.push(out.entry(Some(number), &row));
    }
    out.tree(list, objects, false)?;
    let count = out.pages.len();
    if count * out.size > limits::SMALL_DATABASE {
        return Err(Trouble::TooLarge);
    }
    let maps: Vec<usize> = (1..=count).filter(|number| out.is_map(*number)).collect();
    for map in maps {
        let about = (map + 1..=count).take(out.step());
        let about = about.flat_map(|number| {
            let (kind, above) = out.map[number - 1];
            let [a, b, c, d] = above.to_be_bytes();
            [kind, a, b, c, d]
        });
        let about: Vec<u8> = about.collect();
        out.pages[map - 1][..about.len()].copy_from_slice(&about);
    }
    let counter = tables.counter.wrapping_add(1);
    let head = out.page(list);
    head[..16].copy_from_slice(b"SQLite format 3\0");
    head[16..18].copy_from_slice(&size.to_be_bytes());
    let mode = if form.has_log { 2 } else { 1 };
    head[18..24].copy_from_slice(&[mode, mode, 0, 64, 32, 32]);
    // The highest root, and that nobody moves pages unless Firefox says so.
    let (highest, moves) = match form.has_map {
        true => (roots.last().copied().unwrap_or_default(), 1),
        false => (0, 0),
    };
    let numbers = [
        (24, counter),
        (28, count as u32),
        (40, form.cookie),
        (44, 4),
        (52, highest),
        (56, 1),
        (60, form.user_version),
        (64, moves),
        (92, counter),
        (96, SQLITE),
    ];
    for (at, number) in numbers {
        head[at..at + 4].copy_from_slice(&number.to_be_bytes());
    }
    Ok(out.pages.concat())
}
