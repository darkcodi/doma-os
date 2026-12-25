//! The wallpaper as it shows on the pictures of the screens.

use std::path::{Component, Path};

use doma_look::LookPlace;
use doma_toolkit::Picture;
use image::{ImageReader, imageops::FilterType};

/// Enough for the largest picture of a screen at twice the size.
const WIDTH: u32 = 320;
const HEIGHT: u32 = 200;

/// A picture from the profile in small. Without one, the wallpaper that every desktop starts with.
pub fn small(profile: &Path, file: Option<&str>) -> Option<Picture> {
    let Some(file) = file else {
        return LookPlace::find().wallpaper("default", WIDTH, HEIGHT);
    };
    // The profile service only takes names inside the profile. A file can also have been edited by hand.
    let path = Path::new(file);
    let inside = |part: Component| matches!(part, Component::Normal(_) | Component::CurDir);
    if !path.components().all(inside) {
        return None;
    }
    let read = ImageReader::open(profile.join(path)).ok()?;
    let picture = read.with_guessed_format().ok()?.decode().ok()?;
    // It fills the screen, and what is too much is cut off by the view.
    let small = picture
        .resize_to_fill(WIDTH, HEIGHT, FilterType::Triangle)
        .into_rgba8();
    let pixels = small.pixels().map(|pixel| {
        let [r, g, b, a] = pixel.0;
        let times = |color: u8| (u16::from(color) * u16::from(a) / 255) as u8;
        [times(r), times(g), times(b), a]
    });
    Some(Picture {
        width: WIDTH,
        height: HEIGHT,
        pixels: pixels.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_the_profile_gets_small() {
        let folder = tempfile::tempdir().expect("a folder");
        let red = image::RgbImage::from_pixel(700, 300, image::Rgb([200, 0, 0]));
        red.save(folder.path().join("red.png")).expect("a picture");
        let picture = small(folder.path(), Some("red.png")).expect("a picture");
        assert_eq!((picture.width, picture.height), (WIDTH, HEIGHT));
        assert_eq!(picture.pixels[77], [200, 0, 0, 255]);
    }

    #[test]
    fn what_isnt_a_picture_of_the_profile_shows_nothing() {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::write(folder.path().join("broken.jpg"), "no picture").expect("a file");
        for file in ["broken.jpg", "gone.jpg", "../../etc/passwd", "/etc/passwd"] {
            assert!(small(folder.path(), Some(file)).is_none(), "{file}");
        }
        assert!(small(folder.path(), None).is_some());
    }
}
