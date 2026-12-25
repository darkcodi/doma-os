//! The file. All numbers are little-endian.
//!
//! ```text
//! header        magic, version of the format, number of apps, time and commit of nixpkgs, sizes
//! records       one of 12 bytes for each app, the best known first, and one more that marks the end
//! names         the places of all apps in the order of their names, to find one by its name
//! found         what a search looks at: name, title, other words, summary. One app after the other
//! more          the rest
//! ```
//!
//! Texts are UTF-8 and separated by a zero byte. Nothing in the file is trusted: a damaged one gives wrong or empty texts,
//! and never ends the program.

use std::ops::Range;
use std::path::Path;

const MAGIC: &[u8; 8] = b"doma-cat";
/// Changes with every change of the format. Another one is refused.
const VERSION: u32 = 1;
const HEADER: usize = 128;
const RECORD: usize = 12;
pub(super) const FOUND: usize = 4;
pub(super) const MORE: usize = 7;
const RENOWNS: usize = 5;

/// How well known an app is. Between two that fit equally well, the better known one comes first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Renown {
    /// One of a few hundred that most people have heard of.
    WellKnown,
    /// It describes itself for people who look for an app, with a title and an icon.
    App,
    /// Any other program.
    Program,
    /// Something that others are made of.
    Library,
    /// A package for one language or one other program, such as `python313Packages.numpy`.
    #[default]
    Part,
}

impl Renown {
    #[cfg(feature = "make")]
    pub(super) const ALL: [Renown; RENOWNS] = [
        Renown::WellKnown,
        Renown::App,
        Renown::Program,
        Renown::Library,
        Renown::Part,
    ];
}

/// Yes-or-no facts about an app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Flags(pub u32);

impl Flags {
    pub const UNFREE: Flags = Flags(1);
    pub const BROKEN: Flags = Flags(1 << 1);
    pub const INSECURE: Flags = Flags(1 << 2);
    pub const WINDOW: Flags = Flags(1 << 3);
    pub const NO_WINDOW: Flags = Flags(1 << 4);
    /// It can't run on a computer with an Intel or AMD processor.
    pub const NOT_X86: Flags = Flags(1 << 5);
    /// It can't run on a computer with an ARM processor.
    pub const NOT_ARM: Flags = Flags(1 << 6);

    pub fn has(self, flag: Flags) -> bool {
        self.0 & flag.0 != 0
    }

    #[cfg(feature = "make")]
    pub fn set(&mut self, flag: Flags, on: bool) {
        if on {
            self.0 |= flag.0;
        }
    }

    /// Whether it makes sense to offer the app on this computer.
    pub fn runs_here(self) -> bool {
        let elsewhere = match std::env::consts::ARCH {
            "aarch64" => Flags::NOT_ARM,
            _ => Flags::NOT_X86,
        };
        !self.has(elsewhere) && !self.has(Flags::BROKEN)
    }
}

/// The file's content, mapped or held.
pub(super) enum Bytes {
    Mapped(memmap2::Mmap),
    Held(Vec<u8>),
}

impl Bytes {
    pub fn map(path: &Path) -> std::io::Result<Bytes> {
        let file = std::fs::File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "this isn't a file",
            ));
        }
        // SAFETY: the map would break if someone changed the file in place. Nobody does: the one of a Doma build is in the
        // read-only store, and the one in the cache is only ever replaced as a whole, which leaves this one as it is.
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Ok(Bytes::Mapped(map))
    }
}

impl std::ops::Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Mapped(map) => map,
            Bytes::Held(bytes) => bytes,
        }
    }
}

/// Where everything is in the file.
#[derive(Debug, Clone)]
pub(super) struct Layout {
    pub count: u32,
    pub time: i64,
    /// Up to where the places of each renown go.
    ends: [u32; RENOWNS],
    names: usize,
    pub found: Range<usize>,
    more: Range<usize>,
}

