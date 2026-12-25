//! The wallpapers that come with Doma, drawn from the look, and pictures from files.

use crate::pages::appearance::{Gallery, Thumbnail};
use doma_look::{LookPlace, Picture, WALLPAPERS};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ImageReader, Limits, RgbImage};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

/// Large enough for the largest display that Doma knows, in the shape that most displays have.
const FULL: (u32, u32) = (5120, 2880);
/// Few enough losses that nobody finds them in flat colors.
const QUALITY: u8 = 92;
/// A picture that needs more memory than this isn't a wallpaper.
const MEMORY: u64 = 512 * 1024 * 1024;

pub struct Look(pub LookPlace);

impl Gallery for Look {
    fn names(&self) -> &'static [&'static str] {
        WALLPAPERS
    }

    fn draw(&self, name: &str, to: &Path) -> Result<(), String> {
        let (width, height) = FULL;
        let picture = self
            .0
            .wallpaper(name, width, height)
            .ok_or_else(|| "This picture is missing from Doma.".to_owned())?;
        let failed = |why: &dyn std::fmt::Display| format!("The picture can't be saved: {why}");
        // A wallpaper has no holes, so the opacity goes.
        let bytes = picture.pixels.iter().flat_map(|[r, g, b, _]| [*r, *g, *b]);
        let picture = RgbImage::from_raw(width, height, bytes.collect())
            .ok_or_else(|| failed(&"it has the wrong size"))?;
        let mut file = BufWriter::new(File::create(to).map_err(|e| failed(&e))?);
        JpegEncoder::new_with_quality(&mut file, QUALITY)
            .encode_image(&picture)
            .map_err(|e| failed(&e))?;
        file.flush().map_err(|e| failed(&e))
    }

    fn small(&self, name: &str, width: u32, height: u32) -> Option<Thumbnail> {
        self.0.wallpaper(name, width, height).map(Arc::new)
    }

    fn read(&self, file: &Path, width: u32, height: u32) -> Option<Thumbnail> {
        let mut reader = ImageReader::open(file).ok()?.with_guessed_format().ok()?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(MEMORY);
        reader.limits(limits);
        let picture = reader.decode().ok()?;
        let picture = picture
            .resize_to_fill(width, height, FilterType::Triangle)
            .into_rgba8();
        let pixels = picture.pixels().map(|pixel| {
            let [r, g, b, a] = pixel.0;
            let times = |color: u8| (u16::from(color) * u16::from(a) / 255) as u8;
            [times(r), times(g), times(b), a]
        });
        Some(Arc::new(Picture {
            width: picture.width(),
            height: picture.height(),
            pixels: pixels.collect(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wallpaper_becomes_a_file_and_can_be_read_again() {
        let folder = tempfile::tempdir().unwrap();
        let gallery = Look(LookPlace::built_in());
        let file = folder.path().join("harbor.jpg");
        gallery.draw("harbor", &file).unwrap();
        let size = std::fs::metadata(&file).unwrap().len();
        assert!(size < 10_000_000, "a Git host would complain: {size}");
        assert_eq!(image::image_dimensions(&file).unwrap(), FULL);
        let from_file = gallery.read(&file, 218, 136).unwrap();
        let drawn = gallery.small("harbor", 218, 136).unwrap();
        assert_eq!((from_file.width, from_file.height), (218, 136));
        // The same picture, up to what the JPEG loses and how edges are smoothed.
        let far = |a: [u8; 4], b: [u8; 4]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| u32::from(a.abs_diff(b)))
                .sum::<u32>()
        };
        let apart: u32 = from_file
            .pixels
            .iter()
            .zip(drawn.pixels.iter())
            .map(|(a, b)| far(*a, *b))
            .sum();
        assert!(apart / (218 * 136) < 48, "{}", apart / (218 * 136));
        // The same file every time, so that a profile doesn't gain a second copy.
        let again = folder.path().join("again.jpg");
        gallery.draw("harbor", &again).unwrap();
        assert_eq!(
            std::fs::read(&file).unwrap(),
            std::fs::read(&again).unwrap()
        );
    }

    #[test]
    fn what_isnt_a_picture_is_left_out() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("fake.jpg");
        std::fs::write(&file, "not a picture").unwrap();
        let gallery = Look(LookPlace::built_in());
        assert!(gallery.read(&file, 10, 10).is_none());
        assert!(
            gallery
                .read(&folder.path().join("gone.jpg"), 10, 10)
                .is_none()
        );
        assert!(
            gallery
                .draw("nothing", &folder.path().join("x.jpg"))
                .is_err()
        );
    }
}
