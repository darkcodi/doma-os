//! A text of any size, for a [`Paper`](super::Paper). A letter typed into 100 MB takes no longer than one typed into a note.
//!
//! It is kept in chunks, and each chunk in pieces. A piece is a line with its line break, or a part of a line that is too long
//! to be laid out at once. What changes is only the chunk around it, and counting over all chunks is quick, because there
//! are few.
//!
//! **How high a piece is, is a guess until it shows.** To know it, its letters have to be laid out, which would take minutes for
//! a large text. [`Book::know`] puts the true height in place of the guess.

use std::{ops::Range, sync::Arc};

use super::sheet::{Line, Lines};

/// The longest piece, in bytes. Longer lines go on in the next row, whether lines are wrapped or not.
const PIECE: usize = 8 * 1024;
/// How large a chunk becomes.
const CHUNK: usize = 64 * 1024;
const PIECES: usize = 4096;
/// More rows than that have no place on a screen, because places are counted in pixels of 32 bits.
const MOST_ROWS: usize = 40_000_000;

/// The width of a letter is a guess in these parts of the size of the letters.
const PARTS: f32 = 64.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    /// Where it begins in its chunk.
    start: u32,
    /// Its letters, if all are equally wide. A wide one counts for two, and a tab for eight.
    letters: u32,
    /// About how wide it is, in [`PARTS`], if they aren't.
    wide: u32,
    rows: u32,
    /// Somebody has laid it out.
    known: bool,
}

#[derive(Debug, Clone)]
struct Chunk {
    text: Arc<str>,
    pieces: Arc<Vec<Piece>>,
    /// The line breaks in it.
    breaks: usize,
    rows: usize,
}

/// What rows are made with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rule {
    /// Lines are broken at this width, in pixels.
    pub wrap: Option<i32>,
    /// The size of the letters in pixels.
    pub size: f32,
    /// All letters are this wide, as a part of their size.
    pub even: Option<f32>,
    /// How high a row is, in pixels.
    pub row: i32,
}

impl Rule {
    fn width(&self, piece: &Piece) -> f32 {
        match self.even {
            Some(even) => piece.letters as f32 * even * self.size,
            None => piece.wide as f32 / PARTS * self.size,
        }
    }

    fn guess(&self, piece: &mut Piece) {
        let width = self.width(piece);
        piece.known = self.wrap.is_none();
        piece.rows = match self.wrap {
            Some(room) if width > room as f32 => {
                (width / (room.max(1) as f32 * 0.96)).ceil() as u32
            }
            _ => 1,
        };
    }
}

/// Where a chunk begins.
#[derive(Debug, Clone, Copy, Default)]
struct Before {
    chunk: usize,
    bytes: usize,
    pieces: usize,
    breaks: usize,
    rows: usize,
}

#[derive(Debug, Clone)]
pub(super) struct Book {
    chunks: Vec<Chunk>,
    rule: Rule,
}

impl Default for Book {
    fn default() -> Book {
        Book::new("")
    }
}

impl Book {
    pub fn new(text: &str) -> Book {
        let rule = Rule {
            wrap: None,
            size: 1.0,
            even: None,
            row: 1,
        };
        Book {
            chunks: chunks(text, &pieces(text, true)),
            rule,
        }
    }

    /// Whether a text has too many lines to show.
    pub fn is_too_long(text: &str) -> bool {
        memchr::memchr_iter(b'\n', text.as_bytes()).count() > MOST_ROWS / 2
    }

    pub fn len(&self) -> usize {
        self.chunks.iter().map(|chunk| chunk.text.len()).sum()
    }

    /// The text in parts, one after the other. Whoever has them keeps the text as it is now, at no cost.
    pub fn parts(&self) -> Vec<Arc<str>> {
        self.chunks.iter().map(|chunk| chunk.text.clone()).collect()
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        let mut slice = String::with_capacity(range.len());
        let mut at = 0;
        for chunk in &self.chunks {
            let (from, to) = (range.start.max(at), range.end.min(at + chunk.text.len()));
            if from < to {
                slice.push_str(&chunk.text[from - at..to - at]);
            }
            at += chunk.text.len();
            if at >= range.end {
                break;
            }
        }
        slice
    }

    /// The nearest place at or before this one that is between two letters.
    pub fn fit(&self, index: usize) -> usize {
        let index = index.min(self.len());
        let before = self.chunk_of(index);
        let chunk = &self.chunks[before.chunk];
        before.bytes + chunk.text.floor_char_boundary(index - before.bytes)
    }

