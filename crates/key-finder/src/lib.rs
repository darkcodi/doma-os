//! Finds keys and passwords in the bytes of a file.
//!
//! ```
//! let found = doma_key_finder::find("src/config.rs", b"let password = \"q7Lw-3xV9kRb2TzP\";");
//! assert_eq!(found[0].shown, "password = \"q7L...\"");
//! ```
//!
//! [`Found`] never has the key itself, only where it is and a form that is safe to show. So nothing that prints a `Found`
//! gives a key away. Whoever needs the key takes `bytes[found.range]`, and doesn't put that into a log or an error.
//!
//! - `shapes.rs`: tokens that somebody recognizes by how they look, such as `ghp_`, and their checksums.
//! - `blocks.rs`: private keys between `-----BEGIN` and `-----END`.
//! - `names.rs`: values that have a telling name, as in `password = "..."` and `.env` files.
//! - `random.rs`: whether a value looks as if a computer had made it up, or like an example.
//! - `place.rs`: what the name of a file says about its content.
//! - `remembered.rs`: keys that the owner has seen and is fine with, without the keys.

mod blocks;
mod coding;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod kind;
mod names;
mod place;
mod random;
mod remembered;
mod shapes;
mod shown;

pub use kind::Kind;
pub use remembered::{Remembered, mark};

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, AhoCorasickKind, MatchKind};
use place::Place;
use std::ops::Range;
use std::sync::LazyLock;

/// How sure it is that this is a real key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sure {
    /// It looks like one, but it is in a test or an example, or its checksum is wrong. Not worth a question.
    Unsure,
    /// It has the shape of one, or a telling name and a random value.
    Likely,
    /// A whole private key, or a token whose checksum is right.
    Certain,
}

/// One key or password in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub sure: Sure,
    /// It needs a passphrase, too, so whoever has only this file can't use it yet.
    pub locked: bool,
    /// The first is 1.
    pub line: usize,
    /// In characters. The first is 1.
    pub column: usize,
    /// `AWS_SECRET = "wJal..."`. Safe to show anywhere: at most a few letters of the key, and nothing invisible.
    pub shown: String,
    /// Where the key is in the bytes, without quotes.
    pub range: Range<usize>,
}

/// What a way to find something says about a place, before it gets its line.
struct Hit {
    kind: Kind,
    sure: Sure,
    locked: bool,
    range: Range<usize>,
    /// It has a shape of its own, so it knows better than the name of a value.
    shape: bool,
}

/// What begins each way to find something.
#[derive(Clone, Copy)]
enum Start {
    Shape(usize),
    Block,
    Encoded,
    Putty,
    Address,
    Name,
}

struct Search {
    words: AhoCorasick,
    starts: Vec<Start>,
}

static SEARCH: LazyLock<Search> = LazyLock::new(|| {
    let mut words: Vec<&str> = shapes::SHAPES.iter().map(|shape| shape.start).collect();
    let mut starts: Vec<Start> = (0..words.len()).map(Start::Shape).collect();
    let mut add = |word, start| {
        words.push(word);
        starts.push(start);
    };
    add(blocks::BEGIN, Start::Block);
    add(blocks::ENCODED, Start::Encoded);
    add(blocks::PUTTY, Start::Putty);
    add("://", Start::Address);
    for word in names::WORDS {
        add(word, Start::Name);
    }
    let words = AhoCorasickBuilder::new()
        .ascii_case_insensitive(true)
        .match_kind(MatchKind::LeftmostLongest)
        .kind(Some(AhoCorasickKind::DFA))
        .build(words)
        .expect("a fixed list of words");
    Search { words, starts }
});

/// Everything in these bytes that looks like a key or a password, in the order of the file.
///
/// `name` is the path of the file, and as seen from its project: a project in a folder `tests` isn't a test. Files that
/// aren't text have nothing.
pub fn find(name: &str, bytes: &[u8]) -> Vec<Found> {
    if is_binary(bytes) {
        return Vec::new();
    }
    let place = Place::of(name, bytes);
    let mut hits: Vec<Hit> = Vec::new();
    // What has been looked at. It keeps this quick on files that somebody has made to be slow.
    let mut seen = 0;
    for word in SEARCH.words.find_iter(bytes) {
        let at = word.start();
        if at < seen {
            continue;
        }
        let hit = match SEARCH.starts[word.pattern().as_usize()] {
            Start::Shape(shape) => shapes::look(&shapes::SHAPES[shape], bytes, at, &place),
            Start::Block => blocks::look(bytes, at, &place),
            Start::Encoded => blocks::encoded(bytes, at, &place),
            Start::Putty => blocks::putty(bytes, at, &place),
            Start::Address => names::address(bytes, at, &place),
            Start::Name => {
                let (hit, end) = names::look(bytes, word.range(), &place);
                seen = end;
                hit
            }
        };
        if let Some(hit) = hit {
            if hit.shape {
                seen = hit.range.end;
            }
            hits.push(hit);
        }
    }
    names::whole_files(bytes, &place, &mut hits);
    with_lines(bytes, without_doubles(hits))
}

/// As Git decides it: a zero near the beginning.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(8000)].contains(&0)
}

/// A token in `token = "ghp_..."` is found twice, by its shape and by its name.
fn without_doubles(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by_key(|hit| (hit.range.start, !hit.shape));
    let mut kept: Vec<Hit> = Vec::new();
    for hit in hits {
        match kept.last_mut() {
            Some(last) if hit.range.start < last.range.end => {
                if hit.shape && !last.shape {
                    *last = hit;
                }
            }
            _ => kept.push(hit),
        }
    }
    kept
}

fn with_lines(bytes: &[u8], hits: Vec<Hit>) -> Vec<Found> {
    let (mut line, mut start, mut counted) = (1, 0, 0);
    let found = hits.into_iter().map(|hit| {
        let at = hit.range.start;
        for (offset, byte) in bytes[counted..at].iter().enumerate() {
            if *byte == b'\n' {
                line += 1;
                start = counted + offset + 1;
            }
        }
        counted = at;
        // A character begins at each byte that doesn't go on with one.
        let column = 1 + bytes[start..at]
            .iter()
            .filter(|b| **b & 0xc0 != 0x80)
            .count();
        Found {
            shown: shown::shown(bytes, start, &hit),
            kind: hit.kind,
            sure: hit.sure,
            locked: hit.locked,
            line,
            column,
            range: hit.range,
        }
    });
    found.collect()
}
