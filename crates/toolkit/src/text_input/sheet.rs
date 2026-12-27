//! A text in lines, each with its place. Only lines that show are ever drawn, so that a long text costs no more than
//! a short one.

use std::{cell::RefCell, ops::Range, rc::Rc};

use doma_look::Family;
use parley::{Affinity, Cursor, Selection};

use crate::{
    control::MeasureCx,
    geometry::Rect,
    look::{Part, Type},
    text::{Overflow, Span, TAB, TextLayout, TextSpec},
    view::Words,
};

/// How a text is written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Hand {
    pub style: Type,
    /// The size of the letters in logical pixels, if it isn't that of the style.
    pub letters: Option<u16>,
    /// Lines are broken at this width, in pixels.
    pub wrap: Option<i32>,
    /// Whether the text is a diff, whose lines have a box behind them.
    pub diff: bool,
}

/// The text between two line breaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Line {
    /// Without the line break, in bytes.
    pub range: Range<usize>,
    pub top: i32,
    pub height: i32,
    /// The box behind it, and the room inside of it: left and top.
    pub part: Option<Part>,
    pub inset: (i32, i32),
}

/// Lines, wherever they are kept.
pub(super) trait Lines {
    fn count(&self) -> usize;
    fn line(&self, at: usize) -> Line;
    /// What is written in a line, without the line break.
    fn words(&self, at: usize) -> &str;
    /// The line this byte is in.
    fn line_of(&self, index: usize) -> usize;
    /// The line at this height, or the nearest one.
    fn line_at(&self, y: i32) -> usize;
    /// Where the text ends, in bytes.
    fn end(&self) -> usize;
    fn height(&self) -> i32;
}

/// A text and its lines.
#[derive(Clone, Copy)]
pub(super) struct Written<'a> {
    pub text: &'a str,
    pub sheet: &'a Sheet,
}

impl Lines for Written<'_> {
    fn count(&self) -> usize {
        self.sheet.lines.len()
    }

    fn line(&self, at: usize) -> Line {
        self.sheet.lines[at].clone()
    }

    fn words(&self, at: usize) -> &str {
        &self.text[self.sheet.lines[at].range.clone()]
    }

    fn line_of(&self, index: usize) -> usize {
        self.sheet.line_of(index)
    }

    fn line_at(&self, y: i32) -> usize {
        self.sheet.line_at(y)
    }

    fn end(&self) -> usize {
        self.text.len()
    }

    fn height(&self) -> i32 {
        self.sheet.height
    }
}

/// All lines of a text for one width and scale.
#[derive(Debug, Clone, Default)]
pub(super) struct Sheet {
    pub lines: Vec<Line>,
    pub width: i32,
    pub height: i32,
}

/// A place in a text: a byte, and at the end of a broken line whether it is still there or already in the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Spot {
    pub index: usize,
    pub upstream: bool,
}

impl Spot {
    pub fn at(index: usize) -> Spot {
        Spot {
            index,
            upstream: false,
        }
    }
}

impl Sheet {
    pub fn make(text: &str, hand: Hand, cx: &mut MeasureCx) -> Sheet {
        let style = cx.look.text(hand.style);
        let row = (style.line * cx.scale()).round() as i32;
        let em = style.size * cx.scale();
        let mut sheet = Sheet::default();
        let mut start = 0;
        let mut longest = (0, 0..0);
        for piece in text.split('\n') {
            let range = start..start + piece.trim_end_matches('\r').len();
            start += piece.len() + 1;
            let letters = columns(piece);
            let mut line = Line {
                range: range.clone(),
                top: sheet.height,
                height: row,
                part: None,
                inset: (0, 0),
            };
            if hand.diff {
                dress(&text[range.clone()], &mut line, cx);
            }
            match hand.wrap {
                // No letter is wider than its size, so most lines needn't be laid out to know that they fit.
                Some(width) if letters as f32 * em > width as f32 => {
                    line.height = lay_out(&text[range], hand, Vec::new(), cx).size().height;
                }
                Some(_) => {}
                None if style.family == Family::Mono => {
                    if letters > longest.0 {
                        longest = (letters, range);
                    }
                }
                None => {
                    let width = lay_out(&text[range], hand, Vec::new(), cx).size().width;
                    sheet.width = sheet.width.max(width);
                }
            }
            sheet.height += line.height;
            sheet.lines.push(line);
        }
        if longest.0 > 0 {
            sheet.width = lay_out(&text[longest.1], hand, Vec::new(), cx).size().width;
        }
        if let Some(width) = hand.wrap {
            sheet.width = width;
        }
        if hand.diff {
            let sizes = &cx.look.size.diff;
            sheet.width += cx.px(sizes.left) + cx.px(sizes.right);
        }
        sheet
    }