    /// The number of the line this place is in, as people count them, and where that line begins.
    pub fn line_number(&self, index: usize) -> (usize, usize) {
        let before = self.chunk_of(index);
        let text = &self.chunks[before.chunk].text.as_bytes()[..index - before.bytes];
        let number = before.breaks + memchr::memchr_iter(b'\n', text).count();
        if let Some(at) = memchr::memrchr(b'\n', text) {
            return (number, before.bytes + at + 1);
        }
        let mut from = before.bytes;
        for chunk in self.chunks[..before.chunk].iter().rev() {
            from -= chunk.text.len();
            if let Some(at) = memchr::memrchr(b'\n', chunk.text.as_bytes()) {
                return (number, from + at + 1);
            }
        }
        (number, 0)
    }

    /// Where the line with this number begins, counted from 0. The last one if there are fewer.
    pub fn line_start(&self, number: usize) -> usize {
        let (mut bytes, mut breaks) = (0, 0);
        for chunk in &self.chunks {
            if breaks + chunk.breaks >= number {
                let mut ends = memchr::memchr_iter(b'\n', chunk.text.as_bytes());
                return match number - breaks {
                    0 => bytes,
                    left => bytes + ends.nth(left - 1).map_or(0, |at| at + 1),
                };
            }
            bytes += chunk.text.len();
            breaks += chunk.breaks;
        }
        self.line_number(self.len()).1
    }

    /// The line breaks in the whole text.
    pub fn breaks(&self) -> usize {
        self.chunks.iter().map(|chunk| chunk.breaks).sum()
    }

    /// From now on, rows are as wide and high as this.
    pub fn follow(&mut self, rule: Rule) {
        let old = std::mem::replace(&mut self.rule, rule);
        // The height of a row alone changes no number of rows.
        if (old.wrap, old.size, old.even) == (rule.wrap, rule.size, rule.even) {
            return;
        }
        for chunk in &mut self.chunks {
            let pieces = Arc::make_mut(&mut chunk.pieces);
            pieces.iter_mut().for_each(|piece| rule.guess(piece));
            chunk.rows = rows(pieces);
        }
    }

    /// The rows of a piece, if somebody has laid it out.
    pub fn known_rows(&self, at: usize) -> Option<u32> {
        let (before, own) = self.piece(at);
        let piece = self.chunks[before.chunk].pieces[own];
        piece.known.then_some(piece.rows)
    }

    /// A piece was laid out, and has that many rows.
    pub fn know(&mut self, at: usize, rows: u32) {
        let (before, own) = self.piece(at);
        let chunk = &mut self.chunks[before.chunk];
        let piece = &mut Arc::make_mut(&mut chunk.pieces)[own];
        chunk.rows = chunk.rows + rows as usize - piece.rows as usize;
        (piece.rows, piece.known) = (rows, true);
    }

    /// About how wide the widest piece is, in pixels.
    pub fn widest(&self) -> i32 {
        let pieces = self.chunks.iter().flat_map(|chunk| chunk.pieces.iter());
        let widest = pieces
            .map(|piece| self.rule.width(piece))
            .fold(0.0, f32::max);
        widest.ceil() as i32
    }

    /// Puts a text in the place of another.
    pub fn replace(&mut self, range: Range<usize>, with: &str) {
        let first = self.chunk_of(range.start);
        let last = self.chunk_of(range.end);
        let (own, end) = (range.start - first.bytes, range.end - last.bytes);
        let head = &self.chunks[first.chunk];
        let tail = &self.chunks[last.chunk];
        // The pieces that change. Those before and after them stay as they are, with what is known about them.
        let from = piece_at(&head.pieces, own);
        let to = piece_at(&tail.pieces, end);
        let start = head.pieces[from].start as usize;
        let stop = tail
            .pieces
            .get(to + 1)
            .map_or(tail.text.len(), |next| next.start as usize);
        let is_last = last.chunk + 1 == self.chunks.len();

        let new = [&head.text[start..own], with, &tail.text[end..stop]].concat();
        let mut made = head.pieces[..from].to_vec();
        let ends = is_last && to + 1 == tail.pieces.len();
        made.extend(pieces(&new, ends).into_iter().map(|mut piece| {
            self.rule.guess(&mut piece);
            piece.start += start as u32;
            piece
        }));
        let text = [&head.text[..start], &new, &tail.text[stop..]].concat();
        let shift = (start + new.len()) as i64 - stop as i64;
        made.extend(tail.pieces[to + 1..].iter().map(|piece| Piece {
            start: (i64::from(piece.start) + shift) as u32,
            ..*piece
        }));
        let made = chunks(&text, &made);
        self.chunks.splice(first.chunk..=last.chunk, made);
        // A text that shrinks to many tiny chunks would be slow to count.
        self.join(first.chunk);
        if self.chunks.is_empty() {
            *self = Book {
                rule: self.rule,
                ..Book::default()
            };
        }
    }