/// One app, as it is in the file.
pub(super) struct Record<'a> {
    /// Name, title, other words, summary. The title is empty if it follows from the name.
    pub found: [&'a str; FOUND],
    /// Version, homepage, maker, icon, picture, program, about.
    pub more: [&'a str; MORE],
    pub flags: Flags,
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn fields<const N: usize>(bytes: &[u8]) -> [&str; N] {
    let mut fields = [""; N];
    let mut parts = bytes.split(|byte| *byte == 0);
    for field in &mut fields {
        *field = parts
            .next()
            .and_then(|part| std::str::from_utf8(part).ok())
            .unwrap_or("");
    }
    fields
}

impl Layout {
    pub fn of(bytes: &[u8]) -> Result<Layout, &'static str> {
        let damaged = "is damaged";
        if bytes.len() < HEADER || &bytes[..8] != MAGIC {
            return Err("isn't a list of apps");
        }
        let word = |at: usize| number(bytes, at).ok_or(damaged);
        if word(8)? != VERSION {
            return Err("is from another version of Doma");
        }
        let count = word(12)?;
        let time = bytes[16..24].try_into().map(i64::from_le_bytes);
        let (found, more) = (word(24)? as usize, word(28)? as usize);
        let mut ends = [0; RENOWNS];
        let mut before = 0;
        for (i, end) in ends.iter_mut().enumerate() {
            *end = word(32 + 4 * i)?;
            if *end < before || *end > count {
                return Err(damaged);
            }
            before = *end;
        }
        let names = HEADER + (count as usize + 1) * RECORD;
        let texts = names + count as usize * 4;
        let layout = Layout {
            count,
            time: time.map_err(|_| damaged)?,
            ends,
            names,
            found: texts..texts + found,
            more: texts + found..texts + found + more,
        };
        // A download that broke off, or a disk that was full.
        match before == count && layout.more.end == bytes.len() {
            true => Ok(layout),
            false => Err(damaged),
        }
    }

    pub fn revision<'a>(&self, bytes: &'a [u8]) -> &'a str {
        bytes
            .get(56..96)
            .map(|text| text.trim_ascii())
            .and_then(|text| std::str::from_utf8(text).ok())
            .unwrap_or("")
    }

    pub fn end_of(&self, renown: Renown) -> u32 {
        self.ends[renown as usize]
    }

    pub fn renown(&self, place: u32) -> Renown {
        match place {
            place if place < self.end_of(Renown::WellKnown) => Renown::WellKnown,
            place if place < self.end_of(Renown::App) => Renown::App,
            place if place < self.end_of(Renown::Program) => Renown::Program,
            place if place < self.end_of(Renown::Library) => Renown::Library,
            _ => Renown::Part,
        }
    }

    /// Where the searched texts of an app begin, counted from the beginning of all of them.
    pub fn start(&self, bytes: &[u8], place: u32) -> usize {
        number(bytes, HEADER + place as usize * RECORD).map_or(usize::MAX, |at| at as usize)
    }

    pub fn flags(&self, bytes: &[u8], place: u32) -> Flags {
        Flags(number(bytes, HEADER + place as usize * RECORD + 8).unwrap_or(0))
    }

    fn part<'a>(
        &self,
        bytes: &'a [u8],
        place: u32,
        column: usize,
        of: &Range<usize>,
    ) -> Option<&'a [u8]> {
        if place >= self.count {
            return None;
        }
        let at = |place: usize| number(bytes, HEADER + place * RECORD + column).map(|n| n as usize);
        let (start, end) = (at(place as usize)?, at(place as usize + 1)?);
        let texts = bytes.get(of.clone())?;
        Some(texts.get(start..end).unwrap_or(&[]))
    }

    /// The searched texts of an app, as they are in the file.
    pub fn found_at<'a>(&self, bytes: &'a [u8], place: u32) -> &'a [u8] {
        self.part(bytes, place, 0, &self.found).unwrap_or(&[])
    }

    pub fn record<'a>(&self, bytes: &'a [u8], place: u32) -> Option<Record<'a>> {
        Some(Record {
            found: fields(self.part(bytes, place, 0, &self.found)?),
            more: fields(self.part(bytes, place, 4, &self.more)?),
            flags: self.flags(bytes, place),
        })
    }

    fn name<'a>(&self, bytes: &'a [u8], place: u32) -> &'a [u8] {
        let texts = self.found_at(bytes, place);
        let end = memchr::memchr(0, texts).unwrap_or(texts.len());
        &texts[..end]
    }

    pub fn place(&self, bytes: &[u8], name: &str) -> Option<u32> {
        let (mut low, mut high) = (0, self.count as usize);
        while low < high {
            let middle = (low + high) / 2;
            let place = number(bytes, self.names + middle * 4)?;
            match self.name(bytes, place).cmp(name.as_bytes()) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Some(place),
            }
        }
        None
    }
}