    /// The line this byte is in.
    pub fn line_of(&self, index: usize) -> usize {
        self.lines
            .partition_point(|line| line.range.start <= index)
            .saturating_sub(1)
    }

    /// The line at this height, or the nearest one.
    pub fn line_at(&self, y: i32) -> usize {
        self.lines
            .partition_point(|line| line.top <= y)
            .saturating_sub(1)
    }
}

/// How many letters of one width a line takes. A tab goes to the next stop.
fn columns(line: &str) -> usize {
    line.chars().fold(0, |column, letter| match letter {
        '\t' => (column / TAB + 1) * TAB,
        _ => column + 1,
    })
}

/// The boxes of a unified diff.
fn dress(text: &str, line: &mut Line, cx: &MeasureCx) {
    let sizes = &cx.look.size.diff;
    let left = cx.px(sizes.left);
    line.part = Some(match text.as_bytes().first() {
        Some(b'+') => Part::DiffAdded,
        Some(b'-') => Part::DiffRemoved,
        Some(b' ' | b'@' | b'\\') | None => Part::Diff,
        Some(_) => Part::DiffFile,
    });
    line.inset = (left, 0);
    if line.part == Some(Part::DiffFile) {
        let [above, side] = sizes.file;
        line.inset = (cx.px(side), cx.px(above));
        line.height += cx.px(above) * 2 + cx.px(1.0);
    }
}

/// What was asked for lately, because the size of a text is needed again each time it scrolls.
struct Known {
    text: Words,
    hand: Hand,
    /// The scale and the size of the letters.
    size: [u32; 3],
    sheet: Rc<Sheet>,
}

thread_local! {
    static KNOWN: RefCell<Vec<Known>> = const { RefCell::new(Vec::new()) };
}

/// The lines of a whole text, from memory if it was asked for lately.
pub(super) fn sheet_of(text: &Words, hand: Hand, cx: &mut MeasureCx) -> Rc<Sheet> {
    let style = cx.look.text(hand.style);
    let size = [cx.scale(), style.size, style.line].map(f32::to_bits);
    KNOWN.with_borrow_mut(|known| {
        let found = known
            .iter()
            .position(|known| known.hand == hand && known.size == size && known.text == *text);
        if let Some(at) = found {
            let found = known.remove(at);
            let sheet = found.sheet.clone();
            known.push(found);
            return sheet;
        }
        let sheet = Rc::new(Sheet::make(text, hand, cx));
        if known.len() == 6 {
            known.remove(0);
        }
        known.push(Known {
            text: text.clone(),
            hand,
            size,
            sheet: sheet.clone(),
        });
        sheet
    })
}

/// One line with its letters in place.
pub(super) fn lay_out(text: &str, hand: Hand, spans: Vec<Span>, cx: &mut MeasureCx) -> TextLayout {
    cx.text(&TextSpec {
        letters: hand.letters,
        spans,
        overflow: if hand.wrap.is_some() {
            Overflow::Wrap
        } else {
            Overflow::Clip
        },
        width: hand.wrap,
        ..TextSpec::new(text, hand.style)
    })
}

