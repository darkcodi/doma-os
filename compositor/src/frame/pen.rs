//! Turns drawings into pictures for the compositor, with the drawing and text code of the apps.

use std::sync::Arc;

use doma_look::{Look, LookPlace, Picture};
use doma_toolkit::{
    Canvas, Drawn, Op, Painter, Rect, Region, Size, TextEngine, TextLayout, TextSpec,
};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    utils::Transform,
};

use super::Missing;

/// Texts are remembered, and forgotten again after this many pictures without them.
const ROUND: u64 = 64;

pub(super) struct Pen {
    look: Arc<Look>,
    painter: Painter,
    texts: TextEngine,
    /// Every picture that was ever painted.
    pub painted: u64,
}

impl Pen {
    pub fn new(place: &LookPlace, look: Arc<Look>) -> Result<Pen, Missing> {
        Ok(Pen {
            painter: Painter::new(),
            texts: TextEngine::new(place, &look)?,
            look,
            painted: 0,
        })
    }

    /// The text on one line, cut at its width if it has one.
    pub fn text(&mut self, spec: &TextSpec, scale: f32) -> TextLayout {
        self.texts.layout(spec, &self.look, scale)
    }

    /// Everything in `ops`, on a clear ground of this size.
    pub fn paint(&mut self, size: Size, ops: Vec<Op>) -> MemoryRenderBuffer {
        self.painted += 1;
        if self.painted.is_multiple_of(ROUND) {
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
        buffer(&Picture {
            width: size.width as u32,
            height: size.height as u32,
            pixels: pixels.into(),
        })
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
