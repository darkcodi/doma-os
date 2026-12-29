//! Pictures of the desktop, for tests and agents.
//!
//! A picture is drawn again from nothing into memory of its own, from the same list as the displays. So it is complete even
//! where windows cover each other, doesn't disturb what is on the screen, and can't show anything that [`crate::cover`]
//! hides. With the same windows and the same size it is the same, byte by byte.

use std::path::Path;

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, ExportMem, ImportAll, ImportMem, Offscreen, Renderer, RendererSuper,
            damage::OutputDamageTracker,
        },
    },
    utils::{Buffer, Logical, Physical, Rectangle, Size, Transform},
};

use crate::{
    options::LARGEST,
    scene::{Element, View},
    state::State,
    wm::WindowId,
};

/// These are the bytes R, G, B, A in memory.
const FORMAT: Fourcc = Fourcc::Abgr8888;

/// Red, green, blue and opacity of every pixel, row by row from the top left. A color isn't darkened by its opacity.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} × {})", self.width, self.height)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PictureError {
    #[error("There is no window with the ID {0}, or it can't be seen now.")]
    NoWindow(WindowId),
    #[error("There is no display called \"{0}\".")]
    NoDisplay(String),
    #[error("The screen is locked. Nothing behind the lock screen can be in a picture.")]
    Covered,
    #[error("A picture of {0} × {1} pixels is empty or too large.")]
    Size(i32, i32),
    #[error("The picture couldn't be drawn: {0}")]
    Draw(String),
    #[error("The compositor is busy drawing. Try again.")]
    Busy,
    #[error("The picture can't be saved as {path}: {source}")]
    Save {
        path: String,
        source: image::ImageError,
    },
}

