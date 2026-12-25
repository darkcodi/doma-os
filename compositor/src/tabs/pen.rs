//! Turns what the look says into pictures for the compositor, with the drawing and text code of the apps.

use doma_look::{Icons, Look, LookPlace, Picture};
use doma_toolkit::{Canvas, Drawn, Op, Painter, Rect, Region, Size, TextEngine, TextSpec};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    utils::Transform,
};

use super::Missing;

/// Texts are remembered, and forgotten again after this many pictures without them.
const ROUND: u32 = 64;

pub(super) struct Pen {
    painter: Painter,
    texts: TextEngine,
    icons: Icons,
    /// Every picture that was ever painted.
    pub painted: u64,
}

impl Pen {
    pub fn new(place: &LookPlace, look: &Look) -> Result<Pen, Missing> {
        Ok(Pen {
            painter: Painter::new(),
            texts: TextEngine::new(place, look)?,
            icons: Icons::new(look, place),
            painted: 0,
        })
    }

    /// The text on one line, cut at this width if there is one.
    pub fn text(&mut self, spec: &TextSpec, look: &Look, scale: f32) -> doma_toolkit::TextLayout {
        self.texts.layout(spec, look, scale)
    }

    /// The dots of the corner that resizes.
    pub fn grip(&mut self, look: &Look, scale: f32) -> Picture {
        let width = look.size.window.grip_mark;
        // It has colors of its own and ignores this one.
        let ink = look.color(doma_look::Paint::ShadeDeep);
        Picture::clone(&self.icons.glyph("grip", width, scale, ink))
    }

    /// Everything in `ops`, on a clear ground of this size.
    pub fn draw(&mut self, size: Size, ops: Vec<Op>) -> Picture {
        self.painted += 1;
        if self.painted.is_multiple_of(u64::from(ROUND)) {
            self.texts.next_round();
        }
        let size = Size::new(size.width.max(1), size.height.max(1));
        let mut pixels = vec![[0; 4]; (size.width * size.height) as usize];
        let area = Rect::from_size(size);
        let list = [Drawn {
            key: 0,
            clip: area,
            ops,
        }];
        let mut canvas = Canvas {
            pixels: pixels.as_flattened_mut(),
            size,
        };
        self.painter
            .paint(&list, &Region::of(area), &mut canvas, false);
        Picture {
            width: size.width as u32,
            height: size.height as u32,
            pixels: pixels.into(),
        }
    }

    /// The same, for the screen.
    pub fn paint(&mut self, size: Size, ops: Vec<Op>) -> MemoryRenderBuffer {
        buffer(&self.draw(size, ops))
    }
}

pub(super) fn buffer(picture: &Picture) -> MemoryRenderBuffer {
    MemoryRenderBuffer::from_slice(
        picture.bytes(),
        Fourcc::Abgr8888,
        (picture.width as i32, picture.height as i32),
        1,
        Transform::Normal,
        None,
    )
}
