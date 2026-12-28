//! From a text to its pages.
//!
//! A text is laid out piece by piece: a paragraph, or a part of one if it is very long. Every line is equally high, so a page
//! begins at a line of a piece, and [`Start`] says which. Whoever knows it can go to that page without the ones before it.

use crate::{Form, Letter, Page, Run};
use doma_look::LookPlace;
use doma_toolkit::{Look, Overflow, TextEngine, TextLayout, TextSpec, Type};
use parley::PositionedLayoutItem;
use std::sync::Arc;

/// Letters on paper, in points.
const LETTERS: u16 = 12;
/// Layout counts in whole parts of a point. This many are finer than any printer.
const PARTS: f32 = 20.0;
/// No longer piece is laid out at once, in bytes. A line with a whole file in it is no reason to wait.
const PIECE: usize = 8 << 10;
/// Between the lines at the top and the bottom, and the text.
const GAP: f32 = 26.0;

/// Where a page begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Start {
    /// The piece of the text, by its first byte.
    byte: usize,
    /// Which of its lines.
    line: usize,
}

/// Lays out text for paper. It has the fonts, so whoever needs it twice keeps it.
pub struct Maker {
    engine: TextEngine,
    look: Arc<Look>,
}

/// A part of the text with its lines.
struct Piece {
    text: Arc<str>,
    layout: TextLayout,
    lines: usize,
    /// Where the next one begins.
    next: Option<usize>,
}

impl Maker {
    /// Reads the fonts of the look.
    pub fn new() -> Result<Maker, String> {
        let place = LookPlace::find();
        let (look, _) = place.load();
        let engine = TextEngine::new(&place, &look).map_err(|error| error.to_string())?;
        Ok(Maker { engine, look })
    }

    /// Where each page of the text begins. `tell` hears of the new ones from time to time, and whether that is all, and says
    /// whether to go on. The first page comes at once.
    pub fn count(
        &mut self,
        text: &str,
        form: &Form,
        mut tell: impl FnMut(Vec<Start>, bool) -> bool,
    ) {
        const OFTEN: usize = 500;
        let mut new = vec![Start::default()];
        let mut most = 1;
        let mut next = Some(Start::default());
        while let Some(start) = next {
            if new.len() >= most {
                if !tell(std::mem::take(&mut new), false) {
                    return;
                }
                most = OFTEN;
            }
            next = self.walk(text, form, start, None);
            new.extend(next);
        }
        tell(new, true);
    }

    /// The page that begins there, and where the next one does. `number` is what it is called at the bottom.
    pub fn page(
        &mut self,
        text: &str,
        form: &Form,
        start: Start,
        number: usize,
    ) -> (Page, Option<Start>) {
        let mut page = Page::empty(form);
        let next = self.walk(text, form, start, Some(&mut page.runs));
        if let Some(head) = &form.head {
            let top = head_top(form);
            self.in_the_middle(&clean(head), form, top, &mut page.runs);
        }
        if form.foot {
            let top = foot_top(form, self.line(form));
            self.in_the_middle(&format!("Page {number}"), form, top, &mut page.runs);
        }
        (page, next)
    }

    /// Every page from the first one on, until `each` has enough.
    pub fn each(&mut self, text: &str, form: &Form, mut each: impl FnMut(usize, Page) -> bool) {
        let (mut number, mut next) = (1, Some(Start::default()));
        while let Some(start) = next {
            let (page, after) = self.page(text, form, start, number);
            if !each(number, page) {
                return;
            }
            (number, next) = (number + 1, after);
        }
    }

    fn line(&self, form: &Form) -> f32 {
        let style = self.look.text(style(form));
        (style.line * f32::from(LETTERS) / style.size).round()
    }

    /// Goes through the lines of one page. Returns where the next one begins.
    fn walk(
        &mut self,
        text: &str,
        form: &Form,
        start: Start,
        mut runs: Option<&mut Vec<Run>>,
    ) -> Option<Start> {
        self.engine.next_round();
        let line = self.line(form);
        let (top, bottom) = room(form, line);
        let most = (((bottom - top) / line).floor() as usize).max(1);
        let mut used = 0;
        let mut at = start;
        loop {
            let piece = self.piece(text, form, at.byte);
            let here = piece.lines.saturating_sub(at.line).min(most - used);
            if let Some(runs) = runs.as_deref_mut() {
                let place = (form.margins[3], top + used as f32 * line, line);
                runs_of(
                    (&piece.layout, &piece.text),
                    at.line..at.line + here,
                    place,
                    runs,
                );
            }
            used += here;
            if at.line + here < piece.lines {
                return Some(Start {
                    byte: at.byte,
                    line: at.line + here,
                });
            }
            at = Start {
                byte: piece.next?,
                line: 0,
            };
            if used >= most {
                return Some(at);
            }
        }
    }