    /// Puts a small chunk together with the one after it.
    fn join(&mut self, at: usize) {
        let [one, two, ..] = &self.chunks[at.min(self.chunks.len())..] else {
            return;
        };
        if one.text.len() + two.text.len() > CHUNK || one.pieces.len() + two.pieces.len() > PIECES {
            return;
        }
        let long = one.text.len() as u32;
        let mut pieces = one.pieces.to_vec();
        pieces.extend(two.pieces.iter().map(|piece| Piece {
            start: piece.start + long,
            ..*piece
        }));
        let joined = Chunk {
            text: [&*one.text, &*two.text].concat().into(),
            breaks: one.breaks + two.breaks,
            rows: one.rows + two.rows,
            pieces: pieces.into(),
        };
        self.chunks.splice(at..at + 2, [joined]);
    }

    /// The chunk that a byte is in. The end of the text is in the last one.
    fn chunk_of(&self, index: usize) -> Before {
        self.seek(|before, chunk| index < before.bytes + chunk.text.len())
    }

    /// The first chunk for which this is so, or the last one.
    fn seek(&self, is_it: impl Fn(&Before, &Chunk) -> bool) -> Before {
        let mut before = Before::default();
        let last = self.chunks.len() - 1;
        for chunk in &self.chunks[..last] {
            if is_it(&before, chunk) {
                return before;
            }
            before.chunk += 1;
            before.bytes += chunk.text.len();
            before.pieces += chunk.pieces.len();
            before.breaks += chunk.breaks;
            before.rows += chunk.rows;
        }
        before
    }

    /// The chunk of a piece, and its number in there.
    fn piece(&self, at: usize) -> (Before, usize) {
        let before = self.seek(|before, chunk| at < before.pieces + chunk.pieces.len());
        let last = self.chunks[before.chunk].pieces.len() - 1;
        (before, (at - before.pieces).min(last))
    }
}

impl Lines for Book {
    fn count(&self) -> usize {
        self.chunks.iter().map(|chunk| chunk.pieces.len()).sum()
    }

    fn line(&self, at: usize) -> Line {
        let (before, own) = self.piece(at);
        let chunk = &self.chunks[before.chunk];
        let start = chunk.pieces[own].start as usize;
        let above = before.rows + rows(&chunk.pieces[..own]);
        Line {
            range: before.bytes + start..before.bytes + start + self.words(at).len(),
            top: (above as i64 * i64::from(self.rule.row)).min(i64::from(i32::MAX / 2)) as i32,
            height: chunk.pieces[own].rows as i32 * self.rule.row,
            part: None,
            inset: (0, 0),
        }
    }

    fn words(&self, at: usize) -> &str {
        let (before, own) = self.piece(at);
        let chunk = &self.chunks[before.chunk];
        let end = chunk
            .pieces
            .get(own + 1)
            .map_or(chunk.text.len(), |next| next.start as usize);
        let words = &chunk.text[chunk.pieces[own].start as usize..end];
        words
            .strip_suffix('\n')
            .unwrap_or(words)
            .trim_end_matches('\r')
    }

    fn line_of(&self, index: usize) -> usize {
        let before = self.chunk_of(index);
        before.pieces + piece_at(&self.chunks[before.chunk].pieces, index - before.bytes)
    }

    fn line_at(&self, y: i32) -> usize {
        let row = (y.max(0) / self.rule.row.max(1)) as usize;
        let before = self.seek(|before, chunk| row < before.rows + chunk.rows);
        let pieces = &self.chunks[before.chunk].pieces;
        let mut below = before.rows;
        let own = pieces.iter().position(|piece| {
            below += piece.rows as usize;
            row < below
        });
        before.pieces + own.unwrap_or(pieces.len() - 1)
    }

    fn end(&self) -> usize {
        self.len()
    }

    fn height(&self) -> i32 {
        let rows: usize = self.chunks.iter().map(|chunk| chunk.rows).sum();
        (rows as i64 * i64::from(self.rule.row)).min(i64::from(i32::MAX / 2)) as i32
    }
}

fn rows(pieces: &[Piece]) -> usize {
    pieces.iter().map(|piece| piece.rows as usize).sum()
}

fn piece_at(pieces: &[Piece], index: usize) -> usize {
    let after = pieces.partition_point(|piece| piece.start as usize <= index);
    after.saturating_sub(1)
}

