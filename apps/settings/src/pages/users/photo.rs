//! A photo of your own: the middle of any picture, small.
//!
//! `doma-picture-reader` decodes the file, without any rights. What the profile gets is made from the pixels that come back,
//! so it has none of the notes that a phone writes into a photo.

use doma_look::Picture;
use doma_pictures::{small, whole};
use doma_profile::PHOTO_SIDE;
use image::imageops::{self, FilterType};
use image::{RgbImage, RgbaImage};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use tempfile::TempPath;

/// The longer side that is read at first. That is quick, and enough unless it is a panorama.
const LONG: u32 = PHOTO_SIDE * 4;
/// The most pixels of a panorama that are read. If it has more, the half has to do.
const MOST: u64 = 16_000_000;

/// The middle of a photo, the right way up and with nothing showing through. What is wrong with a file is said in words for
/// people.
pub fn read(file: &Path) -> Result<Arc<Picture>, String> {
    let words = |problem: doma_pictures::Problem| problem.to_string();
    let quick = small(file, LONG).map_err(words)?;
    if quick.width.min(quick.height) >= PHOTO_SIDE {
        return Ok(middle(&quick.pixels, (quick.width, quick.height)));
    }
    let whole = whole(file, MOST).map_err(words)?;
    let largest = whole.levels[0];
    let pixels = whole.pixels(&largest);
    Ok(middle(pixels, (largest.width, largest.height)))
}

/// The square in the middle. A small photo isn't made larger.
fn middle(pixels: &[[u8; 4]], (width, height): (u32, u32)) -> Arc<Picture> {
    let short = width.min(height);
    let (left, above) = ((width - short) / 2, (height - short) / 2);
    let row = |y: u32| {
        let from = (above + y) as usize * width as usize + left as usize;
        &pixels[from..from + short as usize]
    };
    let bytes = (0..short).flat_map(row).copied().flat_map(on_white);
    let square = RgbaImage::from_raw(short, short, bytes.collect()).unwrap_or_default();
    let side = short.min(PHOTO_SIDE);
    // Each new pixel is the middle of all that it covers.
    let square = imageops::resize(&square, side, side, FilterType::Triangle);
    Arc::new(Picture {
        width: side,
        height: side,
        pixels: square.pixels().map(|pixel| pixel.0).collect(),
    })
}

/// Nothing shows through a photo at the sign-in.
fn on_white([red, green, blue, clear]: [u8; 4]) -> [u8; 4] {
    let more = 255 - clear;
    let [red, green, blue] = [red, green, blue].map(|part| part.saturating_add(more));
    [red, green, blue, 255]
}

