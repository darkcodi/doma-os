//! The box that shows the windows while somebody goes through them with `Alt+Tab`: their icons in a row, and below them the
//! title of the chosen one.

use std::sync::Arc;

use doma_look::{Paint, Part, State, Type};
use doma_toolkit::{self as toolkit, Op, TextSpec, px, surface};

use super::{icons::Icons, pen::Pen, style::Style};
use crate::{
    thirdparty::icon::Icon,
    wm::{Point, Rect, Size, WindowId},
};

/// One window in the box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub window: WindowId,
    /// `explorer`, or the app ID of a third-party app.
    pub app: Arc<str>,
    pub title: Arc<str>,
    /// The icon that the window brought.
    pub icon: Option<Arc<Icon>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchBox {
    pub entries: Vec<Entry>,
    /// The chosen one.
    pub at: usize,
    /// Its corner on the desktop.
    pub corner: Point,
    pub size: Size,
    columns: usize,
    rows: usize,
    /// Of one icon with the room around it, and around all of them.
    cell: i32,
    padding: i32,
}

impl SwitchBox {
    pub(super) fn new(entries: Vec<Entry>, at: usize, style: &Style) -> SwitchBox {
        let sizes = &style.look.size.switcher;
        let whole = |size: f32| size.round() as i32;
        let count = entries.len().max(1);
        let columns = count.min(sizes.columns as usize).max(1);
        let rows = count.div_ceil(columns).min(sizes.rows as usize).max(1);
        // The title needs some room, also below a single icon.
        let wide = columns.max(sizes.columns_least as usize) as i32;
        let cell = whole(sizes.cell);
        let around = 2 * whole(sizes.padding);
        SwitchBox {
            entries,
            at,
            corner: Point::default(),
            size: Size::new(
                wide * cell + around,
                rows as i32 * cell + whole(sizes.gap) + whole(sizes.words) + around,
            ),
            columns,
            rows,
            cell: cell.max(1),
            padding: whole(sizes.padding),
        }
    }

    /// Puts it into the middle of a display.
    pub fn place(&mut self, display: Rect) {
        self.corner = Point::new(
            display.x + (display.width - self.size.width) / 2,
            display.y + (display.height - self.size.height) / 2,
        );
    }

    /// Where it is on the desktop.
    pub fn area(&self) -> Rect {
        Rect::at(self.corner, self.size)
    }

    /// The window whose icon is here.
    pub fn window_at(&self, at: Point) -> Option<WindowId> {
        let left = self.corner.x + (self.size.width - self.columns as i32 * self.cell) / 2;
        let (x, y) = (at.x - left, at.y - self.corner.y - self.padding);
        if x < 0 || y < 0 {
            return None;
        }
        let (column, row) = ((x / self.cell) as usize, (y / self.cell) as usize);
        if column >= self.columns || row >= self.rows {
            return None;
        }
        let index = self.shown().start + row * self.columns + column;
        let entry = self.shown().contains(&index).then(|| &self.entries[index]);
        entry.map(|entry| entry.window)
    }

    /// The windows that show. There can be more than fit, and then the chosen one is in the last row.
    fn shown(&self) -> std::ops::Range<usize> {
        let first = (self.at / self.columns + 1).saturating_sub(self.rows) * self.columns;
        first..self.entries.len().min(first + self.rows * self.columns)
    }

    pub(super) fn draw(
        &self,
        style: &Style,
        icons: &mut Icons,
        scale: f32,
        pen: &mut Pen,
    ) -> (toolkit::Size, Vec<Op>) {
        let edge = |logical: i32| (logical as f32 * scale).round() as i32;
        let look = &style.look;
        let sizes = &look.size.switcher;
        let (cell, padding) = (self.cell, self.padding);
        let size = toolkit::Size::new(edge(self.size.width), edge(self.size.height));
        let mut ops = Vec::new();
        let whole = toolkit::Rect::from_size(size);
        let ground = look.surface(Part::Window, State::Rest);
        surface(ground, whole, scale, &mut ops);

        let left = (self.size.width - self.columns as i32 * cell) / 2;
        for (place, index) in self.shown().enumerate() {
            let x = left + (place % self.columns) as i32 * cell;
            let y = padding + (place / self.columns) as i32 * cell;
            let area = toolkit::Rect::from_edges(edge(x), edge(y), edge(x + cell), edge(y + cell));
            if index == self.at {
                let line = px(sizes.line, scale);
                let mut fill = |rect, color| ops.push(Op::Fill { rect, color });
                fill(area, look.color(Paint::Select));
                fill(area.inset(line), look.color(Paint::Face));
            }
            let entry = &self.entries[index];
            let picture = icons.of(&entry.app, entry.icon.as_deref(), scale);
            let icon = toolkit::Size::new(picture.width as i32, picture.height as i32);
            ops.push(Op::Picture {
                picture,
                rect: area.centered(icon),
                opacity: 1.0,
            });
        }

        let end = self.size.height - padding;
        let field = toolkit::Rect::from_edges(
            edge(padding),
            edge(end - sizes.words.round() as i32),
            edge(self.size.width - padding),
            edge(end),
        );
        surface(
            look.surface(Part::StatusPanel, State::Rest),
            field,
            scale,
            &mut ops,
        );
        if let Some(entry) = self.entries.get(self.at) {
            let room = field.width - 2 * px(sizes.words_side, scale);
            let words = TextSpec::new(entry.title.clone(), Type::Control).within(room.max(1));
            let text = pen.text(&words, scale);
            let at = field.centered(text.size());
            ops.push(Op::Text {
                text,
                at: at.origin(),
                ink: look.color(Paint::Ink),
                tones: Vec::new(),
            });
        }
        (size, ops)
    }
}
