//! Icons of third-party apps, from files that these apps brought along, in the size they are shown in.

use doma_look::Picture;
use resvg::{tiny_skia, usvg};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Enough for the largest place, 32 logical pixels in a notification, on a display with twice the pixels.
pub const PIXELS: u32 = 64;
/// Larger files aren't icons.
const MOST_BYTES: u64 = 4 << 20;
/// Nobody shows more at once.
const MOST_KEPT: usize = 256;

/// Reads an icon file, PNG or SVG, no larger than [`PIXELS`]. Slow work, for beside the interface. `None` if it isn't a
/// picture.
pub fn read(path: &Path) -> Option<Picture> {
    let file = std::fs::metadata(path).ok()?;
    if !file.is_file() || file.len() > MOST_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let picture = match path.extension()?.to_str()? {
        "svg" => svg(&bytes),
        "png" => png(&bytes),
        _ => None,
    };
    if picture.is_none() {
        tracing::info!("{} isn't an icon that can be shown", path.display());
    }
    picture
}

fn svg(bytes: &[u8]) -> Option<Picture> {
    // An icon never loads other files.
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default(), &resolvers).ok()?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let by = PIXELS as f32 / width.max(height);
    let size = |length: f32| (length * by).round().clamp(1.0, PIXELS as f32) as u32;
    let mut pixels = tiny_skia::Pixmap::new(size(width), size(height))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(by, by),
        &mut pixels.as_mut(),
    );
    Some(Picture {
        width: pixels.width(),
        height: pixels.height(),
        pixels: pixels.data().as_chunks::<4>().0.to_vec().into(),
    })
}

fn png(bytes: &[u8]) -> Option<Picture> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    // A small file can say that it is huge.
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 << 20);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let picture = if picture.width().max(picture.height()) > PIXELS {
        picture.resize(PIXELS, PIXELS, image::imageops::FilterType::Triangle)
    } else {
        picture
    };
    let picture = picture.to_rgba8();
    Some(Picture {
        width: picture.width(),
        height: picture.height(),
        pixels: picture.pixels().map(|pixel| multiplied(pixel.0)).collect(),
    })
}

/// Pixels as other programs send them, for drawing.
pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Picture {
    Picture {
        width,
        height,
        pixels: rgba
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(multiplied)
            .collect(),
    }
}

fn multiplied([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let by = |color: u8| ((u16::from(color) * u16::from(a) + 127) / 255) as u8;
    [by(r), by(g), by(b), a]
}

/// Pictures that have been read, and files that turned out not to be one.
#[derive(Debug, Default)]
pub struct Pictures {
    known: HashMap<PathBuf, Option<Arc<Picture>>>,
}

impl Pictures {
    pub fn get(&self, path: &Path) -> Option<Arc<Picture>> {
        self.known.get(path)?.clone()
    }

    /// Those of these files that have to be read first.
    pub fn missing<'a>(&self, wanted: impl IntoIterator<Item = &'a PathBuf>) -> Vec<PathBuf> {
        let mut missing: Vec<PathBuf> = wanted
            .into_iter()
            .filter(|path| !self.known.contains_key(*path))
            .cloned()
            .collect();
        missing.sort();
        missing.dedup();
        missing
    }

    pub fn learn(&mut self, read: Vec<(PathBuf, Option<Picture>)>) {
        if self.known.len() + read.len() > MOST_KEPT {
            self.known.clear();
        }
        self.known.extend(
            read.into_iter()
                .map(|(path, picture)| (path, picture.map(Arc::new))),
        );
    }

    /// Takes note that somebody is reading them, so that nobody else begins.
    pub fn begun(&mut self, paths: &[PathBuf]) {
        self.known
            .extend(paths.iter().map(|path| (path.clone(), None)));
    }
}

/// Reads several, one after the other.
pub fn read_all(paths: Vec<PathBuf>) -> Vec<(PathBuf, Option<Picture>)> {
    paths
        .into_iter()
        .map(|path| {
            let picture = read(&path);
            (path, picture)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_kinds_and_makes_large_ones_smaller() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let half = image::RgbaImage::from_pixel(200, 100, image::Rgba([255, 0, 0, 128]));
        half.save(at("wide.png")).unwrap();
        let picture = read(&at("wide.png")).unwrap();
        assert_eq!((picture.width, picture.height), (64, 32));
        assert_eq!(
            picture.pixels[0],
            [128, 0, 0, 128],
            "multiplied by its alpha"
        );

        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#00f"/></svg>"##;
        std::fs::write(at("a.svg"), svg).unwrap();
        let picture = read(&at("a.svg")).unwrap();
        assert_eq!((picture.width, picture.height), (64, 64));
        assert_eq!(picture.pixels[0], [0, 0, 255, 255]);

        std::fs::write(at("broken.png"), "nonsense").unwrap();
        std::fs::write(at("broken.svg"), "nonsense").unwrap();
        for name in ["broken.png", "broken.svg", "missing.png", "."] {
            assert_eq!(read(&at(name)), None, "{name}");
        }
    }

    #[test]
    fn a_file_is_read_once() {
        let mut pictures = Pictures::default();
        let (a, b) = (PathBuf::from("a"), PathBuf::from("b"));
        assert_eq!(pictures.missing([&a, &b, &a]), [a.clone(), b.clone()]);
        pictures.begun(std::slice::from_ref(&a));
        assert_eq!(pictures.missing([&a, &b]), std::slice::from_ref(&b));
        pictures.learn(vec![(b.clone(), None)]);
        assert!(pictures.missing([&a, &b]).is_empty());
        assert_eq!(pictures.get(&b), None);
    }
}
