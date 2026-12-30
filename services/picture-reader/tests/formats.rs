//! Every kind of file through the real program, and files that lie or break off.
//!
//! The AVIF, HEIC and JPEG XL files in `data` were made with `avifenc`, `heif-enc` and `cjxl` from a part of
//! `profiles/amber/assets/harbor.jpg`: 240 x 160 pixels, and `round` fades out to its corners.

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use doma_pictures::{Problem, Small, moving, small, testing::read_with, whole};
use image::{
    DynamicImage, ImageEncoder, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage,
    codecs::{gif::GifEncoder, jpeg::JpegEncoder, png::PngEncoder},
};

const RED: [u8; 3] = [200, 40, 30];
const BLUE: [u8; 3] = [20, 60, 190];

fn data(name: &str) -> PathBuf {
    read_with(env!("CARGO_BIN_EXE_doma-picture-reader").into(), Vec::new());
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// A folder for files, and the reader is found.
fn folder() -> tempfile::TempDir {
    data("");
    tempfile::tempdir().unwrap()
}

/// Red at the left and blue at the right.
fn two(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, _| {
        Rgb(if x < width / 2 { RED } else { BLUE })
    })
}

fn near(one: [u8; 4], other: [u8; 3], most: u8) -> bool {
    one[3] == 255
        && one
            .iter()
            .zip(other)
            .all(|(one, other)| one.abs_diff(other) <= most)
}

fn at(small: &Small, x: u32, y: u32) -> [u8; 4] {
    small.pixels[(y * small.width + x) as usize]
}

/// Red at the left and blue at the right, as [`two`].
fn is_two(small: &Small) -> bool {
    near(at(small, 1, small.height / 2), RED, 12) && near(at(small, small.width - 2, 1), BLUE, 12)
}

#[test]
fn every_kind_of_file_is_read_by_what_is_in_it() {
    let folder = folder();
    let kinds = [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::WebP,
        ImageFormat::Bmp,
        ImageFormat::Tiff,
        ImageFormat::Ico,
    ];
    for kind in kinds {
        // Its name says something else.
        let file = folder.path().join("picture.png");
        let picture = DynamicImage::from(two(200, 100));
        // An icon has room for opacity in any case.
        let picture = match kind {
            ImageFormat::Ico => picture.into_rgba8().into(),
            _ => picture,
        };
        picture.save_with_format(&file, kind).unwrap();
        let shown = whole(&file, 1 << 30).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        assert_eq!(
            (shown.width, shown.height, shown.moves),
            (200, 100, false),
            "{kind:?}"
        );
        let small = small(&file, 50).unwrap();
        assert_eq!((small.width, small.height), (50, 25), "{kind:?}");
        assert!(is_two(&small), "{kind:?}: {:?}", at(&small, 1, 12));
    }
    // More than eight bits.
    let deep = DynamicImage::from(two(60, 40)).into_rgb16();
    for name in ["deep.png", "deep.tiff"] {
        let file = folder.path().join(name);
        deep.save(&file).unwrap();
        assert!(is_two(&small(&file, 60).unwrap()), "{name}");
    }
}

#[test]
fn drawings_are_drawn_as_large_as_they_are_needed() {
    let folder = folder();
    let file = folder.path().join("drawing.svg");
    let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="10">
      <rect width="10" height="10" fill="#c8281e"/><rect x="10" width="10" height="10" fill="#143cbe"/>
      <image xlink:href="/etc/hostname" width="10" height="10"/></svg>"##;
    fs::write(&file, drawing).unwrap();
    let small = small(&file, 100).unwrap();
    assert_eq!((small.width, small.height), (100, 50));
    assert!(is_two(&small));
    let shown = whole(&file, 1 << 30).unwrap();
    assert_eq!((shown.width, shown.height), (20, 10));
    assert_eq!(shown.levels[0].width, 4096);
    // Letters come from Doma's own fonts.
    let words = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="20"><text y="16" font-family="Arial">Doma</text></svg>"#;
    fs::write(&file, words).unwrap();
    let drawn = doma_pictures::small(&file, 80).unwrap();
    assert!(drawn.pixels.iter().filter(|pixel| pixel[3] > 128).count() > 50);
}

/// How far two pictures of the same size are from each other, on average.
fn distance(one: &Small, other: &Small) -> f64 {
    assert_eq!((one.width, one.height), (other.width, other.height));
    let far = one
        .pixels
        .as_flattened()
        .iter()
        .zip(other.pixels.as_flattened());
    let far: u64 = far
        .map(|(one, other)| u64::from(one.abs_diff(*other)))
        .sum();
    far as f64 / (one.pixels.len() * 4) as f64
}