/// The file that goes into the profile. It is gone once nobody has its path any more.
pub fn write(photo: &Picture) -> Result<TempPath, String> {
    let plain = RgbImage::from_fn(photo.width, photo.height, |x, y| {
        let [red, green, blue, _] = photo.pixels[(y * photo.width + x) as usize];
        image::Rgb([red, green, blue])
    });
    let write = || -> std::io::Result<TempPath> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        plain
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(std::io::Error::other)?;
        let mut file = tempfile::Builder::new().suffix(".png").tempfile()?;
        file.write_all(&bytes.into_inner())?;
        Ok(file.into_temp_path())
    };
    write().map_err(|error| format!("The photo can't be written: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What reads the pictures of these tests, started by them.
    #[test]
    fn reads_pictures() {
        doma_picture_reader::testing::reader();
    }

    fn read_bytes(name: &str, bytes: &[u8]) -> Result<Arc<Picture>, String> {
        doma_picture_reader::testing::read_here("pages::users::photo::tests::reads_pictures");
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(name);
        std::fs::write(&file, bytes).unwrap();
        read(&file)
    }

    /// Red at the left, blue at the right, and green in the lower half of both.
    fn drawn(width: u32, height: u32) -> Vec<u8> {
        let image = RgbImage::from_fn(width, height, |x, y| {
            let green = if y * 2 >= height { 200 } else { 0 };
            match x * 2 < width {
                true => image::Rgb([250, green, 0]),
                false => image::Rgb([0, green, 250]),
            }
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    fn corners(photo: &Picture) -> [[u8; 3]; 4] {
        let (side, last) = (photo.width as usize, photo.pixels.len() - 1);
        [0, side - 1, last + 1 - side, last].map(|at| {
            let [red, green, blue, clear] = photo.pixels[at];
            assert_eq!(clear, 255);
            [red, green, blue]
        })
    }

    const ALL: [[u8; 3]; 4] = [[250, 0, 0], [0, 0, 250], [250, 200, 0], [0, 200, 250]];

    #[test]
    fn the_middle_is_small_and_has_no_notes() {
        // The usual one, one that was held upright, a panorama each way, a scan, and small ones.
        for (width, height, side) in [
            (1600, 1200, 256),
            (900, 1600, 256),
            (6000, 500, 256),
            (300, 5000, 256),
            (256, 256, 256),
            (4000, 60, 60),
            (20, 14, 14),
            (2, 2, 2),
        ] {
            let photo = read_bytes("photo.png", &drawn(width, height)).unwrap();
            assert_eq!((photo.width, photo.height), (side, side), "{width}");
            assert_eq!(corners(&photo), ALL, "{width} x {height}");
            let file = write(&photo).unwrap();
            let bytes = std::fs::read(&file).unwrap();
            assert_eq!(doma_profile::check_photo(&bytes), Ok(()));
            let path = file.to_path_buf();
            drop(file);
            assert!(!path.exists());
        }
        let one = read_bytes("one.png", &drawn(1, 1)).unwrap();
        assert_eq!((one.width, one.height), (1, 1));
    }

    /// A phone writes into a photo which way up it was held, and also when and where that was.
    #[test]
    fn a_photo_of_a_phone_stands_upright_and_keeps_no_notes() {
        let mut notes = b"II*\0\x08\0\0\0\x01\0".to_vec();
        // The upper side of what the camera saw is at the right.
        notes.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
        notes.extend(b"Vienna, 24 December");
        let left_is_red = image::load_from_memory(&drawn(1200, 800)).unwrap();
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95);
        image::ImageEncoder::set_exif_metadata(&mut encoder, notes).unwrap();
        encoder.encode_image(&left_is_red.to_rgb8()).unwrap();
        let has = |bytes: &[u8]| bytes.windows(6).any(|some| some == b"Vienna");
        assert!(has(&bytes));
        let photo = read_bytes("phone.jpg", &bytes).unwrap();
        let cut = std::fs::read(write(&photo).unwrap()).unwrap();
        assert!(!has(&cut) && doma_profile::check_photo(&cut).is_ok());
        // Red was at the left, and is above now, with the half that has green in it at the left.
        let [first, second, third, _] = corners(&photo);
        assert!(
            first[0] > 200 && first[1] > 150 && first[2] < 60,
            "{first:?}"
        );
        assert!(
            second[0] > 200 && second[1] < 60 && second[2] < 60,
            "{second:?}"
        );
        assert!(third[2] > 200 && third[0] < 60, "{third:?}");

        let data = "../../services/picture-reader/tests/data";
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join(data);
        for name in ["sea.heic", "sea.jxl", "turned.avif"] {
            let photo = read_bytes(name, &std::fs::read(data.join(name)).unwrap()).unwrap();
            let bytes = std::fs::read(write(&photo).unwrap()).unwrap();
            assert_eq!(doma_profile::check_photo(&bytes), Ok(()), "{name}");
        }
    }

    #[test]
    fn what_is_broken_says_so() {
        let whole = drawn(64, 64);
        for (name, bytes) in [
            ("broken.png", &whole[..whole.len() / 2]),
            ("text.jpg", b"not a photo"),
            ("empty.jpg", b""),
            ("key.heic", b"-----BEGIN OPENSSH PRIVATE KEY-----"),
        ] {
            let why = read_bytes(name, bytes).unwrap_err();
            assert!(why.ends_with('.'), "{name}: {why}");
        }
    }

    #[test]
    fn nothing_shows_through() {
        assert_eq!(on_white([0, 0, 0, 0]), [255; 4]);
        assert_eq!(on_white([10, 20, 30, 255]), [10, 20, 30, 255]);
        assert_eq!(on_white([100, 0, 0, 100]), [255, 155, 155, 255]);
    }
}
