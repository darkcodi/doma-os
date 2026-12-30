//! The only code that draws formatted mail. Runs after the helper drops its
//! rights. Use Doma's own text engine, built-in fonts and decoded pixels.

use super::{
    Images, Pane,
    body::{self, Block, Slot},
};
use doma_look::{Icons, LookPlace};
use doma_toolkit::{
    Canvas, Drawn, IconState, Look, Op, Paint, Painter, Point, Rect, Region, Size, TextAlign,
    TextEngine, TextSpec, Type, px, resize,
};
use std::sync::Arc;

struct Page {
    look: &'static Look,
    engine: TextEngine,
    icons: Icons,
    ops: Vec<Op>,
    width: i32,
    scale: f32,
    y: i32,
}

impl Page {
    fn text(&mut self, spec: &TextSpec, at: Point, color: Paint) -> i32 {
        let text = self.engine.layout(spec, self.look, self.scale);
        let height = text.size().height;
        self.ops.push(Op::Text {
            text,
            at,
            ink: self.look.color(color),
            tones: [Paint::Link, Paint::InkSoft]
                .map(|paint| (paint, self.look.color(paint)))
                .to_vec(),
        });
        height
    }

    fn fits(&self, bottom: i32) -> Option<()> {
        (bottom <= super::HEIGHT as i32
            && self.width as usize * bottom as usize * 4 <= super::OUTPUT)
            .then_some(())
    }

    fn image(&mut self, slot: &Slot, images: &Images, left: i32, space: i32) -> Option<i32> {
        let gap = px(self.look.size.unit, self.scale);
        let picture = images.get(&slot.url);
        // An image's natural width is in CSS pixels. Cap any enlargement
        // at the display scale, independent of sender-supplied dimensions.
        let natural = picture.map_or(space, |p| px(p.width as f32, self.scale));
        let width = slot.width.unwrap_or(natural).clamp(1, space.min(natural));
        let x = left
            + match slot.align {
                TextAlign::Start => 0,
                TextAlign::Center => (space - width) / 2,
                TextAlign::End => space - width,
            };
        if let Some(picture) = picture {
            let height = (picture.height as i32 * width / picture.width as i32).max(1);
            // Check the output budget before allocating enlarged pixels.
            self.fits(self.y + height)?;
            let size = Size::new(width, height);
            let scaled = if width == picture.width as i32 {
                picture.clone()
            } else {
                resize(picture, size)
            };
            self.ops.push(Op::Picture {
                picture: Arc::new(scaled),
                rect: Rect::new(x, self.y, width, height),
                opacity: 1.0,
            });
            return Some(height);
        }
        let side = self.look.size.icon_small;
        let icon = px(side, self.scale);
        let height = px(self.look.text(Type::Body).line, self.scale) * 3;
        self.ops.push(Op::Outline {
            rect: Rect::new(x, self.y, width, height),
            width: px(1., self.scale),
            radius: 0.0,
            color: self.look.color(Paint::Face),
        });
        if width >= icon + 2 * gap {
            self.ops.push(Op::Picture {
                picture: self
                    .icons
                    .icon("image", side, self.scale, IconState::default()),
                rect: Rect::new(x + gap, self.y + gap, icon, icon),
                opacity: 1.0,
            });
        }
        let text_width = width - 3 * gap - icon;
        if !slot.alt.is_empty() && text_width >= icon {
            let spec = TextSpec::new(slot.alt.as_str(), Type::Body).within(text_width);
            self.text(
                &spec,
                Point::new(x + icon + 2 * gap, self.y + gap),
                Paint::InkSoft,
            );
        }
        Some(height)
    }

    fn compose(&mut self, blocks: Vec<Block>, images: &Images) -> Option<()> {
        let gap = px(self.look.size.unit, self.scale) * 2;
        let mut blocks = blocks.into_iter().peekable();
        while let Some(block) = blocks.next() {
            if self.y > 0 {
                self.y += gap;
            }
            self.y += match block {
                Block::Words(text) => {
                    self.text(&text.wrapped(self.width), Point::new(0, self.y), Paint::Ink)
                }
                Block::Image(slot) => {
                    let row = slot.row;
                    let mut slots = vec![slot];
                    // A table row of pictures keeps its columns. Long rows
                    // wrap before a column is too small for a picture.
                    while row.is_some()
                        && slots.len() < (self.width / (gap * 8)).max(1) as usize
                        && matches!(blocks.peek(), Some(Block::Image(next)) if next.row == row)
                    {
                        let Some(Block::Image(next)) = blocks.next() else {
                            unreachable!()
                        };
                        slots.push(next);
                    }
                    let column = (self.width + gap) / slots.len() as i32;
                    let mut height = 0;
                    for (i, slot) in slots.iter().enumerate() {
                        let left = i as i32 * column;
                        height = height.max(self.image(slot, images, left, column - gap)?);
                    }
                    height
                }
            };
            self.fits(self.y)?;
        }
        Some(())
    }
}

pub(super) fn draw(html: &str, pane: Pane, images: &Images) -> Option<Vec<u8>> {
    let Pane { width, scale } = pane;
    let look = Look::built_in();
    let place = LookPlace::built_in();
    let mut page = Page {
        look,
        engine: TextEngine::new(&place, look).ok()?,
        icons: Icons::new(look, &place),
        ops: Vec::new(),
        width: width as i32,
        scale,
        y: 0,
    };
    page.compose(body::blocks(html, pane)?, images)?;
    let height = page.y as u32;
    let count = width as usize * height as usize * 4;
    if height == 0 || count > super::OUTPUT {
        return None;
    }
    let mut ops = page.ops;
    ops.insert(
        0,
        Op::Fill {
            rect: Rect::new(0, 0, width as i32, height as i32),
            color: look.color(Paint::Doc),
        },
    );
    let size = Size::new(width as i32, height as i32);
    let whole = Rect::from_size(size);
    let mut pixels = vec![0; count];
    let list = [Drawn {
        key: 1,
        clip: whole,
        ops,
    }];
    let mut canvas = Canvas {
        pixels: &mut pixels,
        size,
    };
    let mut painter = Painter::repeatable();
    // Keep each region below the toolkit's parallel-paint threshold. This
    // process has no right to create threads, even for very tall mail.
    let lines = 512_000 / size.width;
    for top in (0..size.height).step_by(lines as usize) {
        let strip = Rect::new(0, top, size.width, lines.min(size.height - top));
        painter.paint(&list, &Region::of(strip), &mut canvas, true);
    }
    Some(pixels)
}
