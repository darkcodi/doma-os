//! The wallpapers that come with Doma, drawn from the look, and pictures from files.

use crate::pages::appearance::{Gallery, Thumbnail};
use doma_look::{LookPlace, Picture, WALLPAPERS};
use image::imageops::FilterType;
use image::{DynamicImage, RgbaImage};
use std::path::Path;
use std::sync::Arc;

pub struct Look(pub LookPlace);

impl Gallery for Look {
    fn names(&self) -> &'static [&'static str] {
        WALLPAPERS
    }

    fn small(&self, name: &str, width: u32, height: u32) -> Option<Thumbnail> {
        self.0.wallpaper(name, width, height).map(Arc::new)
    }

    fn read(&self, file: &Path, width: u32, height: u32) -> Option<Thumbnail> {
        // Enough for both sides, whichever way it lies. Then the middle of it.
        let small = doma_pictures::small(file, width.max(height) * 3).ok()?;
        let picture = RgbaImage::from_raw(small.width, small.height, small.pixels.concat())?;
        let picture = DynamicImage::from(picture);
        let picture = picture.resize_to_fill(width, height, FilterType::Triangle);
        let pixels = picture.into_rgba8().pixels().map(|pixel| pixel.0).collect();
        Some(Arc::new(Picture {
            width,
            height,
            pixels,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What reads the pictures of these tests, started by them.
    #[test]
    fn reads_pictures() {
        doma_picture_reader::testing::reader();
    }

    #[test]
    fn what_isnt_a_picture_is_left_out() {
        doma_picture_reader::testing::read_here("gallery::tests::reads_pictures");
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
        let file = folder.path().join("wide.png");
        image::RgbImage::new(90, 30).save(&file).unwrap();
        let small = gallery.read(&file, 20, 10).unwrap();
        assert_eq!((small.width, small.height), (20, 10));
    }
}
