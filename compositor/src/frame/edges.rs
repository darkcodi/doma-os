//! The four edges of a window and its corners, as pictures that suit a window of any size.
//!
//! Along an edge, a frame looks the same everywhere. So each edge is painted once, longer than most windows, and each corner
//! once. All windows share them, and moving or resizing one paints nothing.

use doma_look::{Color, Part, Picture, State, Surface};
use doma_toolkit::px;
use smithay::{
    backend::renderer::element::memory::MemoryRenderBuffer,
    utils::{Logical, Point},
};

use super::{
    pen::buffer,
    style::{Sizes, Style},
};
use crate::{decor::Paint, wm::Insets};

/// How long the piece of an edge is, in pixels. Longer windows get several.
const LONG: i32 = 1024;

/// Room around the content of a window, in pixels of a screen with this scale. The title is a part of it.
pub(super) fn insets(size: &Sizes, maximized: bool, scale: f32) -> Insets {
    let title = px(size.title as f32, scale) + px(size.below as f32, scale);
    let side = if maximized {
        0
    } else {
        px(size.frame as f32, scale)
    };
    Insets::new(side, side + title, side, side)
}

/// The frame at one scale.
pub(super) struct Edges {
    scale: f32,
    insets: Insets,
    top: MemoryRenderBuffer,
    bottom: MemoryRenderBuffer,
    left: MemoryRenderBuffer,
    right: MemoryRenderBuffer,
    /// Upper left, upper right, lower left, lower right.
    corners: [MemoryRenderBuffer; 4],
}

impl Edges {
    pub fn new(style: &Style, scale: f32) -> Edges {
        let side = px(style.size.frame as f32, scale);
        let window = style.look.surface(Part::Frame, State::Rest);
        let line = px(1.0, scale);
        // Large enough that no two edges meet in the piece that is cut out.
        const FAR: i32 = LONG + 100;
        let cut = |x: i32, y: i32, width: i32, height: i32| {
            let pixels = (0..width * height)
                .map(|at| pixel(window, x + at % width, y + at / width, FAR, line).premultiplied());
            buffer(&Picture {
                width: width as u32,
                height: height as u32,
                pixels: pixels.collect(),
            })
        };
        let end = FAR - side;
        Edges {
            scale,
            insets: insets(&style.size, false, scale),
            top: cut(50, 0, LONG, side),
            bottom: cut(50, end, LONG, side),
            left: cut(0, 50, side, LONG),
            right: cut(end, 50, side, LONG),
            corners: [(0, 0), (end, 0), (0, end), (end, end)].map(|(x, y)| cut(x, y, side, side)),
        }
    }

    /// The frame around content of this size, which is in logical pixels.
    pub fn around(&self, size: crate::wm::Size, paints: &mut Vec<Paint>) {
        let around = self.insets;
        let side = around.left;
        let title = around.top - side;
        let (right, below) = (Point::new(size.width, 0), Point::new(0, size.height));
        let start = Point::default();
        let mut add = |from: Point<i32, Logical>, to, beyond, picture: &MemoryRenderBuffer| {
            paints.push(Paint::Edge {
                from,
                to,
                beyond,
                picture: picture.clone(),
                skip: Point::default(),
            });
        };
        let above = |left, right| Insets::new(left, around.top, right, -title);
        let under = |left, right| Insets::new(left, 0, right, side);
        add(start, start, above(side, 0), &self.corners[0]);
        add(right, right, above(0, side), &self.corners[1]);
        add(below, below, under(side, 0), &self.corners[2]);
        let end = right + below;
        add(end, end, under(0, side), &self.corners[3]);
        self.pieces(size.width, 0, |before, after, last| {
            let to = if last { right } else { start };
            add(start, to, above(before, after), &self.top);
        });
        self.pieces(size.width, 0, |before, after, last| {
            let to = if last { end } else { below };
            add(below, to, under(before, after), &self.bottom);
        });
        self.pieces(size.height, title, |before, after, last| {
            let beside = Insets::new(side, before, 0, after);
            add(start, if last { below } else { start }, beside, &self.left);
        });
        self.pieces(size.height, title, |before, after, last| {
            let beside = Insets::new(0, before, side, after);
            add(right, if last { end } else { right }, beside, &self.right);
        });
    }

    /// Divides an edge that begins `early` pixels before the content. Each piece hears how far before the first corner of the
    /// content it begins, and how far behind it or, the last one, behind the second corner it ends.
    fn pieces(&self, length: i32, early: i32, mut each: impl FnMut(i32, i32, bool)) {
        // Rounding can make a window a pixel longer than this.
        let whole = px(length as f32, self.scale) + early + 1;
        let count = (whole + LONG - 1) / LONG;
        for at in 0..count {
            let before = early - at * LONG;
            let last = at + 1 == count;
            each(before, if last { 0 } else { LONG - before }, last);
        }
    }
}

/// One pixel of a box of `size` × `size` pixels with the edges of a window. The lower right edge goes over the upper left one.
fn pixel(window: &Surface, x: i32, y: i32, size: i32, line: i32) -> Color {
    let near = x.min(y);
    let far = size - 1 - x.max(y);
    let color = match (far, near) {
        _ if far < line => window.border.bottom,
        _ if near < line => window.border.top,
        _ if far < 2 * line => window.inner.bottom,
        _ if near < 2 * line => window.inner.top,
        _ => None,
    };
    color.unwrap_or_else(|| window.fill.at(0.0))
}
