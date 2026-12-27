//! From bytes to cells. The emulation takes one letter after the other, looks up how wide it is and whether the line ends.
//! Most of what programs write are long runs of plain letters, for which nothing of that is needed: they go straight into
//! their row. That is three times as fast, and the result is the same to the last cell.

use std::time::Instant;

use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::Column,
    term::{TermMode, cell::Flags},
    vte::ansi::{CharsetIndex, Processor, StandardCharset, StdSyncHandler},
};

use crate::guard::{Endless, Guard};

#[derive(Default)]
pub struct Reader {
    parser: Processor<StdSyncHandler>,
    endless: Endless,
    /// The parser is certainly not in the middle of something, such as a sequence or a letter of several bytes.
    is_free: bool,
}

/// For less than this, the way around isn't worth it.
const SHORTEST_RUN: usize = 8;

/// A picture that is longer shows before it is finished. All of it arrives at once in the end, and takes its time.
const LONGEST_PICTURE: usize = 128 * 1024;

fn is_letter(byte: &u8) -> bool {
    matches!(byte, 0x20..=0x7e)
}

impl Reader {
    pub fn read<T: EventListener>(&mut self, bytes: &[u8], term: &mut Term<T>) {
        let Reader {
            parser,
            endless,
            is_free,
        } = self;
        endless.pass(bytes, |bytes| pass(parser, is_free, bytes, term));
        if self.held_back() > LONGEST_PICTURE {
            self.stop_waiting(term);
        }
    }

    /// A program has begun a picture that nobody should see before it is finished. It has until then.
    pub fn waits_until(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// It took too long.
    pub fn stop_waiting<T: EventListener>(&mut self, term: &mut Term<T>) {
        self.is_free = false;
        let held_back = self.held_back();
        self.parser.stop_sync(&mut Guard::new(term, held_back));
    }

    /// How much of the unfinished picture there is.
    pub fn held_back(&self) -> usize {
        self.parser.sync_bytes_count()
    }
}

fn pass<T: EventListener>(
    parser: &mut Processor<StdSyncHandler>,
    is_free: &mut bool,
    mut rest: &[u8],
    term: &mut Term<T>,
) {
    while !rest.is_empty() {
        let mut took = 0;
        if *is_free {
            took = write_run(term, rest);
            rest = &rest[took..];
        }
        let letters = rest
            .iter()
            .take(3)
            .take_while(|byte| is_letter(byte))
            .count();
        let part = if took > 0 && letters == 3 {
            // The row is full. The next letter goes into its last cell, and the one after that begins another row.
            2
        } else {
            memchr::memchr(b'\n', rest).map_or(rest.len(), |at| at + 1)
        };
        let (line, more) = rest.split_at(part);
        rest = more;
        let bytes = line.len() + parser.sync_bytes_count();
        let plain = |byte: &u8| is_letter(byte) || matches!(byte, 0x07..=0x0a | b'\r');
        if *is_free && line.iter().all(plain) {
            parser.advance(&mut Guard::new(term, bytes), line);
            continue;
        }
        // If the last letter arrives as a letter, or as the end of a sequence for colors, then nothing is left open.
        let last = line.iter().rposition(is_letter).unwrap_or(0);
        parser.advance(&mut Guard::new(term, bytes), &line[..last]);
        let mut guard = Guard::new(term, bytes);
        parser.advance(&mut guard, &line[last..=last]);
        *is_free = guard.has_arrived && is_letter(&line[last]);
        let after = &line[last + 1..];
        *is_free &= after.iter().all(plain);
        parser.advance(&mut Guard::new(term, bytes), after);
    }
}

/// Writes plain letters up to the last but one cell of the row, and returns how many. The last letter always stays for the
/// parser, which remembers it: a program can ask for more of the same.
fn write_run<T: EventListener>(term: &mut Term<T>, bytes: &[u8]) -> usize {
    let columns = term.columns();
    let from = term.grid().cursor.point.column.0;
    let room = (columns - 1).saturating_sub(from);
    let count = bytes
        .iter()
        .take(room + 1)
        .take_while(|byte| is_letter(byte))
        .count();
    let count = count.saturating_sub(1);
    if count < SHORTEST_RUN || term.mode().contains(TermMode::INSERT) {
        return 0;
    }
    let grid = term.grid_mut();
    let cursor = &grid.cursor;
    let sets = [
        CharsetIndex::G0,
        CharsetIndex::G1,
        CharsetIndex::G2,
        CharsetIndex::G3,
    ];
    if cursor.input_needs_wrap
        || sets
            .iter()
            .any(|at| cursor.charsets[*at] != StandardCharset::Ascii)
    {
        return 0;
    }
    let (line, template) = (cursor.point.line, cursor.template.clone());
    let cells = &mut grid[line][Column(from)..Column(from + count)];
    // Half of a wide letter would be left.
    let wide = Flags::WIDE_CHAR | Flags::WIDE_CHAR_SPACER;
    if cells.iter().any(|cell| cell.flags.intersects(wide)) {
        return 0;
    }
    for (cell, byte) in cells.iter_mut().zip(bytes) {
        cell.c = char::from(*byte);
        cell.fg = template.fg;
        cell.bg = template.bg;
        cell.flags = template.flags;
        if cell.extra.is_some() || template.extra.is_some() {
            cell.extra.clone_from(&template.extra);
        }
    }
    grid.cursor.point.column = Column(from + count);
    count
}