/// A text with its lines, to find places in it.
pub(super) struct Page<'a, 'b> {
    pub lines: &'a dyn Lines,
    pub hand: Hand,
    pub cx: &'a mut MeasureCx<'b>,
}

/// Where a step goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum To {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Start,
    End,
}

impl Page<'_, '_> {
    fn layout(&mut self, line: usize) -> TextLayout {
        lay_out(self.lines.words(line), self.hand, Vec::new(), self.cx)
    }

    /// The line, its letters, and the place in it.
    fn find(&mut self, spot: Spot) -> (usize, TextLayout, Cursor) {
        let at = self.lines.line_of(spot.index);
        let range = self.lines.line(at).range;
        let layout = self.layout(at);
        let affinity = if spot.upstream {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        };
        let index = spot.index.min(range.end) - range.start;
        let cursor = Cursor::from_byte_index(layout.parley(), index, affinity);
        (at, layout, cursor)
    }

    fn spot(&self, line: usize, cursor: Cursor) -> Spot {
        let range = self.lines.line(line).range;
        Spot {
            index: (range.start + cursor.index()).min(range.end),
            upstream: cursor.affinity() == Affinity::Upstream,
        }
    }

    pub fn go(&mut self, from: Spot, to: To) -> Spot {
        if to == To::Start {
            return Spot::at(0);
        }
        if to == To::End {
            return Spot::at(self.lines.end());
        }
        let (line, layout, cursor) = self.find(from);
        let letters = layout.parley();
        let range = self.lines.line(line).range;
        let next = match to {
            To::Left => cursor.previous_visual(letters),
            To::Right => cursor.next_visual(letters),
            To::WordLeft => cursor.previous_visual_word(letters),
            To::WordRight => cursor.next_visual_word(letters),
            To::LineStart => Selection::from(cursor).line_start(letters, false).focus(),
            _ => Selection::from(cursor).line_end(letters, false).focus(),
        };
        let stuck = next.index() == cursor.index();
        match to {
            To::Left | To::WordLeft if stuck && line > 0 => {
                let before = self.lines.line(line - 1).range.end;
                if before == range.start {
                    // No line break is between them: the line was too long for one piece.
                    Spot::at(self.neighbor(Spot::at(before), false))
                } else {
                    Spot::at(before)
                }
            }
            To::Right | To::WordRight
                if (stuck || range.is_empty()) && line + 1 < self.lines.count() =>
            {
                Spot::at(self.lines.line(line + 1).range.start)
            }
            _ => self.spot(line, next),
        }
    }

    /// The letter before or after a place, as one step of the cursor in reading order.
    pub fn neighbor(&mut self, from: Spot, forward: bool) -> usize {
        let (line, layout, _) = self.find(from);
        let range = self.lines.line(line).range;
        if forward {
            if from.index >= range.end {
                return if line + 1 < self.lines.count() {
                    self.lines.line(line + 1).range.start
                } else {
                    from.index
                };
            }
            let cursor = Cursor::from_byte_index(
                layout.parley(),
                from.index - range.start,
                Affinity::Downstream,
            );
            let [_, after] = cursor.logical_clusters(layout.parley());
            return after.map_or(range.end, |letter| range.start + letter.text_range().end);
        }
        if from.index <= range.start {
            return match line {
                0 => 0,
                _ => {
                    let before = self.lines.line(line - 1).range;
                    let last = self.lines.words(line - 1).chars().next_back();
                    // Without a line break between them, it is the last letter there.
                    match last {
                        Some(last) if before.end == range.start => before.end - last.len_utf8(),
                        _ => before.end,
                    }
                }
            };
        }
        // `Backspace` takes back one character, not everything that was put on top of a letter.
        let before = &self.lines.words(line)[..from.index - range.start];
        let last = before.chars().next_back().map_or(0, char::len_utf8);
        from.index - last
    }