#[test]
fn avif_and_jpeg_xl_show_what_the_others_do() {
    let jxl = small(&data("sea.jxl"), 240).unwrap();
    let avif = small(&data("sea.avif"), 240).unwrap();
    assert_eq!((jxl.width, jxl.height), (240, 160));
    assert!(distance(&jxl, &avif) < 4.0, "{}", distance(&jxl, &avif));
    let round = (
        small(&data("round.jxl"), 240).unwrap(),
        small(&data("round.avif"), 240).unwrap(),
    );
    assert!(
        distance(&round.0, &round.1) < 4.0,
        "{}",
        distance(&round.0, &round.1)
    );
    for round in [round.0, round.1] {
        assert!(at(&round, 0, 0)[3] < 10 && at(&round, 120, 80)[3] > 245);
    }
    let turned = whole(&data("turned.avif"), 1 << 30).unwrap();
    assert_eq!((turned.width, turned.height), (160, 240));
}

/// The part of the file that turns a picture is as long as one that mirrors it.
#[test]
fn a_mirrored_avif_is_the_right_way_round() {
    let folder = folder();
    let file = folder.path().join("mirrored.avif");
    let mut bytes = fs::read(data("turned.avif")).unwrap();
    let part = bytes.windows(4).position(|name| name == b"irot").unwrap();
    let mut with = |name: &[u8], value: u8| {
        bytes[part..part + 4].copy_from_slice(name);
        bytes[part + 4] = value;
        fs::write(&file, &bytes).unwrap();
        small(&file, 240).unwrap()
    };
    let plain = with(b"irot", 0);
    assert_eq!((plain.width, plain.height), (240, 160));
    // 0 exchanges top and bottom, and 1 left and right.
    let (upside_down, sideways) = (with(b"imir", 0), with(b"imir", 1));
    for (x, y) in [(0, 0), (30, 20), (200, 120), (239, 159)] {
        assert_eq!(at(&upside_down, x, 159 - y), at(&plain, x, y));
        assert_eq!(at(&sideways, 239 - x, y), at(&plain, x, y));
    }
}

#[cfg(feature = "heic")]
#[test]
fn photos_of_phones_show_what_the_others_do() {
    let heic = small(&data("sea.heic"), 240).unwrap();
    let avif = small(&data("sea.avif"), 240).unwrap();
    assert!(distance(&heic, &avif) < 5.0, "{}", distance(&heic, &avif));
    // From the small picture beside the photo.
    let tiny = small(&data("sea.heic"), 80).unwrap();
    assert_eq!((tiny.width, tiny.height), (80, 52));
    let round = small(&data("round.heic"), 240).unwrap();
    assert!(at(&round, 0, 0)[3] < 10 && at(&round, 120, 80)[3] > 245);
}

#[cfg(not(feature = "heic"))]
#[test]
fn without_its_part_a_photo_of_a_phone_is_of_an_unknown_kind() {
    let problem = small(&data("sea.heic"), 240).unwrap_err();
    assert_eq!(
        problem.to_string(),
        "Doma can't show this kind of picture yet."
    );
}

/// The notes of a camera: it was held upright, and a small picture if there is one.
fn notes(small: Option<&[u8]>) -> Vec<u8> {
    let entry = |tag: u16, kind: u16, value: u32| {
        let mut entry = [tag.to_le_bytes(), kind.to_le_bytes()].concat();
        entry.extend(1u32.to_le_bytes());
        entry.extend(value.to_le_bytes());
        entry
    };
    let mut notes = b"II*\0\x08\0\0\0\x01\0".to_vec();
    notes.extend(entry(0x0112, 3, 6));
    notes.extend(if small.is_some() { 26u32 } else { 0 }.to_le_bytes());
    if let Some(small) = small {
        notes.extend([2, 0]);
        notes.extend(entry(0x0201, 4, 56));
        notes.extend(entry(0x0202, 4, small.len() as u32));
        notes.extend([0; 4]);
        notes.extend(small);
    }
    notes
}

fn photo(picture: &RgbImage, notes: Vec<u8>) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut file, 92);
    encoder.set_exif_metadata(notes).unwrap();
    encoder.encode_image(picture).unwrap();
    file
}

