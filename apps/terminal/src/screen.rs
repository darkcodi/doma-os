//! The part of a tab that shows: from the cells of the emulation to those that are drawn.

use std::{ops::Range, sync::Arc};

use alacritty_terminal::{
    Term,
    grid::Dimensions,
    index::{Column, Line, Point},
    selection::SelectionRange,
    term::{
        TermMode,
        cell::{Cell as Said, Flags},
        search::Match,
    },
    vte::ansi::CursorShape,
};
use doma_toolkit::{Cell, CellForm, CellRow, Color};

use crate::{
    colors::{Palette, mixed},
    settings::Shape,
};

/// What is on top of what the program has written.
#[derive(Debug, Default)]
pub struct Over<'a> {
    pub selected: Option<SelectionRange>,
    /// What was searched for, from the top to the bottom.
    pub found: &'a [Match],
    pub found_now: Option<Match>,
    /// The link under the pointer, from its first cell to its last one.
    pub link: Option<Match>,
    /// What an input method hasn't finished.
    pub unfinished: &'a str,
}

/// How the cursor shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cursor {
    Block,
    Bar,
    Line,
    /// The window doesn't have the keyboard.
    Frame,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// Which row, counted from the oldest line that is kept, and which column.
    pub cursor: Option<(usize, usize, Cursor)>,
    pub mode: TermMode,
    pub ground: Color,
    pub ink: Color,
}

/// Whether the window has the keyboard, and whether a cursor that blinks is there right now.
#[derive(Debug, Clone, Copy)]
pub struct Light {
    pub front: bool,
    pub lit: bool,
}

/// Makes the rows from one to another, counted from the oldest line that is kept. Those that are as before are the same ones
/// again, also if they moved.
pub fn rows<T>(
    term: &Term<T>,
    which: Range<usize>,
    palette: &Palette,
    over: &Over,
    light: Light,
    old: &[Arc<CellRow>],
) -> (Vec<Arc<CellRow>>, Shown) {
    let history = term.history_size();
    let usual = palette.usual(term.colors());
    let cursor = cursor(term, light);
    let mut moved = 0;
    let mut rows = Vec::with_capacity(which.len());
    for (at, number) in which.enumerate() {
        let line = Line(number as i32 - history as i32);
        let mut row = row(term, line, palette, usual, over);
        if let Some((_, column, shape)) = cursor.filter(|(row, ..)| *row == number) {
            write_over(&mut row, column, over.unfinished, usual);
            if shape == Cursor::Block && over.unfinished.is_empty() {
                invert(&mut row, column, usual);
            }
        }
        let same = |old: &&Arc<CellRow>| ***old == row;
        let known = old
            .get(at)
            .filter(same)
            .or_else(|| old.get(at + moved).filter(same));
        let known = known.cloned().or_else(|| {
            let from = old.iter().position(|old| same(&old))?;
            moved = from.saturating_sub(at);
            Some(old[from].clone())
        });
        rows.push(known.unwrap_or_else(|| Arc::new(row)));
    }
    let shown = Shown {
        cursor,
        mode: *term.mode(),
        ground: usual.1,
        ink: usual.0,
    };
    (rows, shown)
}

fn cursor<T>(term: &Term<T>, light: Light) -> Option<(usize, usize, Cursor)> {
    let style = term.cursor_style();
    if !term.mode().contains(TermMode::SHOW_CURSOR) || light.front && style.blinking && !light.lit {
        return None;
    }
    let shape = match style.shape {
        _ if !light.front => Cursor::Frame,
        CursorShape::Block => Cursor::Block,
        CursorShape::Beam => Cursor::Bar,
        CursorShape::Underline => Cursor::Line,
        CursorShape::HollowBlock => Cursor::Frame,
        CursorShape::Hidden => return None,
    };
    let mut at = term.grid().cursor.point;
    if term.grid()[at].flags.contains(Flags::WIDE_CHAR_SPACER) {
        at.column = Column(at.column.saturating_sub(1));
    }
    let row = term.history_size() + usize::try_from(at.line.0).ok()?;
    Some((row, at.column.0, shape))
}

