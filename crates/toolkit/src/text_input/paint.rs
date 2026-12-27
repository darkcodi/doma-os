//! Draws the lines of a text that show, with what is selected and the cursor.

use std::ops::Range;

use super::{
    edit::Rules,
    sheet::{Hand, Line, Lines, Page, Written, lay_out},
};
use crate::{
    draw::DrawCx,
    geometry::{Point, Rect},
    look::{Paint, Part, State, Type},
    text::{Span, TextSpec},
};

/// What a text is drawn on.
pub(super) struct Ground<'a> {
    /// The selected part of what shows, and the part that an input method hasn't finished.
    pub selected: Range<usize>,
    pub unfinished: Option<Range<usize>>,
    /// Where the text begins, in pixels from the control's corner.
    pub origin: Point,
    /// Stands there while there is no text.
    pub hint: &'a str,
    pub invalid: bool,
    /// Another color than the usual one.
    pub ink: Option<Paint>,
    /// Nothing shows outside of this, in pixels of the window.
    pub port: Rect,
    pub rules: Rules,
    pub hand: Hand,
    /// The boxes of a diff are this wide at least.
    pub width: i32,
    pub diff: Option<Written<'a>>,
}

/// `caret` is measured from the corner of the text.
pub(super) fn text(lines: &dyn Lines, caret: Rect, ground: Ground, cx: &mut DrawCx) {
    let Ground {
        selected,
        unfinished,
        origin,
        hint,
        invalid,
        ink,
        port,
        rules,
        hand,
        width,
        diff,
    } = ground;
    cx.clip(port);
    let mood = cx.mood();
    let corner = cx.rect().origin();
    let from = Point::new(corner.x + origin.x, corner.y + origin.y);
    if lines.end() == 0 && !hint.is_empty() {
        let spec = TextSpec::new(hint, hand.style).within((port.width - cx.px(2.0)).max(0));
        let words = cx.lay_out_as(&spec);
        let ink = cx.color(if mood.disabled {
            Paint::InkOff
        } else {
            Paint::InkHint
        });
        cx.text_in(&words, from, ink);
    }
    let ink = match ink {
        _ if mood.disabled => cx.color(Paint::InkOff),
        Some(ink) => cx.color(ink),
        None => cx.ink(),
    };
    for at in lines.line_at(port.y - from.y)..lines.count() {
        let line = lines.line(at);
        let top = from.y + line.top;
        if top >= port.bottom() {
            break;
        }
        if let Some(part) = line.part {
            let wide = width.max(port.right() - from.x);
            cx.surface_as(part, State::Rest, Rect::new(from.x, top, wide, line.height));
        }
        let marks = Page {
            lines,
            hand,
            cx: &mut cx.measure(),
        }
        .marks(at, &selected);
        let color = cx.color(Paint::Select);
        for mark in marks {
            cx.fill(mark.translate(from.x, from.y), color);
        }
        let words = lines.words(at);
        if words.is_empty() {
            continue;
        }
        let mut spans = Vec::new();
        if let Some(part) = line.part {
            spans.extend(tones(words, part));
        }
        if let Some(range) = within(&unfinished.clone().unwrap_or_default(), &line.range) {
            spans.push(Span {
                range,
                style: None,
                ink: None,
                underline: true,
            });
        }
        if let Some(range) = within(&selected, &line.range) {
            spans.push(Span {
                range,
                style: None,
                ink: Some(Paint::SelectInk),
                underline: false,
            });
        }
        let words = lay_out(words, hand, spans, &mut cx.measure());
        let (left, above) = line.inset;
        cx.text_in(&words, Point::new(from.x + left, top + above), ink);
    }
    if let Some(diff) = diff {
        pin_file(diff, from, port, cx);
    }
    if mood.focused && !rules.fixed && selected.is_empty() {
        let color = cx.color(if invalid { Paint::No } else { Paint::Ink });
        cx.fill(caret.translate(from.x, from.y), color);
    }
}

/// The name of the file whose lines show stays at the top, until the next one pushes it away.
fn pin_file(diff: Written, from: Point, port: Rect, cx: &mut DrawCx) {
    let Written { text, sheet } = diff;
    let is_file = |line: &&Line| line.part == Some(Part::DiffFile);
    let first = sheet.line_at(port.y - from.y);
    let Some(file) = sheet.lines[..=first].iter().rfind(is_file) else {
        return;
    };
    if from.y + file.top >= port.y {
        return;
    }
    let next = sheet.lines[first + 1..].iter().find(is_file);
    let top = next.map_or(port.y, |next| port.y.min(from.y + next.top - file.height));
    let wide = sheet.width.max(port.right() - from.x);
    cx.surface_as(
        Part::DiffFile,
        State::Rest,
        Rect::new(from.x, top, wide, file.height),
    );
    let words = cx.lay_out_as(&TextSpec::new(&text[file.range.clone()], Type::DiffStrong));
    let (left, above) = file.inset;
    cx.text(&words, Point::new(from.x + left, top + above));
}

/// The part of a range that is in a line, counted from the start of the line.
fn within(range: &Range<usize>, line: &Range<usize>) -> Option<Range<usize>> {
    let (start, end) = (range.start.max(line.start), range.end.min(line.end));
    (start < end).then(|| start - line.start..end - line.start)
}

/// The colors of a line of a diff.
fn tones(words: &str, part: Part) -> Option<Span> {
    let (range, style, ink) = match part {
        Part::DiffFile => (0..words.len(), Some(Type::DiffStrong), None),
        Part::DiffAdded => (0..1, None, Some(Paint::Yes)),
        Part::Diff if words == "  ..." => (0..words.len(), None, Some(Paint::InkSoft)),
        _ => return None,
    };
    Some(Span {
        range,
        style,
        ink,
        underline: false,
    })
}