/// Cuts a text into pieces. `ends`: nothing comes after it, so there is an empty line after its last line break.
fn pieces(text: &str, ends: bool) -> Vec<Piece> {
    let mut made = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let near = &text.as_bytes()[start..(start + PIECE).min(text.len())];
        let end = match memchr::memchr(b'\n', near) {
            Some(at) => start + at + 1,
            None if start + PIECE >= text.len() => text.len(),
            None => start + cut(&text[start..]),
        };
        made.push(measure(&text[start..end], start));
        start = end;
    }
    if ends && (text.is_empty() || text.ends_with('\n')) {
        made.push(measure("", text.len()));
    }
    made
}

/// Where a line that is too long goes on in the next row: after a space, or at least not within a letter and its accents.
fn cut(line: &str) -> usize {
    let most = line.floor_char_boundary(PIECE);
    let near = line.floor_char_boundary(PIECE - PIECE / 8);
    if let Some(at) = line[near..most].rfind(' ') {
        return near + at + 1;
    }
    let plain = |(at, letter): (usize, char)| {
        (letter.is_ascii() || letter.is_alphanumeric()).then_some(near + at)
    };
    let good = line[near..most].char_indices().rev().find_map(plain);
    good.filter(|at| *at > 0).unwrap_or(most)
}

fn measure(words: &str, start: usize) -> Piece {
    let (mut letters, mut wide) = (0, 0);
    if words.is_ascii() {
        for byte in words.bytes() {
            letters += if byte == b'\t' { 8 } else { 1 };
            wide += u32::from(WIDTHS[usize::from(byte)]);
        }
    } else {
        for letter in words.chars() {
            let (one, parts) = match letter {
                '\0'..='\x7f' => (1, u32::from(WIDTHS[letter as usize])),
                // Accents that go on top of a letter.
                '\u{300}'..='\u{36f}' | '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}' => (0, 0),
                '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{ffef}' | '\u{1f000}'..='\u{3ffff}' => {
                    (2, 64)
                }
                _ => (1, 34),
            };
            letters += one;
            wide += parts;
        }
    }
    Piece {
        start: start as u32,
        letters,
        wide,
        rows: 1,
        known: false,
    }
}

/// About how wide the letters of Tahoma are.
const WIDTHS: [u8; 128] = {
    let mut widths = [35; 128];
    let mut at = 0;
    while at < 128 {
        widths[at] = match at as u8 {
            b'\t' => 160,
            b'\n' | b'\r' => 0,
            b' ' | b'i' | b'l' | b'j' | b'.' | b',' | b':' | b';' | b'!' | b'\'' | b'|' => 20,
            b'f' | b't' | b'r' | b'(' | b')' | b'[' | b']' | b'-' | b'/' | b'\\' | b'I' | b'"' => {
                24
            }
            b's' | b'c' | b'k' | b'v' | b'x' | b'y' | b'z' | b'J' | b'*' => 30,
            b'm' | b'M' | b'w' | b'O' | b'Q' => 48,
            b'W' | b'@' | b'%' => 60,
            b'A'..=b'Z' => 39,
            _ => 35,
        };
        at += 1;
    }
    widths
};