fn row<T>(
    term: &Term<T>,
    line: Line,
    palette: &Palette,
    usual: (Color, Color),
    over: &Over,
) -> CellRow {
    let set = term.colors();
    let from = &term.grid()[line];
    let mut row = CellRow {
        cells: Vec::with_capacity(term.columns()),
        joined: Vec::new(),
    };
    let touches = |found: &Match| found.start().line <= line && line <= found.end().line;
    let found: Vec<&Match> = over.found.iter().filter(|found| touches(found)).collect();
    let now = over.found_now.as_ref().filter(|found| touches(found));
    let link = over.link.as_ref().filter(|link| touches(link));
    let selected = over
        .selected
        .filter(|range| range.start.line <= line && line <= range.end.line);
    // Most cells look like the one before.
    let mut last: Option<(&Said, (Color, Color, Color))> = None;
    for column in 0..term.columns() {
        let said = &from[Column(column)];
        let at = Point::new(line, Column(column));
        let same = last.filter(|(last, _)| {
            (last.fg, last.bg, last.flags) == (said.fg, said.bg, said.flags)
                && last.extra.is_none()
                && said.extra.is_none()
        });
        let (mut ink, mut ground, mut rule) =
            same.map_or_else(|| colors(said, palette, usual, set), |(_, colors)| colors);
        last = Some((said, (ink, ground, rule)));
        let mut form = form(said.flags);
        if now.is_some_and(|found| found.contains(&at)) {
            (ink, rule, ground) = (palette.found_ink, palette.found_ink, palette.found_now);
        } else if found.iter().any(|found| found.contains(&at)) {
            (ink, rule, ground) = (palette.found_ink, palette.found_ink, palette.found);
        }
        if selected.is_some_and(|range| range.contains(at)) {
            (ink, rule, ground) = (palette.select_ink, palette.select_ink, palette.select);
        }
        if link.is_some_and(|link| link.contains(&at)) {
            form |= CellForm::LINE;
            rule = ink;
        }
        let mut sign = said.c;
        if said.flags.contains(Flags::HIDDEN) || sign == '\t' {
            sign = ' ';
        } else if let Some(parts) = said.zerowidth().filter(|parts| !parts.is_empty()) {
            form |= CellForm::JOINED;
            let whole: String = std::iter::once(sign).chain(parts.iter().copied()).collect();
            row.joined.push((column as u16, whole.into()));
        }
        row.cells.push(Cell {
            sign,
            ink,
            ground,
            rule,
            form,
        });
    }
    row
}

fn colors(
    said: &Said,
    palette: &Palette,
    usual: (Color, Color),
    set: &alacritty_terminal::term::color::Colors,
) -> (Color, Color, Color) {
    let mut ground = palette.behind(said.bg, usual.1, set);
    let mut ink = palette.ink(said.fg, ground, usual, set);
    if said.flags.contains(Flags::DIM) {
        ink = mixed(ink, ground, 0.4);
    }
    if said.flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut ink, &mut ground);
    }
    let rule = said
        .underline_color()
        .map_or(ink, |own| palette.ink(own, ground, usual, set));
    (ink, ground, rule)
}

fn form(flags: Flags) -> CellForm {
    let mut form = CellForm::default();
    for (flag, own) in [
        (Flags::BOLD, CellForm::BOLD),
        (Flags::ITALIC, CellForm::ITALIC),
        (Flags::STRIKEOUT, CellForm::STRIKE),
        (Flags::WIDE_CHAR, CellForm::WIDE),
        (Flags::WIDE_CHAR_SPACER, CellForm::REST),
        (Flags::UNDERLINE, CellForm::LINE),
        (Flags::DOUBLE_UNDERLINE, CellForm::DOUBLE_LINE),
        (Flags::UNDERCURL, CellForm::WAVE),
        (Flags::DOTTED_UNDERLINE, CellForm::DOTS),
        (Flags::DASHED_UNDERLINE, CellForm::DASHES),
    ] {
        if flags.contains(flag) {
            form |= own;
        }
    }
    form
}

fn invert(row: &mut CellRow, column: usize, (ink, _): (Color, Color)) {
    let wide = row
        .cells
        .get(column)
        .is_some_and(|cell| cell.form.has(CellForm::WIDE));
    for cell in row
        .cells
        .iter_mut()
        .skip(column)
        .take(1 + usize::from(wide))
    {
        // On something as dark as the cursor itself, it would be lost.
        let own = if cell.ground.contrast(ink) < 1.5 {
            cell.ink
        } else {
            ink
        };
        (cell.ink, cell.rule, cell.ground) = (cell.ground, cell.ground, own);
    }
}

/// Puts what an input method hasn't finished where the cursor is. It has a line below it, and isn't on the screen yet.
fn write_over(row: &mut CellRow, column: usize, text: &str, (ink, ground): (Color, Color)) {
    let mut at = column;
    for sign in text.chars() {
        let wide = unicode_width::UnicodeWidthChar::width(sign).unwrap_or(0);
        if wide == 0 || at + wide > row.cells.len() {
            continue;
        }
        let first = if wide == 2 {
            CellForm::WIDE
        } else {
            CellForm::default()
        };
        for (part, form) in [first, CellForm::REST].into_iter().take(wide).enumerate() {
            row.cells[at + part] = Cell {
                sign: if part == 0 { sign } else { ' ' },
                ink,
                ground,
                rule: ink,
                form: form | CellForm::LINE,
            };
        }
        at += wide;
    }
    if at > column {
        row.joined
            .retain(|(own, _)| !(column..at).contains(&usize::from(*own)));
    }
}

impl From<Shape> for CursorShape {
    fn from(shape: Shape) -> CursorShape {
        match shape {
            Shape::Block => CursorShape::Block,
            Shape::Bar => CursorShape::Beam,
            Shape::Line => CursorShape::Underline,
        }
    }
}

/// The colors that programs hear of when they ask.
pub fn answers(
    palette: Palette,
) -> Box<dyn Fn(usize) -> alacritty_terminal::vte::ansi::Rgb + Send> {
    Box::new(move |index| palette.answer(index))
}
