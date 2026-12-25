//! The frame of a window with its shadow, cut into pieces that suit a window of any size.
//!
//! Along its edges a frame looks the same everywhere. So each edge is painted once, longer than most windows, and each
//! corner once. All windows share them, and moving or resizing one paints nothing. The stripes around a preview go on
//! around its corners: they repeat after a few pixels, and the size of the window says where in between they are.

use std::collections::HashMap;

use doma_look::{Look, Part, Pattern, State, Surface};
use doma_toolkit::{Op, Point as Dot, Rect, Size, px, surface};
use smithay::{backend::renderer::element::memory::MemoryRenderBuffer, utils::Point};

use super::pen::Pen;
use crate::{decor::Paint, wm::Insets};

/// About how long the piece of an edge is, in pixels. Longer windows get several.
const LONG: i32 = 1024;

/// Farther than any shadow reaches.
const FAR: i32 = 4096;

/// More corners than a few windows need. A preview that is resized leaves some behind.
const MANY_CORNERS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Idle,
    Front,
    /// Around somebody else's desktop. The window draws the bar on top itself.
    Preview,
}

impl Kind {
    fn parts(self) -> (Part, Part) {
        match self {
            Kind::Idle => (Part::Frame, Part::Well),
            Kind::Front => (Part::FrameFront, Part::WellFront),
            Kind::Preview => (Part::FramePreview, Part::WellPreview),
        }
    }

    /// How wide the frame is, in pixels of the screen: a line, the frame, and the line of the well around the content.
    pub fn insets(self, look: &Look, scale: f32) -> Insets {
        let line = px(look.size.window.border, scale);
        let well = px(look.size.window.well, scale);
        match self {
            Kind::Preview => {
                let side = line + px(look.size.preview.frame, scale) + well;
                Insets::new(side, line, side, side)
            }
            _ => {
                let side = line + px(look.size.window.frame, scale) + well;
                Insets::new(side, side, side, side)
            }
        }
    }

