//! Letters in a grid, each in a cell as wide as every other: what a terminal shows.
//!
//! A full window has thousands of cells and can be different in every picture. So this doesn't lay out text. Each letter is
//! drawn once and kept, a row is only made again when something in it is different, and only the cells that differ are
//! painted.

mod boxes;
mod letters;

use std::{fmt, sync::Arc};

use crate::{
    control::{Control, px},
    draw::{DrawCx, Op},
    geometry::{Point, Rect, Size},
    look::{Color, Look},
};
pub(crate) use letters::{CellLetters, RowPicture, StampPixels};

/// What is in one cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    /// A space shows nothing. What belongs on top of it, such as an accent, is in [`CellRow::joined`].
    pub sign: char,
    pub ink: Color,
    pub ground: Color,
    /// The color of the line below it.
    pub rule: Color,
    pub form: CellForm,
}

/// How a cell looks besides its colors.
#[derive(Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct CellForm(u16);

impl CellForm {
    pub const BOLD: CellForm = CellForm(1);
    pub const ITALIC: CellForm = CellForm(1 << 1);
    pub const STRIKE: CellForm = CellForm(1 << 2);
    /// The letter takes this cell and the next one.
    pub const WIDE: CellForm = CellForm(1 << 3);
    /// The second half of a wide letter.
    pub const REST: CellForm = CellForm(1 << 4);
    /// More belongs to it, see [`CellRow::joined`].
    pub const JOINED: CellForm = CellForm(1 << 5);
    pub const LINE: CellForm = CellForm(1 << 8);
    pub const DOUBLE_LINE: CellForm = CellForm(2 << 8);
    pub const WAVE: CellForm = CellForm(3 << 8);
    pub const DOTS: CellForm = CellForm(4 << 8);
    pub const DASHES: CellForm = CellForm(5 << 8);
    const LINES: u16 = 7 << 8;

    pub fn has(self, other: CellForm) -> bool {
        self.0 & other.0 == other.0
    }

    /// The kind of line below it, of which there can be only one.
    fn line(self) -> CellForm {
        CellForm(self.0 & CellForm::LINES)
    }

    /// Bold and italic, as a number below 4.
    fn face(self) -> usize {
        usize::from(self.0 & 3)
    }
}

impl std::ops::BitOr for CellForm {
    type Output = CellForm;
    fn bitor(self, other: CellForm) -> CellForm {
        CellForm(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for CellForm {
    fn bitor_assign(&mut self, other: CellForm) {
        self.0 |= other.0;
    }
}

impl fmt::Debug for CellForm {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "CellForm({:#x})", self.0)
    }
}

/// One row of cells. It is kept as long as nothing in it is different, so hand out the same one again.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct CellRow {
    pub cells: Vec<Cell>,
    /// Whole letters of cells that have more than one sign, with their columns from left to right.
    pub joined: Vec<(u16, Box<str>)>,
}

impl CellRow {
    fn joined(&self, column: usize) -> Option<&str> {
        let at = self
            .joined
            .binary_search_by_key(&column, |(own, _)| usize::from(*own));
        Some(&self.joined[at.ok()?].1)
    }

    /// Its letters, without the space at the end.
    pub fn text(&self) -> String {
        let mut text = String::with_capacity(self.cells.len());
        for (column, cell) in self.cells.iter().enumerate() {
            match self
                .joined(column)
                .filter(|_| cell.form.has(CellForm::JOINED))
            {
                Some(whole) => text.push_str(whole),
                None if cell.form.has(CellForm::REST) => {}
                None => text.push(cell.sign),
            }
        }
        text.truncate(text.trim_end().len());
        text
    }
}

/// How large a cell is, in pixels. A whole number of them, so that all letters look the same.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CellSize {
    pub wide: i32,
    pub high: i32,
    /// From the top of the cell to the line that its letter stands on.
    base: i32,
    /// How thick lines are.
    rule: i32,
    /// The size of the font. It fits the width of a cell, and is a little larger or smaller than asked for.
    letter: f32,
}

impl CellSize {
    /// For letters of this size, in logical pixels.
    pub fn new(letter: f32, look: &Look, scale: f32) -> CellSize {
        let sizes = &look.size.terminal;
        let wide = (letter * scale * sizes.wide).round().max(2.0);
        let fitting = wide / sizes.wide;
        CellSize {
            wide: wide as i32,
            high: (fitting * sizes.high).round() as i32,
            base: (fitting * sizes.line).round() as i32,
            rule: px(sizes.rule * letter / sizes.letter, scale),
            letter: fitting,
        }
    }
}

/// Rows of cells below each other. It is as high as its rows and as wide as its place.
#[derive(Debug, PartialEq)]
pub struct Cells {
    pub rows: Vec<Arc<CellRow>>,
    pub size: CellSize,
    /// From the left edge to the first cell, in pixels.
    pub left: i32,
    /// Beside the cells.
    pub ground: Color,
    /// On top, such as the cursor. In pixels from the first cell.
    pub over: Vec<(Rect, Color)>,
}

impl Cells {
    /// How high it is, in pixels.
    pub fn height(&self) -> i32 {
        self.rows.len() as i32 * self.size.high
    }
}

/// The rows of the last picture.
#[derive(Default)]
struct Rows(Vec<Arc<RowPicture>>);

impl Control for Cells {
    fn measure(&self, _: &crate::View, _: crate::Space, _: &mut crate::MeasureCx) -> Size {
        Size::new(0, self.height())
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let old = std::mem::take(&mut cx.state::<Rows>().0);
        let place = letters::Place {
            size: self.size,
            width: rect.width,
            left: self.left,
            ground: self.ground,
        };
        // Most rows are where they were, or all of them moved as far as the first one that did.
        let mut moved = 0;
        let mut new = Vec::with_capacity(self.rows.len());
        for (at, row) in self.rows.iter().enumerate() {
            let same = |old: &&Arc<RowPicture>| old.is_of(row, &place);
            let known = old
                .get(at)
                .filter(same)
                .or_else(|| old.get(at + moved).filter(same));
            let known = known.cloned().or_else(|| {
                let from = old.iter().position(|old| same(&old))?;
                moved = from.saturating_sub(at);
                Some(old[from].clone())
            });
            let picture = known.unwrap_or_else(|| cx.texts.draw_row(row, &place, cx.look));
            cx.push(Op::Cells {
                row: picture.clone(),
                at: Point::new(rect.x, rect.y + at as i32 * self.size.high),
            });
            new.push(picture);
        }
        cx.state::<Rows>().0 = new;
        for (over, color) in &self.over {
            cx.fill(over.translate(rect.x + self.left, rect.y), *color);
        }
    }
}

/// What these rows say, a line for each, for whoever reads the window without seeing it.
pub fn text_of(rows: &[Arc<CellRow>]) -> String {
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.text());
        text.push('\n');
    }
    text.truncate(text.trim_end().len());
    text
}
