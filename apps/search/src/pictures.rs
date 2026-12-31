//! Pictures that apps bring along.

use doma_toolkit::Picture;
use resvg::{tiny_skia, usvg};
use std::path::Path;

/// Larger files are no icons.
const LONGEST: u64 = 8 << 20;
/// Enough for a sharp picture of 20 logical pixels on every display.
const SIZE: u32 = 60;

/// Reads the picture of an app. This takes a while, so it runs beside the interface.
pub fn read(path: &Path) -> Option<Picture> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > LONGEST {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let picture = if path.extension().is_some_and(|ending| ending == "svg") {
        drawing(&bytes)
    } else {
        photo(&bytes)
    };
    if picture.is_none() {
        tracing::info!("{} can't be shown", path.display());
    }
    picture
}

fn drawing(svg: &[u8]) -> Option<Picture> {
    // An icon never loads other files.
    let mut resolvers = usvg::Resolvers::default();
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default(), &resolvers).ok()?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = SIZE as f32 / width.max(height);
    let mut pixmap = tiny_skia::Pixmap::new(SIZE, SIZE)?;
    let place = tiny_skia::Transform::from_scale(scale, scale).post_translate(
        (SIZE as f32 - width * scale) / 2.0,
        (SIZE as f32 - height * scale) / 2.0,
    );
    resvg::render(&tree, place, &mut pixmap.as_mut());
    let pixels = pixmap.data().as_chunks::<4>().0.to_vec();
    Some(Picture {
        width: SIZE,
        height: SIZE,
        pixels: pixels.into(),
    })
}

fn photo(bytes: &[u8]) -> Option<Picture> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let picture = picture.resize(SIZE, SIZE, image::imageops::FilterType::Triangle);
    let picture = picture.into_rgba8();
    let premultiplied = |p: &image::Rgba<u8>| {
        let [r, g, b, a] = p.0;
        let by = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        [by(r), by(g), by(b), a]
    };
    Some(Picture {
        width: picture.width(),
        height: picture.height(),
        pixels: picture.pixels().map(premultiplied).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_and_photos_become_pictures() {
        let folder = tempfile::tempdir().unwrap();
        let svg = folder.path().join("a.svg");
        let red = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#f00"/></svg>"##;
        std::fs::write(&svg, red).unwrap();
        let picture = read(&svg).unwrap();
        assert_eq!((picture.width, picture.height), (SIZE, SIZE));
        assert_eq!(picture.pixels[0], [255, 0, 0, 255]);

        let png = folder.path().join("a.png");
        let half = image::RgbaImage::from_pixel(10, 20, image::Rgba([200, 0, 0, 128]));
        half.save(&png).unwrap();
        let picture = read(&png).unwrap();
        assert_eq!((picture.width, picture.height), (SIZE / 2, SIZE));
        assert_eq!(picture.pixels[0], [100, 0, 0, 128]);

        for (name, broken) in [("b.svg", "<svg"), ("b.png", "nonsense"), ("c.svg", "")] {
            let path = folder.path().join(name);
            std::fs::write(&path, broken).unwrap();
            assert!(read(&path).is_none(), "{name}");
        }
        assert!(read(folder.path()).is_none());
        assert!(read(&folder.path().join("missing.svg")).is_none());
    }

    /// An app that somebody has downloaded brings its own icon, and that can name any file. One like `/dev/zero` never ends.
    #[test]
    fn an_icon_gets_no_other_file() {
        let folder = tempfile::tempdir().unwrap();
        let beside = folder.path().join("beside.svg");
        let red = r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="red"/></svg>"#;
        std::fs::write(&beside, red).unwrap();
        let svg = folder.path().join("a.svg");
        for name in [beside.to_str().unwrap(), "beside.svg"] {
            let drawing = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="8" height="8"><image xlink:href="{name}" width="8" height="8"/></svg>"#
            );
            std::fs::write(&svg, drawing).unwrap();
            // Nothing is in the picture, or there is none.
            let is_empty = |picture: Picture| picture.pixels.iter().all(|pixel| *pixel == [0; 4]);
            assert!(read(&svg).is_none_or(is_empty), "{name}");
        }
    }
}