    /// How much of the content, from the top, still looks like a part of the frame. The well begins below it.
    fn bar(self, look: &Look, scale: f32) -> i32 {
        match self {
            Kind::Preview => px(look.size.preview.bar, scale),
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Side {
    Start,
    End,
}

/// The frame of one kind at one scale.
pub(super) struct Skin {
    kind: Kind,
    scale: f32,
    /// The frame itself.
    insets: Insets,
    /// The frame and its shadow.
    whole: Insets,
    /// How far from the corner of the content an edge doesn't look like the rest yet.
    bend: i32,
    /// After this many pixels the pattern repeats.
    period: i32,
    /// How long the pieces of an edge are.
    long: i32,
    top: MemoryRenderBuffer,
    bottom: MemoryRenderBuffer,
    left: MemoryRenderBuffer,
    right: MemoryRenderBuffer,
    corners: HashMap<(Side, Side, i32), MemoryRenderBuffer>,
}

impl Skin {
    pub fn new(kind: Kind, look: &Look, scale: f32, pen: &mut Pen) -> Skin {
        let (frame, _) = kind.parts();
        let frame = look.surface(frame, State::Rest);
        let insets = kind.insets(look, scale);
        let shadow = shadow(frame, scale);
        let whole = Insets::new(
            insets.left + shadow.left,
            insets.top + shadow.top,
            insets.right + shadow.right,
            insets.bottom + shadow.bottom,
        );
        let shadows = (shadow.left.max(shadow.top)).max(shadow.right.max(shadow.bottom));
        let bend = shadows.max(kind.bar(look, scale)) + 1;
        let period = match frame.pattern {
            Pattern::None => 1,
            pattern => pattern
                .tile(scale)
                .map_or(1, |tile| tile.width.max(1) as i32),
        };
        let long = (LONG / period).max(1) * period;
        // A little more than a piece: the pattern may start later, and rounding can make a window a pixel longer.
        let strip = long + period + 2;
        let mut cut = |size: Size, content: Rect, stripes: Dot| {
            let ops = ops(kind, look, scale, content, stripes);
            pen.paint(size, ops)
        };
        // Counted from the corner of each strip, the content begins at `-bend` along the edge.
        let across = |y| Rect::new(-bend, y, FAR, FAR);
        let along = |x| Rect::new(x, -bend, FAR, FAR);
        // Only one end of the content is where it should be. The other one is far away, and nobody sees it.
        Skin {
            top: cut(
                Size::new(strip, whole.top),
                across(whole.top),
                Dot::new(-bend, whole.top),
            ),
            bottom: cut(
                Size::new(strip, whole.bottom),
                across(-FAR),
                Dot::new(-bend, 0),
            ),
            left: cut(
                Size::new(whole.left, strip),
                along(whole.left),
                Dot::new(whole.left, -bend),
            ),
            right: cut(
                Size::new(whole.right, strip),
                along(-FAR),
                Dot::new(0, -bend),
            ),
            kind,
            scale,
            insets,
            whole,
            bend,
            period,
            long,
            corners: HashMap::new(),
        }
    }

    /// The frame without its shadow, in pixels of the screen.
    pub fn insets(&self) -> Insets {
        self.insets
    }

    /// The frame around content of this size, which is in logical pixels.
    pub fn around(
        &mut self,
        size: crate::wm::Size,
        look: &Look,
        pen: &mut Pen,
        paints: &mut Vec<Paint>,
    ) {
        let (width, height) = (
            px(size.width as f32, self.scale),
            px(size.height as f32, self.scale),
        );
        let (right, below) = (Point::new(size.width, 0), Point::new(0, size.height));
        let whole = self.whole;
        // The corners of a small window share its edges.
        let (bend_x, bend_y) = (
            self.bend.min((width + 1) / 2),
            self.bend.min((height + 1) / 2),
        );
        for x in [Side::Start, Side::End] {
            for y in [Side::Start, Side::End] {
                let mut at = Point::default();
                let mut beyond = Insets::new(whole.left, whole.top, bend_x, bend_y);
                let mut skip = Point::default();
                let mut phase = 0;
                if x == Side::End {
                    at += right;
                    (beyond.left, beyond.right) = (bend_x, whole.right);
                    skip.x = self.bend - bend_x;
                    phase += width;
                }
                if y == Side::End {
                    at += below;
                    (beyond.top, beyond.bottom) = (bend_y, whole.bottom);
                    skip.y = self.bend - bend_y;
                    phase += height;
                }
                let phase = phase % self.period;
                paints.push(Paint::Edge {
                    from: at,
                    to: at,
                    beyond,
                    picture: self.corner(x, y, phase, look, pen),
                    skip,
                });
            }
        }
        let corner = Point::default();
        let flat = |before, after| Insets::new(before, whole.top, after, 0);
        self.pieces(width, bend_x, |piece| {
            paints.push(Paint::Edge {
                from: corner,
                to: if piece.last { right } else { corner },
                beyond: flat(piece.before, piece.after),
                picture: self.top.clone(),
                skip: Point::default(),
            })
        });
        self.pieces(width, bend_x, |piece| {
            paints.push(Paint::Edge {
                from: below,
                to: if piece.last { below + right } else { below },
                beyond: Insets::new(piece.before, 0, piece.after, whole.bottom),
                picture: self.bottom.clone(),
                skip: Point::new(height % self.period, 0),
            })
        });
        self.pieces(height, bend_y, |piece| {
            paints.push(Paint::Edge {
                from: corner,
                to: if piece.last { below } else { corner },
                beyond: Insets::new(whole.left, piece.before, 0, piece.after),
                picture: self.left.clone(),
                skip: Point::default(),
            })
        });
        self.pieces(height, bend_y, |piece| {
            paints.push(Paint::Edge {
                from: right,
                to: if piece.last { right + below } else { right },
                beyond: Insets::new(0, piece.before, whole.right, piece.after),
                picture: self.right.clone(),
                skip: Point::new(0, width % self.period),
            })
        });
    }

    /// Divides an edge between its corners. The last piece keeps to the far corner, however the length was rounded.
    fn pieces(&self, length: i32, bend: i32, mut each: impl FnMut(Piece)) {
        let edge = (length - 2 * bend).max(0);
        let count = (edge + self.long - 1) / self.long;
        for at in 0..count {
            let last = at + 1 == count;
            let before = -(bend + at * self.long);
            each(Piece {
                before,
                after: if last { -bend } else { self.long - before },
                last,
            });
        }
    }

    fn corner(
        &mut self,
        x: Side,
        y: Side,
        phase: i32,
        look: &Look,
        pen: &mut Pen,
    ) -> MemoryRenderBuffer {
        if self.corners.len() > MANY_CORNERS {
            self.corners.clear();
        }
        let (kind, scale, whole, bend) = (self.kind, self.scale, self.whole, self.bend);
        self.corners
            .entry((x, y, phase))
            .or_insert_with(|| {
                // Where the corner of the content is in the picture, and to which side the content lies.
                let (left, width) = match x {
                    Side::Start => (whole.left, whole.left + bend),
                    Side::End => (bend - FAR, bend + whole.right),
                };
                let (top, height) = match y {
                    Side::Start => (whole.top, whole.top + bend),
                    Side::End => (bend - FAR, bend + whole.bottom),
                };
                // The stripes start at the first corner of the content, however far away that is.
                let stripes = Dot::new(
                    if x == Side::End { bend } else { left } - phase,
                    if y == Side::End { bend } else { top },
                );
                let content = Rect::new(left, top, FAR, FAR);
                let ops = ops(kind, look, scale, content, stripes);
                pen.paint(Size::new(width, height), ops)
            })
            .clone()
    }
}

struct Piece {
    /// How far before its two points the piece begins, and how far behind them it ends. Negative: later, and earlier.
    before: i32,
    after: i32,
    /// It reaches from the first point to the second. The others only know the first.
    last: bool,
}

/// How far a shadow reaches out of the box it belongs to.
fn shadow(frame: &Surface, scale: f32) -> Insets {
    let sample = Rect::new(0, 0, FAR, FAR);
    let mut ops = Vec::new();
    surface(frame, sample, scale, &mut ops);
    let around = ops.iter().fold(sample, |all, op| all.union(op.bounds()));
    Insets::new(
        -around.x,
        -around.y,
        around.right() - FAR,
        around.bottom() - FAR,
    )
}

/// The frame around content that is here, in pixels, with stripes that start at `stripes`.
fn ops(kind: Kind, look: &Look, scale: f32, content: Rect, stripes: Dot) -> Vec<Op> {
    let (frame, well) = kind.parts();
    let insets = kind.insets(look, scale);
    let line = px(look.size.window.well, scale);
    let mut ops = Vec::new();
    let around = content.inset_by(-insets.left, -insets.top, -insets.right, -insets.bottom);
    surface(look.surface(frame, State::Rest), around, scale, &mut ops);
    for op in &mut ops {
        if let Op::Tile { origin, .. } = op {
            *origin = stripes;
        }
    }
    let mut well = look.surface(well, State::Rest).clone();
    let mut inside = content.inset(-line);
    if kind == Kind::Preview {
        // The window draws the bar, and the line below it.
        well.border.top = None;
        inside = content.inset_by(-line, kind.bar(look, scale), -line, -line);
    }
    surface(&well, inside, scale, &mut ops);
    ops
}
