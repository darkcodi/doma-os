//! The line that shows where a window goes if it is let go now. It looks like the one that a window was moved with in Windows
//! 2000: as wide as the edge of a window, and every other dot of it is dark.

use doma_look::{Color, Part, Picture, State};
use doma_toolkit::px;
use smithay::{backend::renderer::element::memory::MemoryRenderBuffer, utils::Point};

use super::{pen::buffer, style::Style};
use crate::{
    decor::Paint,
    wm::{Insets, Size},
};

/// The pictures for one size and scale.
pub(super) struct Outline {
    pub size: Size,
    pub scale: f32,
    /// How wide the line is, in pixels.
    line: i32,
    across: MemoryRenderBuffer,
    down: MemoryRenderBuffer,
}

impl Outline {
    pub fn new(style: &Style, size: Size, scale: f32) -> Outline {
        let surface = style.look.surface(Part::Outline, State::Rest);
        let ground = surface.fill.at(0.0);
        let tile = surface.pattern.tile(scale);
        let color = |x: usize, y: usize| {
            let dot = tile.as_ref().and_then(|tile| {
                let (width, height) = (tile.width as usize, tile.height as usize);
                let dot = tile.pixels.get(y % height * width + x % width)?;
                (dot[3] > 0).then_some(*dot)
            });
            dot.unwrap_or_else(|| Color::premultiplied(ground))
        };
        let cut = |width: i32, height: i32| {
            let (wide, high) = (width.max(1) as usize, height.max(1) as usize);
            buffer(&Picture {
                width: wide as u32,
                height: high as u32,
                pixels: (0..wide * high)
                    .map(|at| color(at % wide, at / wide))
                    .collect(),
            })
        };
        let line = px(style.size.frame as f32, scale).max(1);
        // Rounding can make it a pixel longer than this.
        let long = |side: i32| px(side as f32, scale) + 1;
        Outline {
            size,
            scale,
            line,
            across: cut(long(size.width), line),
            down: cut(line, long(size.height)),
        }
    }

    pub fn paint(&self) -> Vec<Paint> {
        let (width, height, line) = (self.size.width, self.size.height, self.line);
        let edge =
            |from: (i32, i32), to: (i32, i32), beyond, picture: &MemoryRenderBuffer, skip| {
                Paint::Edge {
                    from: from.into(),
                    to: to.into(),
                    beyond,
                    picture: picture.clone(),
                    skip: Point::new(0, skip),
                }
            };
        let end = (width, height);
        vec![
            edge(
                (0, 0),
                (width, 0),
                Insets::new(0, 0, 0, line),
                &self.across,
                0,
            ),
            edge(
                (0, height),
                end,
                Insets::new(0, line, 0, 0),
                &self.across,
                0,
            ),
            edge(
                (0, 0),
                (0, height),
                Insets::new(0, -line, line, -line),
                &self.down,
                line,
            ),
            edge(
                (width, 0),
                end,
                Insets::new(line, -line, 0, -line),
                &self.down,
                line,
            ),
        ]
    }
}
