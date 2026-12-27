//! The wallpapers that come with Doma, drawn from the look, and pictures from files.

use crate::pages::appearance::{Gallery, Thumbnail};
use doma_look::{LookPlace, Picture, WALLPAPERS};
use image::imageops::FilterType;
use image::{ImageReader, Limits};
use std::path::Path;
use std::sync::Arc;

/// A picture that needs more memory than this isn't a wallpaper.
const MEMORY: u64 = 512 * 1024 * 1024;

pub struct Look(pub LookPlace);

impl Gallery for Look {
    fn names(&self) -> &'static [&'static str] {
        WALLPAPERS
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
        assert!(gallery.small("nothing", 10, 10).is_none());
    }
}