#[test]
fn a_photo_is_upright_and_the_small_one_in_it_is_enough_for_a_small_one() {
    let folder = folder();
    let file = folder.path().join("photo.jpg");
    fs::write(&file, photo(&two(1200, 800), notes(None))).unwrap();
    let shown = whole(&file, 1 << 30).unwrap();
    assert_eq!((shown.width, shown.height), (800, 1200));
    // Red was at the left, and is above after a turn to the right.
    let upright = small(&file, 90).unwrap();
    assert_eq!((upright.width, upright.height), (60, 90));
    assert!(near(at(&upright, 30, 5), RED, 12) && near(at(&upright, 30, 85), BLUE, 12));

    // Its small one is green, so that one can tell them apart.
    let mut green = Vec::new();
    let picture = RgbImage::from_pixel(150, 100, Rgb([30, 160, 50]));
    JpegEncoder::new_with_quality(&mut green, 92)
        .encode_image(&picture)
        .unwrap();
    fs::write(&file, photo(&two(1200, 800), notes(Some(&green)))).unwrap();
    let from_inside = small(&file, 90).unwrap();
    assert_eq!((from_inside.width, from_inside.height), (60, 90));
    assert!(near(at(&from_inside, 30, 5), [30, 160, 50], 12));
    // It is too small for this, and it is another picture if its sides don't fit.
    assert!(near(at(&small(&file, 300).unwrap(), 100, 5), RED, 12));
    fs::write(&file, photo(&two(1200, 600), notes(Some(&green)))).unwrap();
    assert!(near(at(&small(&file, 90).unwrap(), 20, 5), RED, 12));
}

#[test]
fn a_turn_is_saved_without_touching_the_photo() {
    let folder = folder();
    let file = folder.path().join("photo.jpg");
    let mut plain = Vec::new();
    JpegEncoder::new_with_quality(&mut plain, 92)
        .encode_image(&two(120, 80))
        .unwrap();
    // One without notes, and one that says already that it was held upright.
    for (photo, red) in [
        (plain, (40, 5)),
        (photo(&two(120, 80), notes(None)), (100, 40)),
    ] {
        fs::write(&file, &photo).unwrap();
        doma_pictures::save_turn(&file, 1).unwrap();
        let turned = small(&file, 120).unwrap();
        assert!(near(at(&turned, red.0, red.1), RED, 12), "{turned:?}");
        let new = fs::read(&file).unwrap();
        assert_eq!(new[new.len() - 300..], photo[photo.len() - 300..]);
        doma_pictures::save_turn(&file, 3).unwrap();
        let back = whole(&file, 1 << 30).unwrap();
        assert_eq!(back.width > back.height, red.0 == 40);
    }
    assert_eq!(
        fs::read_dir(folder.path()).unwrap().count(),
        1,
        "nothing is left"
    );
}

#[test]
fn a_large_photo_begins_with_a_part_of_its_size() {
    let folder = folder();
    let file = folder.path().join("large.jpg");
    two(3000, 2000).save(&file).unwrap();
    let shown = whole(&file, 2_000_000).unwrap();
    assert_eq!((shown.width, shown.height), (3000, 2000));
    let sizes: Vec<_> = shown
        .levels
        .iter()
        .map(|level| (level.width, level.height))
        .collect();
    assert_eq!(sizes, [(1500, 1000), (750, 500)]);
    assert_eq!(shown.pixels(&shown.levels[1]).len(), 750 * 500);
    assert!(near(shown.pixels(&shown.levels[0])[0], RED, 12));
}

#[test]
fn colors_come_out_as_in_srgb() {
    let folder = folder();
    let file = folder.path().join("wide.png");
    let wide = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let mut encoder = PngEncoder::new(fs::File::create(&file).unwrap());
    encoder.set_icc_profile(wide).unwrap();
    let picture = RgbImage::from_pixel(8, 8, Rgb([200, 100, 60]));
    encoder
        .write_image(&picture, 8, 8, image::ExtendedColorType::Rgb8)
        .unwrap();
    // The same color has more red in the smaller space.
    let shown = at(&small(&file, 8).unwrap(), 4, 4);
    assert!(shown[0] > 208 && shown[2] < 56, "{shown:?}");
}

#[test]
fn what_shows_through_stays_so() {
    let folder = folder();
    let file = folder.path().join("logo.png");
    let picture = RgbaImage::from_fn(300, 300, |x, _| {
        Rgba([255, 0, 0, if x < 150 { 0 } else { 128 }])
    });
    picture.save(&file).unwrap();
    let shown = whole(&file, 1 << 30).unwrap();
    assert!(shown.is_clear);
    assert_eq!(
        shown.pixels(&shown.levels[0]).last(),
        Some(&[128, 0, 0, 128])
    );
    // Room for opacity that nobody uses.
    RgbaImage::from_pixel(9, 9, Rgba([1, 2, 3, 255]))
        .save(&file)
        .unwrap();
    assert!(!whole(&file, 1 << 30).unwrap().is_clear);
}