    /// The cursor, in pixels from the corner of the text.
    pub fn caret(&mut self, spot: Spot) -> Rect {
        let wide = self.cx.px(1.0);
        let (line, layout, cursor) = self.find(spot);
        let place = self.lines.line(line);
        let (left, top) = place.inset;
        let place_top = place.top + top;
        let bounds = cursor.geometry(layout.parley(), wide as f32);
        Rect::new(
            left + bounds.x0.round() as i32,
            place_top + bounds.y0.round() as i32,
            wide,
            (bounds.y1 - bounds.y0).round() as i32,
        )
    }

    /// The place nearest to a point, in pixels from the corner of the text.
    pub fn near(&mut self, x: i32, y: i32) -> Spot {
        let (line, layout, inside) = self.at_height(y);
        let left = self.lines.line(line).inset.0;
        let cursor = Cursor::from_point(layout.parley(), (x - left) as f32, inside);
        self.spot(line, cursor)
    }

    /// The line at a height or the nearest one, its letters, and how far down in them the height is.
    fn at_height(&mut self, y: i32) -> (usize, TextLayout, f32) {
        let line = self.lines.line_at(y.max(0));
        let layout = self.layout(line);
        let place = self.lines.line(line);
        let most = (layout.size().height - 1).max(0);
        let inside = (y - place.top - place.inset.1).clamp(0, most);
        (line, layout, inside as f32)
    }

    /// The place this many pixels further down or up, at the same distance from the left.
    pub fn along(&mut self, from: Spot, x: i32, dy: i32) -> Spot {
        let caret = self.caret(from);
        let middle = caret.y + caret.height / 2;
        let y = middle + dy;
        if y < 0 {
            Spot::at(0)
        } else if y >= self.lines.height() {
            Spot::at(self.lines.end())
        } else {
            self.near(x, y)
        }
    }

    /// The word at a point, in pixels from the corner of the text.
    pub fn word(&mut self, x: i32, y: i32) -> Range<usize> {
        let (line, layout, inside) = self.at_height(y);
        let place = self.lines.line(line);
        let range = place.range.clone();
        // The middle of the pixel: its edge can belong to the letter before.
        let across = (x - place.inset.0) as f32 + 0.5;
        let selection = Selection::word_from_point(layout.parley(), across, inside);
        let word = selection.text_range();
        range.start + word.start..(range.start + word.end).min(range.end)
    }

    /// The boxes behind the selected part of one line, in pixels from the corner of the text.
    pub fn marks(&mut self, line: usize, selected: &Range<usize>) -> Vec<Rect> {
        let place = self.lines.line(line);
        let range = place.range.clone();
        if selected.end < range.start || selected.start > range.end || selected.is_empty() {
            return Vec::new();
        }
        let layout = self.layout(line);
        let inside = selected.start.max(range.start) - range.start
            ..selected.end.min(range.end) - range.start;
        let (left, top) = (place.inset.0, place.top + place.inset.1);
        let mut marks = Vec::new();
        if !inside.is_empty() {
            let letters = layout.parley();
            let selection = Selection::new(
                Cursor::from_byte_index(letters, inside.start, Affinity::Downstream),
                Cursor::from_byte_index(letters, inside.end, Affinity::Upstream),
            );
            marks.extend(selection.geometry(letters).into_iter().map(|(bounds, _)| {
                Rect::from_edges(
                    left + bounds.x0.round() as i32,
                    top + bounds.y0.round() as i32,
                    left + bounds.x1.round() as i32,
                    top + bounds.y1.round() as i32,
                )
            }));
        }
        // The line break is selected too.
        if selected.end > range.end
            && line + 1 < self.lines.count()
            && self.lines.line(line + 1).range.start > range.end
        {
            let end = self.caret(Spot::at(range.end));
            marks.push(Rect::new(end.x, end.y, self.cx.px(4.0), end.height));
        }
        marks
    }
}
