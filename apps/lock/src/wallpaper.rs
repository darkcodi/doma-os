//! The wallpaper, drawn for exactly one display.
//!
//! Decoding and scaling takes a moment on a large display, so it belongs beside the interface. Until it is there, the display
//! shows the color of the desk.

use doma_look::LookPlace;
use doma_profile::Fit;
use doma_toolkit::Picture;
use image::imageops::{self, FilterType};
use image::{ImageReader, Limits, Rgba, RgbaImage};
use std::path::{Path, PathBuf};

/// The name of the wallpaper that comes with Doma, for a computer where nobody has chosen one.
const DEFAULT: &str = "default";
/// No display has more pixels to a side.
const WIDEST: u32 = 32_768;
const MOST_MEMORY: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wallpaper {
    pub file: Option<PathBuf>,
    pub fit: Fit,
}

impl Wallpaper {
    /// Draws it for a display of this many pixels. A file that can't be read gives way to the one that comes with Doma.
    pub fn draw(&self, place: &LookPlace, width: u32, height: u32) -> Option<Picture> {
        let (width, height) = (width.clamp(1, WIDEST), height.clamp(1, WIDEST));
        self.file
            .as_deref()
            .and_then(|file| {
                read(file)
                    .inspect_err(|e| {
                        tracing::warn!("The wallpaper {} can't be shown: {e}", file.display());
                    })
                    .ok()
            })
            .map(|image| {
                let desk = doma_look::Look::built_in().color(doma_look::Paint::Desk);
                let desk = Rgba([desk.r, desk.g, desk.b, 255]);
                picture(&arrange(image, self.fit, width, height, desk))
            })
            .or_else(|| place.wallpaper(DEFAULT, width, height))
    }
}

fn read(file: &Path) -> image::ImageResult<RgbaImage> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(WIDEST);
    limits.max_image_height = Some(WIDEST);
    limits.max_alloc = Some(MOST_MEMORY);
    let mut reader = ImageReader::open(file)?.with_guessed_format()?;
    reader.limits(limits);
    Ok(reader.decode()?.into_rgba8())
}

fn arrange(image: RgbaImage, fit: Fit, width: u32, height: u32, desk: Rgba<u8>) -> RgbaImage {
    if image.dimensions() == (width, height) {
        return image;
    }
    let (own_width, own_height) = image.dimensions();
    if own_width == 0 || own_height == 0 {
        return RgbaImage::from_pixel(width, height, desk);
    }
    let across = f64::from(width) / f64::from(own_width);
    let down = f64::from(height) / f64::from(own_height);
    let size = |by: f64| {
        let side = |own: u32| (f64::from(own) * by).round().max(1.0) as u32;
        (side(own_width), side(own_height))
    };
    match fit {
        Fit::Stretch => scale(&image, width, height),
        Fit::Fill => {
            // Only the part that shows is scaled.
            let by = across.max(down);
            let part = |side: u32, own: u32| ((f64::from(side) / by).round() as u32).clamp(1, own);
            let (wide, high) = (part(width, own_width), part(height, own_height));
            let (x, y) = ((own_width - wide) / 2, (own_height - high) / 2);
            let part = imageops::crop_imm(&image, x, y, wide, high).to_image();
            scale(&part, width, height)
        }
        Fit::Fit => {
            let (wide, high) = size(across.min(down));
            middle(&scale(&image, wide, high), width, height, desk)
        }
        Fit::Center => middle(&image, width, height, desk),
        Fit::Tile => {
            let mut whole = RgbaImage::from_pixel(width, height, desk);
            imageops::tile(&mut whole, &image);
            whole
        }
    }
}

fn scale(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    imageops::resize(image, width, height, FilterType::Triangle)
}

fn middle(image: &RgbaImage, width: u32, height: u32, desk: Rgba<u8>) -> RgbaImage {
    let mut whole = RgbaImage::from_pixel(width, height, desk);
    let x = (i64::from(width) - i64::from(image.width())) / 2;
    let y = (i64::from(height) - i64::from(image.height())) / 2;
    imageops::overlay(&mut whole, image, x, y);
    whole
}

/// A wallpaper hides everything behind it. Where the file is transparent, it is black.
fn picture(image: &RgbaImage) -> Picture {
    let part = |color: u8, alpha: u8| ((u16::from(color) * u16::from(alpha) + 127) / 255) as u8;
    Picture {
        width: image.width(),
        height: image.height(),
        pixels: image
            .pixels()
            .map(|&Rgba([r, g, b, a])| [part(r, a), part(g, a), part(b, a), 255])
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba<u8> = Rgba([200, 0, 0, 255]);
    const BLUE: Rgba<u8> = Rgba([0, 0, 200, 255]);
    const DESK: Rgba<u8> = Rgba([1, 2, 3, 255]);

    /// Red at the left, blue at the right.
    fn halves(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, _| if x < width / 2 { RED } else { BLUE })
    }

    fn corners(fit: Fit) -> [Rgba<u8>; 2] {
        let whole = arrange(halves(40, 20), fit, 20, 20, DESK);
        assert_eq!(whole.dimensions(), (20, 20));
        [*whole.get_pixel(0, 0), *whole.get_pixel(19, 10)]
    }

    #[test]
    fn every_way_to_fit_covers_the_display() {
        assert_eq!(corners(Fit::Fill), [RED, BLUE]);
        assert_eq!(corners(Fit::Stretch), [RED, BLUE]);
        assert_eq!(corners(Fit::Fit), [DESK, BLUE]);
        assert_eq!(corners(Fit::Center), [RED, BLUE]);
        let tiled = arrange(halves(4, 4), Fit::Tile, 10, 10, DESK);
        assert_eq!(
            (*tiled.get_pixel(0, 9), *tiled.get_pixel(6, 9)),
            (RED, BLUE)
        );
    }

    #[test]
    fn a_small_picture_in_the_middle_leaves_the_desk() {
        let whole = arrange(halves(4, 4), Fit::Center, 10, 10, DESK);
        assert_eq!(*whole.get_pixel(0, 0), DESK);
        assert_eq!(*whole.get_pixel(3, 3), RED);
    }

    #[test]
    fn a_file_that_is_no_picture_gives_way_to_the_default() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("wallpaper.png");
        std::fs::write(&file, "not a picture").unwrap();
        let wallpaper = Wallpaper {
            file: Some(file.clone()),
            fit: Fit::Fill,
        };
        let place = LookPlace::find();
        let picture = wallpaper.draw(&place, 64, 40).unwrap();
        assert_eq!((picture.width, picture.height), (64, 40));

        halves(64, 40).save(&file).unwrap();
        let picture = wallpaper.draw(&place, 32, 20).unwrap();
        assert_eq!(picture.pixels[0], [200, 0, 0, 255]);
    }
}