fn film(file: &Path) {
    let mut encoder = GifEncoder::new(fs::File::create(file).unwrap());
    encoder
        .set_repeat(image::codecs::gif::Repeat::Infinite)
        .unwrap();
    for (color, time) in [(RED, 100), (BLUE, 300)] {
        let [r, g, b] = color;
        let picture = RgbaImage::from_pixel(40, 20, Rgba([r, g, b, 255]));
        let delay = image::Delay::from_numer_denom_ms(time, 1);
        encoder
            .encode_frame(image::Frame::from_parts(picture, 0, 0, delay))
            .unwrap();
    }
}

#[test]
fn a_picture_that_moves_begins_again_after_its_last_frame() {
    let folder = folder();
    let file = folder.path().join("film.gif");
    film(&file);
    assert!(whole(&file, 1 << 30).unwrap().moves);
    let mut frames = moving(&file, 20).unwrap();
    for (color, time) in [(RED, 100), (BLUE, 300), (RED, 100), (BLUE, 300), (RED, 100)] {
        let frame = frames.next_frame().unwrap();
        assert_eq!((frame.picture.width, frame.picture.height), (20, 10));
        assert!(near(at(&frame.picture, 10, 5), color, 12));
        assert_eq!(frame.lasts, Duration::from_millis(time));
    }
    // One that doesn't move has no frames.
    let still = folder.path().join("still.jpg");
    two(20, 20).save(&still).unwrap();
    assert!(matches!(
        moving(&still, 20).unwrap().next_frame(),
        Err(Problem::Unknown)
    ));
}

#[test]
fn what_nobody_knows_and_what_is_too_large_is_said() {
    let folder = folder();
    let says = |name: &str, bytes: &[u8]| {
        let file = folder.path().join(name);
        fs::write(&file, bytes).unwrap();
        small(&file, 32).unwrap_err().to_string()
    };
    assert_eq!(
        says("notes.png", b"no picture"),
        "Doma can't show this kind of picture yet."
    );
    assert_eq!(
        says("empty.png", b""),
        "This picture is damaged, so Doma can't show it."
    );
    // A camera's own format begins like a TIFF.
    assert_ne!(says("raw.nef", b"MM\0*\0\0\0\x08\0\0"), "");
    // 60000 x 60000 pixels, says its first line.
    let mut huge = Cursor::new(Vec::new());
    two(4, 4).write_to(&mut huge, ImageFormat::Bmp).unwrap();
    let mut huge = huge.into_inner();
    huge[18..26].copy_from_slice(&[60_000u32.to_le_bytes(), 60_000u32.to_le_bytes()].concat());
    assert_eq!(
        says("huge.bmp", &huge),
        "This picture is too large for Doma."
    );
}

/// Nothing that is in a file may take a program with it, or make it wait. A few hundred files of each kind: cut off, and with
/// bytes that are wrong.
#[test]
fn a_broken_file_is_only_a_broken_file() {
    let folder = folder();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for name in [
        "sea.avif",
        "sea.heic",
        "sea.jxl",
        "round.avif",
        "round.heic",
        "turned.avif",
    ] {
        files.push((name.into(), fs::read(data(name)).unwrap()));
    }
    for (name, kind) in [
        ("a.png", ImageFormat::Png),
        ("a.gif", ImageFormat::Gif),
        ("a.webp", ImageFormat::WebP),
        ("a.tiff", ImageFormat::Tiff),
        ("a.ico", ImageFormat::Ico),
    ] {
        let mut file = Cursor::new(Vec::new());
        two(48, 32).write_to(&mut file, kind).unwrap();
        files.push((name.into(), file.into_inner()));
    }
    files.push((
        "a.jpg".into(),
        photo(&two(240, 160), notes(Some(&[1, 2, 3]))),
    ));
    // The same numbers in every run.
    let mut seed = 0x02f6_e2b1_u64;
    let mut random = |below: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % below.max(1)
    };
    let began = Instant::now();
    for (name, whole_file) in &files {
        for round in 0..40 {
            let mut broken = whole_file.clone();
            if round % 2 == 0 {
                broken.truncate(random(whole_file.len()));
            } else {
                for _ in 0..=random(8) {
                    let at = random(broken.len());
                    broken[at] = random(256) as u8;
                }
            }
            let file = folder.path().join(name);
            fs::write(&file, &broken).unwrap();
            let one = Instant::now();
            let answer = if round % 4 < 2 {
                small(&file, 40).map(drop)
            } else {
                whole(&file, 1 << 24).map(drop)
            };
            if let Err(Problem::NoReader(e) | Problem::Closed(e)) = answer {
                panic!("{name} {round}: {e}");
            }
            assert!(one.elapsed() < Duration::from_secs(20), "{name} {round}");
        }
    }
    println!("{:?} for {} files", began.elapsed(), files.len() * 40);
}