/// An app on its way into a file.
#[cfg(feature = "make")]
#[derive(Debug, Clone, Default)]
pub(super) struct Entry {
    pub found: [String; FOUND],
    pub more: [String; MORE],
    pub flags: Flags,
    pub renown: Renown,
    /// Its place among those with the same renown. Those with the same rank go by their names.
    pub rank: u32,
}

/// A file that is being put together. All texts are in two long strings from the start: a hundred thousand small ones would
/// take several times the memory, and a service that did this once would keep much of it.
#[cfg(feature = "make")]
#[derive(Debug, Default)]
pub(super) struct Draft {
    entries: Vec<Drafted>,
    found: Vec<u8>,
    more: Vec<u8>,
}

#[cfg(feature = "make")]
#[derive(Debug)]
struct Drafted {
    found: Range<usize>,
    more: Range<usize>,
    flags: Flags,
    renown: Renown,
    rank: u32,
}

#[cfg(feature = "make")]
impl Draft {
    pub fn add(&mut self, entry: &Entry) {
        let texts = |texts: &[String], to: &mut Vec<u8>| {
            let start = to.len();
            for text in texts {
                to.extend(text.bytes().filter(|byte| *byte != 0));
                to.push(0);
            }
            // Empty texts at the end go without saying.
            while to[start..].ends_with(&[0, 0]) {
                to.pop();
            }
            start..to.len()
        };
        self.entries.push(Drafted {
            found: texts(&entry.found, &mut self.found),
            more: texts(&entry.more, &mut self.more),
            flags: entry.flags,
            renown: entry.renown,
            rank: entry.rank,
        });
    }

    fn name(&self, entry: &Drafted) -> &[u8] {
        let texts = &self.found[entry.found.clone()];
        texts.split(|byte| *byte == 0).next().unwrap_or(texts)
    }

    /// The file. Of two entries with the same name, the first one counts.
    pub fn finish(self, revision: &str, time: i64) -> Result<Vec<u8>, String> {
        let short = |length: usize| {
            u32::try_from(length)
                .map_err(|_| "The list of apps got too long for one file.".to_owned())
        };
        // By name first. The sort keeps the order of those that are called the same.
        let mut by_name: Vec<&Drafted> = self.entries.iter().collect();
        by_name.sort_by_key(|entry| self.name(entry));
        by_name.dedup_by(|later, first| self.name(later) == self.name(first));
        let count = short(by_name.len())?;
        let mut order: Vec<u32> = (0..count).collect();
        order.sort_by_key(|at| {
            let entry = by_name[*at as usize];
            (entry.renown, entry.rank, *at)
        });
        let entries = || order.iter().map(|at| by_name[*at as usize]);
        let mut names = vec![0; order.len()];
        for (place, at) in order.iter().enumerate() {
            names[*at as usize] = place as u32;
        }

        let texts = (self.found.len(), self.more.len());
        let records = (order.len() + 1) * RECORD;
        let mut file = Vec::with_capacity(HEADER + records + names.len() * 4 + texts.0 + texts.1);
        let sizes = |size: fn(&Drafted) -> usize| short(entries().map(size).sum());
        file.extend(MAGIC);
        file.extend(VERSION.to_le_bytes());
        file.extend(count.to_le_bytes());
        file.extend(time.to_le_bytes());
        file.extend(sizes(|entry| entry.found.len())?.to_le_bytes());
        file.extend(sizes(|entry| entry.more.len())?.to_le_bytes());
        for renown in Renown::ALL {
            let end = order.partition_point(|at| by_name[*at as usize].renown <= renown);
            file.extend(short(end)?.to_le_bytes());
        }
        file.resize(56, 0);
        file.extend(revision.bytes().filter(u8::is_ascii_hexdigit).take(40));
        file.resize(96, b' ');
        file.resize(HEADER, 0);
        let (mut found, mut more) = (0u32, 0u32);
        for entry in entries() {
            file.extend(found.to_le_bytes());
            file.extend(more.to_le_bytes());
            file.extend(entry.flags.0.to_le_bytes());
            // Their sums fit, as the sizes above have shown.
            found += entry.found.len() as u32;
            more += entry.more.len() as u32;
        }
        file.extend(found.to_le_bytes());
        file.extend(more.to_le_bytes());
        file.extend(0u32.to_le_bytes());
        file.extend(names.iter().flat_map(|place| place.to_le_bytes()));
        for entry in entries() {
            file.extend(&self.found[entry.found.clone()]);
        }
        for entry in entries() {
            file.extend(&self.more[entry.more.clone()]);
        }
        Ok(file)
    }
}