    fn piece(&mut self, text: &str, form: &Form, at: usize) -> Piece {
        let rest = &text[at..];
        // Nobody looks further than one piece, or a line with a whole file in it would be read for each of them.
        let near = &rest.as_bytes()[..rest.len().min(PIECE + 1)];
        let end = near.iter().position(|byte| *byte == b'\n');
        // The end of the last line doesn't begin another one, so it is never alone on a page.
        let after = end.map(|end| at + end + 1).filter(|at| *at < text.len());
        let is_whole = end.is_some() || rest.len() <= PIECE;
        let to = match is_whole {
            true => end.unwrap_or(rest.len()),
            false => rest.floor_char_boundary(PIECE),
        };
        let line = &rest[..to];
        let said = clean(line);
        let width = ((form.width - form.margins[1] - form.margins[3]).max(20.0) * PARTS) as i32;
        let text: Arc<str> = said.into();
        let spec = TextSpec {
            letters: Some(LETTERS),
            ..TextSpec::new(text.clone(), style(form)).wrapped(width)
        };
        let layout = self.engine.layout(&spec, &self.look, PARTS);
        let lines = layout.parley().len().max(1);
        if is_whole {
            return Piece {
                text,
                layout,
                lines,
                next: after,
            };
        }
        // The last line goes on in the next piece, which begins with it.
        let last = (lines > 1).then(|| layout.parley().get(lines - 1));
        let last = last.flatten().map(|last| last.text_range().start);
        match last.filter(|last| *last > 0 && line.is_char_boundary(*last)) {
            Some(last) => Piece {
                text,
                layout,
                lines: lines - 1,
                next: Some(at + last),
            },
            None => Piece {
                text,
                layout,
                lines,
                next: Some(at + to),
            },
        }
    }

    /// One line. If it is too long, something in the middle of it is missing, and the end of a name stays.
    fn in_the_middle(&mut self, words: &str, form: &Form, top: f32, runs: &mut Vec<Run>) {
        let beside = form.margins[1].max(form.margins[3]).max(form.edges[1]);
        let room = (form.width - 2.0 * beside).max(20.0);
        let mut text: Arc<str> = words.into();
        let mut kept = words.chars().count();
        let (layout, wide) = loop {
            let spec = TextSpec {
                letters: Some(LETTERS),
                overflow: Overflow::Clip,
                ..TextSpec::new(text.clone(), style(form))
            };
            let layout = self.engine.layout(&spec, &self.look, PARTS);
            let wide = layout.size().width as f32 / PARTS;
            if wide <= room || kept < 4 {
                break (layout, wide);
            }
            kept = ((kept as f32 * room / wide) as usize).min(kept - 1);
            let (front, back) = (kept - kept / 2, kept / 2);
            let end = words.chars().count() - back;
            let front: String = words.chars().take(front).collect();
            let back: String = words.chars().skip(end).collect();
            text = format!("{front}…{back}").into();
        };
        let left = (form.width - wide) / 2.0;
        let place = (left, top, self.line(form));
        runs_of((&layout, &text), 0..1, place, runs);
    }
}

fn style(form: &Form) -> Type {
    if form.even { Type::Mono } else { Type::Body }
}

/// The line at the top stands in the margin, where the printer can reach.
fn head_top(form: &Form) -> f32 {
    (form.margins[0] * 0.7).max(form.edges[0])
}

fn foot_top(form: &Form, line: f32) -> f32 {
    form.height - (form.margins[2] * 0.63).max(form.edges[2]) - line
}

/// Where the text begins and ends.
fn room(form: &Form, line: f32) -> (f32, f32) {
    let gap = |margin: f32| (GAP * margin / (2.0 * crate::CM)).clamp(8.0, GAP);
    let top = match form.head {
        Some(_) => (head_top(form) + line + gap(form.margins[0])).max(form.margins[0]),
        None => form.margins[0],
    };
    let bottom = form.height - form.margins[2];
    let bottom = match form.foot {
        true => bottom.min(foot_top(form, line) - gap(form.margins[2]) / 2.0),
        false => bottom,
    };
    (top, bottom)
}

/// The same text without signs that no paper has. Every letter stays at its byte.
fn clean(text: &str) -> String {
    let is_bad = |byte: u8| (byte < b' ' && byte != b'\t') || byte == 0x7f;
    if !text.bytes().any(is_bad) {
        return text.to_owned();
    }
    let good = |letter: char| match letter {
        letter if letter.is_ascii() && is_bad(letter as u8) => ' ',
        letter => letter,
    };
    text.chars().map(good).collect()
}

/// Puts these lines on a page: how far from the left, where the first one is from the top, and how high each of them is.
fn runs_of(
    (layout, text): (&TextLayout, &Arc<str>),
    lines: std::ops::Range<usize>,
    (left, top, high): (f32, f32, f32),
    runs: &mut Vec<Run>,
) {
    let stands = layout.baseline() as f32 / PARTS;
    let shown = layout.parley().lines().enumerate();
    for (at, line) in shown.skip(lines.start).take(lines.len()) {
        let baseline = top + (at - lines.start) as f32 * high + stands;
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyphs) = item else {
                continue;
            };
            let run = glyphs.run();
            // A letter that is joined with others says all of them.
            let mut said: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
            for cluster in run.clusters() {
                match said.last_mut() {
                    Some((range, _)) if cluster.is_ligature_continuation() => {
                        range.end = cluster.text_range().end;
                    }
                    _ => said.push((cluster.text_range(), cluster.glyphs().count())),
                }
            }
            if run.is_rtl() {
                said.reverse();
            }
            let mut said = said.into_iter().flat_map(|(range, glyphs)| {
                let nothing = range.end..range.end;
                (0..glyphs).map(move |at| match at {
                    0 => range.clone(),
                    _ => nothing.clone(),
                })
            });
            let letters = glyphs.positioned_glyphs().map(|glyph| Letter {
                glyph: glyph.id,
                x: left + glyph.x / PARTS,
                y: baseline + (glyph.y - glyphs.baseline()) / PARTS,
                said: said.next().unwrap_or(0..0),
            });
            runs.push(Run {
                letters: letters.collect(),
                font: run.font().clone(),
                coords: bytemuck::cast_slice(run.normalized_coords()).to_vec(),
                size: run.font_size() / PARTS,
                text: text.clone(),
            });
        }
    }
}