/// Puts pieces into chunks.
fn chunks(text: &str, pieces: &[Piece]) -> Vec<Chunk> {
    let mut made = Vec::new();
    let mut from = 0;
    while from < pieces.len() {
        let start = pieces[from].start as usize;
        // A little more than one is still one, so that typing doesn't cut it again and again.
        let room = if text.len() - start <= CHUNK * 2 {
            CHUNK * 2
        } else {
            CHUNK
        };
        let fits = |piece: &Piece| piece.start as usize - start < room;
        let count = pieces[from..]
            .iter()
            .take(PIECES * 2)
            .take_while(|piece| fits(piece))
            .count()
            .max(1);
        let to = if count > PIECES && from + count < pieces.len() {
            from + PIECES
        } else {
            from + count
        };
        let end = pieces
            .get(to)
            .map_or(text.len(), |next| next.start as usize);
        let own: Vec<Piece> = pieces[from..to]
            .iter()
            .map(|piece| Piece {
                start: piece.start - start as u32,
                ..*piece
            })
            .collect();
        made.push(Chunk {
            breaks: memchr::memchr_iter(b'\n', &text.as_bytes()[start..end]).count(),
            rows: rows(&own),
            text: text[start..end].into(),
            pieces: own.into(),
        });
        from = to;
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// What has to be so after everything that happens to a text.
    fn check(book: &Book, text: &str) {
        assert_eq!(book.slice(0..book.len()), text);
        assert_eq!(book.len(), text.len());
        assert_eq!(book.breaks(), text.matches('\n').count());
        assert!(
            book.chunks
                .iter()
                .all(|chunk| chunk.breaks == chunk.text.matches('\n').count())
        );
        assert!(
            book.chunks
                .iter()
                .all(|chunk| chunk.rows == rows(&chunk.pieces))
        );
        let (mut top, mut end) = (0, 0);
        for at in 0..book.count() {
            let line = book.line(at);
            assert_eq!(line.top, top);
            assert_eq!(book.words(at), &text[line.range.clone()]);
            assert!(!book.words(at).contains('\n'));
            assert!(line.range.len() <= PIECE, "{} bytes", line.range.len());
            // Nothing is between two pieces but a line break.
            assert!(
                text[end..line.range.start]
                    .trim_matches('\r')
                    .trim_matches('\n')
                    .is_empty()
            );
            assert_eq!(book.line_of(line.range.start), at);
            assert_eq!(book.line_at(top), at);
            top += line.height;
            end = line.range.end;
        }
        assert_eq!(end, text.trim_end_matches('\r').len());
        assert_eq!(book.height(), top);
    }

    #[test]
    fn lines_are_counted_as_people_do() {
        let book = Book::new("one\ntwo\n\nfour");
        check(&book, "one\ntwo\n\nfour");
        assert_eq!(book.line_number(0), (0, 0));
        assert_eq!(book.line_number(5), (1, 4));
        assert_eq!(book.line_number(13), (3, 9));
        assert_eq!(
            [0, 1, 2, 3, 9].map(|number| book.line_start(number)),
            [0, 4, 8, 9, 9]
        );
        check(&Book::new(""), "");
        check(&Book::new("\n"), "\n");
    }

    #[test]
    fn a_large_text_and_a_long_line_are_cut_where_nobody_minds() {
        let log = "a line of a log\n".repeat(50_000);
        check(&Book::new(&log), &log);
        let book = Book::new(&log);
        assert_eq!(book.line_start(40_000), 40_000 * 16);
        assert_eq!(book.line_number(40_000 * 16 + 3), (40_000, 40_000 * 16));
        let long = "word ".repeat(100_000) + "\nnext";
        let book = Book::new(&long);
        check(&book, &long);
        assert!(book.words(0).ends_with(' '));
        assert_eq!(book.line_number(300_000), (0, 0));
        assert_eq!(book.line_start(1), 500_001);
        // Accents stay with their letter.
        let accents = "e\u{301}".repeat(20_000);
        let book = Book::new(&accents);
        assert!((0..book.count()).all(|at| book.words(at).starts_with('e')));
    }

    #[test]
    fn what_is_known_stays_when_something_else_changes() {
        let mut book = Book::new(&"a line that is long enough for two rows\n".repeat(5000));
        let rule = Rule {
            wrap: Some(100),
            size: 12.0,
            even: None,
            row: 16,
        };
        book.follow(rule);
        book.know(3, 7);
        book.know(4000, 9);
        book.replace(400..400, "more");
        assert_eq!(
            (book.known_rows(3), book.known_rows(4000)),
            (Some(7), Some(9))
        );
        assert_eq!(book.known_rows(10), None);
        book.follow(Rule { row: 20, ..rule });
        assert_eq!(book.known_rows(3), Some(7));
        book.follow(Rule {
            wrap: Some(200),
            ..rule
        });
        assert_eq!(book.known_rows(3), None);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(60))]
        #[test]
        fn any_change_leaves_a_text_like_a_string(
            start in "[a-c \n\u{e9}\u{65e5}]{0,40}",
            large in 1..3000_usize,
            changes in prop::collection::vec((0.0..=1.0_f64, 0.0..=1.0_f64, "[a \r\n\u{65e5}]{0,12}", 0..400_usize, any::<bool>()), 1..12),
        ) {
            let mut text = start.repeat(large);
            let mut book = Book::new(&text);
            book.follow(Rule { wrap: Some(60), size: 12.0, even: None, row: 16 });
            for (from, long, with, times, much) in changes {
                let from = text.floor_char_boundary((text.len() as f64 * from) as usize);
                let long = if much { (text.len() - from) as f64 * long } else { long * 20.0 };
                let to = text.floor_char_boundary((from + long as usize).min(text.len())).max(from);
                let with = with.repeat(times);
                text.replace_range(from..to, &with);
                book.replace(from..to, &with);
                prop_assert_eq!(book.len(), text.len());
            }
            check(&book, &text);
        }
    }
}
