use crate::Pixels;
use std::fmt;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

/// A picture in physical pixels.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Row by row: red, green, blue, opacity. The first three are multiplied with the last.
    pub pixels: Pixels,
}

impl Picture {
    /// Draws an SVG in exactly this size. For drawings that only one app has: what several show is in `assets`, and [`Icons`]
    /// draws it. `None` if it isn't one.
    ///
    /// [`Icons`]: crate::Icons
    pub fn from_svg(svg: &str, width: u32, height: u32) -> Option<Picture> {
        let drawing = Drawing::read(svg, None).ok()?;
        let (w, h) = drawing.size();
        let scale = (width as f32 / w, height as f32 / h);
        drawing.draw(width, height, scale, (0.0, 0.0))
    }

    /// The same as bytes, four per pixel.
    pub fn bytes(&self) -> &[u8] {
        self.pixels.as_flattened()
    }

    /// The same picture, with its pixels in a file without a name instead of in the memory of this program. For one as large
    /// as a display that is shown for hours, such as a wallpaper. It writes to the disk, so not where a window would wait.
    pub fn on_disk(self) -> Picture {
        Picture {
            pixels: self.pixels.on_disk(),
            ..self
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        self.pixels[(y * self.width + x) as usize]
    }

    /// Changes every pixel, for example to make it paler.
    pub(crate) fn map(mut self, change: impl Fn([u8; 4]) -> [u8; 4]) -> Picture {
        self.pixels.iter_mut().for_each(|p| *p = change(*p));
        self
    }
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture({} × {})", self.width, self.height)
    }
}

/// An SVG file, read and ready to be drawn.
pub(crate) struct Drawing(usvg::Tree);

impl Drawing {
    /// `style` is CSS that wins over what the file says.
    pub fn read(svg: &str, style: Option<String>) -> Result<Drawing, usvg::Error> {
        let options = usvg::Options {
            style_sheet: style,
            ..Default::default()
        };
        usvg::Tree::from_str(svg, &options, &usvg::Resolvers::default()).map(Drawing)
    }

    /// Its own size, in units.
    pub fn size(&self) -> (f32, f32) {
        (self.0.size().width(), self.0.size().height())
    }

    /// Draws it in a picture of this size. `scale` is pixels per unit, and `(x, y)` where its corner goes.
    pub fn draw(
        &self,
        width: u32,
        height: u32,
        scale: (f32, f32),
        (x, y): (f32, f32),
    ) -> Option<Picture> {
        let mut canvas = Pixmap::new(width, height)?;
        resvg::render(
            &self.0,
            Transform::from_row(scale.0, 0.0, 0.0, scale.1, x, y),
            &mut canvas.as_mut(),
        );
        let (pixels, _) = canvas.data().as_chunks::<4>();
        Some(Picture {
            width,
            height,
            pixels: pixels.to_vec().into(),
        })
    }
}

/// Draws an SVG so that it fills the whole picture. What sticks out is cut off evenly.
pub(crate) fn fill(svg: &str, width: u32, height: u32) -> Option<Picture> {
    let drawing = Drawing::read(svg, None).ok()?;
    let (w, h) = drawing.size();
    let scale = (width as f32 / w).max(height as f32 / h);
    let corner = (
        (width as f32 - w * scale) / 2.0,
        (height as f32 - h * scale) / 2.0,
    );
    drawing.draw(width, height, (scale, scale), corner)
}