impl Picture {
    /// The color of one pixel.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels.get(start..start + 4)?.try_into().ok()
    }

    /// As a PNG file, with nothing in it but the pixels. The same picture is always the same file.
    pub fn save(&self, path: &Path) -> Result<(), PictureError> {
        image::save_buffer_with_format(
            path,
            &self.pixels,
            self.width,
            self.height,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|source| PictureError::Save {
            path: path.display().to_string(),
            source,
        })
    }

    fn from_premultiplied(width: u32, height: u32, mut pixels: Vec<u8>) -> Self {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);
            if alpha == 0 {
                pixel.fill(0);
            } else if alpha < 255 {
                for color in &mut pixel[..3] {
                    *color = ((u32::from(*color) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        Picture {
            width,
            height,
            pixels,
        }
    }
}

impl State {
    /// Takes a picture of a view. The next three make the usual ones.
    pub fn picture(&mut self, view: &View) -> Result<Picture, PictureError> {
        if view.only.is_some() && self.is_covered() {
            return Err(PictureError::Covered);
        }
        let mut backend = self.backend.take().ok_or(PictureError::Busy)?;
        let picture = backend.picture(self, view);
        self.put_back(backend);
        picture
    }

    /// Everything a display shows. `cursor` adds the pointer.
    pub fn view_of_display(&self, name: &str, cursor: bool) -> Result<View, PictureError> {
        let output = self
            .displays
            .named(name)
            .ok_or_else(|| PictureError::NoDisplay(name.into()))?;
        Ok(View {
            cursor,
            ..View::of(output)
        })
    }

    /// A part of the desktop, at the scale of the display that shows most of it.
    pub fn view_of_area(&self, area: Rectangle<i32, Logical>, cursor: bool) -> View {
        let scale = self
            .displays
            .showing(area)
            .map_or(1.0, |output| output.current_scale().fractional_scale());
        View {
            area,
            scale,
            cursor,
            only: None,
            local: false,
        }
    }

    /// One window with its title bar, frame and popups, also where others cover it. Everything else is transparent.
    pub fn view_of_window(&self, id: WindowId) -> Result<View, PictureError> {
        if self.is_covered() {
            return Err(PictureError::Covered);
        }
        let shown = self
            .shown_windows()
            .into_iter()
            .find(|shown| shown.id == id)
            .ok_or(PictureError::NoWindow(id))?;
        let whole = shown.whole;
        let item = crate::scene::Item::Window(Box::new(shown));
        let area = item.popups().into_iter().fold(whole, |area, (popup, at)| {
            area.merge(smithay::desktop::utils::bbox_from_surface_tree(
                popup.wl_surface(),
                at,
            ))
        });
        Ok(View {
            only: Some(id),
            ..self.view_of_area(area, false)
        })
    }
}

/// Draws a view into memory. This is what a backend answers [`Backend::picture`] with. `T` is what its renderer draws into
/// when that isn't a display.
///
/// [`Backend::picture`]: crate::backend::Backend::picture
pub fn take<R, T>(state: &mut State, renderer: &mut R, view: &View) -> Result<Picture, PictureError>
where
    R: Renderer + ImportAll + ImportMem + ExportMem + Offscreen<T> + Bind<T>,
    <R as RendererSuper>::TextureId: Clone + Send + 'static,
{
    let failed = |error: R::Error| PictureError::Draw(error.to_string());
    let size: Size<i32, Physical> = view
        .area
        .size
        .to_f64()
        .to_physical(view.scale)
        .to_i32_round();
    let possible = 1..=LARGEST as i32;
    if !possible.contains(&size.w) || !possible.contains(&size.h) {
        return Err(PictureError::Size(size.w, size.h));
    }
    let elements: Vec<Element<R>> = state.elements(renderer, view);
    let behind = if view.only.is_some() {
        Color32F::TRANSPARENT
    } else {
        state.backdrop()
    };
    let buffer: Size<i32, Buffer> = (size.w, size.h).into();
    let mut target = renderer.create_buffer(FORMAT, buffer).map_err(failed)?;
    let mut framebuffer = renderer.bind(&mut target).map_err(failed)?;
    let mut tracker = OutputDamageTracker::new(size, view.scale, Transform::Normal);
    let sync = tracker
        .render_output(renderer, &mut framebuffer, 0, &elements, behind)
        .map_err(|error| PictureError::Draw(error.to_string()))?
        .sync;
    renderer.wait(&sync).map_err(failed)?;
    copy(renderer, &framebuffer, buffer)
}

/// Copies what was drawn.
pub(crate) fn copy<R: ExportMem>(
    renderer: &mut R,
    framebuffer: &R::Framebuffer<'_>,
    size: Size<i32, Buffer>,
) -> Result<Picture, PictureError> {
    let failed = |error: R::Error| PictureError::Draw(error.to_string());
    let copy = renderer
        .copy_framebuffer(framebuffer, Rectangle::from_size(size), FORMAT)
        .map_err(failed)?;
    // The first row is the top one with every renderer. `flipped` would only say how OpenGL counts.
    let bytes = renderer.map_texture(&copy).map_err(failed)?;

    let (width, height) = (size.w.max(0) as usize, size.h.max(0) as usize);
    let stride = bytes.len().checked_div(height).unwrap_or(0);
    if stride < width * 4 {
        return Err(PictureError::Draw("it came back incomplete".into()));
    }
    let mut pixels = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        pixels.extend_from_slice(&bytes[row * stride..][..width * 4]);
    }
    Ok(Picture::from_premultiplied(
        width as u32,
        height as u32,
        pixels,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_lose_their_opacity_again() {
        let picture =
            Picture::from_premultiplied(3, 1, vec![128, 64, 0, 128, 9, 9, 9, 0, 10, 20, 30, 255]);
        assert_eq!(picture.pixel(0, 0), Some([255, 128, 0, 128]));
        assert_eq!(picture.pixel(1, 0), Some([0, 0, 0, 0]));
        assert_eq!(picture.pixel(2, 0), Some([10, 20, 30, 255]));
        assert_eq!(picture.pixel(3, 0), None);
    }

    #[test]
    fn the_same_picture_is_the_same_file() {
        let folder = tempfile::tempdir().unwrap();
        let picture = Picture::from_premultiplied(2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]);
        let paths = ["one.png", "two.png"].map(|name| folder.path().join(name));
        for path in &paths {
            picture.save(path).unwrap();
        }
        assert_eq!(
            std::fs::read(&paths[0]).unwrap(),
            std::fs::read(&paths[1]).unwrap()
        );
        let missing = folder.path().join("no/folder.png");
        let error = picture.save(&missing).unwrap_err().to_string();
        assert!(error.contains("folder.png"), "{error}");
    }
}
