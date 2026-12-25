//! Pictures of a screen, and what is different between two of them.

use crate::error::{Error, Result};
use crate::protocol::Rect;
use image::codecs::png::{CompressionType, FilterType, PngDecoder, PngEncoder};
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, Limits};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

/// The largest side of a picture that is read. Pictures come from replay bundles, too.
const LARGEST: u32 = 32768;

/// A picture in memory.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and alpha, one byte each, row by row, not premultiplied.
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

impl Picture {
    /// `None` if the number of bytes doesn't fit the size.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Option<Picture> {
        let bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        (pixels.len() == bytes).then_some(Picture {
            width,
            height,
            pixels,
        })
    }

    /// One color all over.
    pub fn filled(width: u32, height: u32, color: [u8; 4]) -> Picture {
        Picture {
            width,
            height,
            pixels: color.repeat(width as usize * height as usize),
        }
    }

    /// One pixel, which has to be inside the picture.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let at = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.pixels[at],
            self.pixels[at + 1],
            self.pixels[at + 2],
            self.pixels[at + 3],
        ]
    }

    /// The part inside `area`, in pixels. Never larger than the picture.
    pub fn crop(&self, area: &Rect) -> Picture {
        // Casting stops at the ends of the range, so nothing overflows.
        let left = (area.x.floor().max(0.0) as u32).min(self.width);
        let top = (area.y.floor().max(0.0) as u32).min(self.height);
        let right = ((area.x + area.width).ceil().max(0.0) as u32).clamp(left, self.width);
        let bottom = ((area.y + area.height).ceil().max(0.0) as u32).clamp(top, self.height);
        let mut pixels = Vec::with_capacity((right - left) as usize * (bottom - top) as usize * 4);
        for y in top..bottom {
            let row = y as usize * self.width as usize;
            pixels.extend_from_slice(
                &self.pixels[(row + left as usize) * 4..(row + right as usize) * 4],
            );
        }
        Picture {
            width: right - left,
            height: bottom - top,
            pixels,
        }
    }

    /// Writes a PNG. A reader never sees half of it.
    pub fn save(&self, path: &Path) -> Result<()> {
        let folder = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let mut file = tempfile::Builder::new()
            .prefix(".picture-")
            .tempfile_in(folder)
            .map_err(Error::writing(path))?;
        let mut out = BufWriter::new(&mut file);
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
            .write_image(
                &self.pixels,
                self.width,
                self.height,
                ExtendedColorType::Rgba8,
            )
            .map_err(|e| Error::refused(format!("Can't write {}: {e}", path.display())))?;
        out.flush().map_err(Error::writing(path))?;
        drop(out);
        file.persist(path)
            .map_err(|e| Error::writing(path)(e.error))?;
        Ok(())
    }

    /// Reads a PNG, of a size that a screen can have.
    pub fn load(path: &Path) -> Result<Picture> {
        let file = File::open(path).map_err(Error::reading(path))?;
        let broken = |e: image::ImageError| {
            Error::refused(format!(
                "{} isn't a PNG that can be read: {e}",
                path.display()
            ))
        };
        let mut decoder = PngDecoder::new(BufReader::new(file)).map_err(broken)?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(LARGEST);
        limits.max_image_height = Some(LARGEST);
        limits.max_alloc = Some(1 << 30);
        decoder.set_limits(limits).map_err(broken)?;
        let image = DynamicImage::from_decoder(decoder)
            .map_err(broken)?
            .into_rgba8();
        Ok(Picture {
            width: image.width(),
            height: image.height(),
            pixels: image.into_raw(),
        })
    }
}

/// What may differ without two pictures counting as different.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Tolerance {
    /// The largest difference of one color channel, 0 to 255.
    pub color: u8,
    /// How many pixels may differ more than that.
    pub pixels: u64,
    /// Parts that aren't compared, such as a clock, in pixels of the picture.
    pub ignore: Vec<Rect>,
}

/// How two pictures differ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PictureDifference {
    /// Width and height, if they aren't the same.
    pub sizes: Option<[(u32, u32); 2]>,
    /// Pixels that differ by more than is tolerated.
    pub pixels: u64,
    /// The largest difference of a color channel that was found, 0 to 255.
    pub largest: u8,
    /// Where: rectangles around pixels that lie close together, the largest first.
    pub areas: Vec<Rect>,
}

impl PictureDifference {
    /// `Text`, for a failure.
    pub fn describe(&self) -> String {
        if let Some([a, b]) = self.sizes {
            return format!("{}x{} instead of {}x{}", b.0, b.1, a.0, a.1);
        }
        let place = self.areas.first().map_or(String::new(), |a| {
            format!(
                ", most of them at {}, {} ({}x{})",
                a.x, a.y, a.width, a.height
            )
        });
        format!("{} pixels differ{place}", self.pixels)
    }
}

/// Side of the squares that differing pixels are collected in.
const SQUARE: u32 = 16;

/// Compares two pictures. `None`: they are the same, as far as `tolerance` goes.
pub fn compare_pictures(
    before: &Picture,
    after: &Picture,
    tolerance: &Tolerance,
) -> Option<PictureDifference> {
    if (before.width, before.height) != (after.width, after.height) {
        return Some(PictureDifference {
            sizes: Some([(before.width, before.height), (after.width, after.height)]),
            pixels: 0,
            largest: 0,
            areas: Vec::new(),
        });
    }
    if before.pixels == after.pixels {
        return None;
    }
    let columns = before.width.div_ceil(SQUARE) as usize;
    let rows = before.height.div_ceil(SQUARE) as usize;
    let mut squares = vec![false; columns * rows];
    let mut pixels = 0;
    let mut largest = 0;
    for y in 0..before.height {
        for x in 0..before.width {
            let difference = apart(before.pixel(x, y), after.pixel(x, y));
            if difference <= tolerance.color || ignored(tolerance, x, y) {
                continue;
            }
            pixels += 1;
            largest = largest.max(difference);
            squares[(y / SQUARE) as usize * columns + (x / SQUARE) as usize] = true;
        }
    }
    (pixels > tolerance.pixels).then(|| PictureDifference {
        sizes: None,
        pixels,
        largest,
        areas: areas(squares, columns, before),
    })
}

fn ignored(tolerance: &Tolerance, x: u32, y: u32) -> bool {
    tolerance
        .ignore
        .iter()
        .any(|area| area.contains(f64::from(x), f64::from(y)))
}

fn apart(a: [u8; 4], b: [u8; 4]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
}

/// Joins marked squares that touch, also at a corner, into rectangles.
fn areas(mut squares: Vec<bool>, columns: usize, picture: &Picture) -> Vec<Rect> {
    let rows = squares.len() / columns.max(1);
    let mut areas = Vec::new();
    for start in 0..squares.len() {
        if !squares[start] {
            continue;
        }
        squares[start] = false;
        let (mut left, mut top, mut right, mut bottom) = (columns, rows, 0, 0);
        let mut open = vec![start];
        while let Some(at) = open.pop() {
            let (column, row) = (at % columns, at / columns);
            left = left.min(column);
            right = right.max(column + 1);
            top = top.min(row);
            bottom = bottom.max(row + 1);
            for r in row.saturating_sub(1)..(row + 2).min(rows) {
                for c in column.saturating_sub(1)..(column + 2).min(columns) {
                    let next = r * columns + c;
                    if squares[next] {
                        squares[next] = false;
                        open.push(next);
                    }
                }
            }
        }
        let edge = |square: usize, end: u32| f64::from((square as u32 * SQUARE).min(end));
        areas.push(Rect {
            x: edge(left, picture.width),
            y: edge(top, picture.height),
            width: edge(right, picture.width) - edge(left, picture.width),
            height: edge(bottom, picture.height) - edge(top, picture.height),
        });
    }
    areas.sort_by(|a, b| (b.width * b.height).total_cmp(&(a.width * a.height)));
    areas
}

/// The later picture, faded, with every differing pixel in red. For people to look at.
pub fn difference_picture(before: &Picture, after: &Picture, tolerance: &Tolerance) -> Picture {
    let mut marked = after.clone();
    for y in 0..after.height {
        for x in 0..after.width {
            let now = after.pixel(x, y);
            let same = x < before.width
                && y < before.height
                && (apart(before.pixel(x, y), now) <= tolerance.color || ignored(tolerance, x, y));
            let faded = now.map(|c| 192 + c / 4);
            let color = if same { faded } else { [255, 0, 0, 255] };
            let at = (y as usize * after.width as usize + x as usize) * 4;
            marked.pixels[at..at + 4].copy_from_slice(&color);
        }
    }
    marked
}

/// What came of comparing a window with its approved picture.
#[derive(Debug, Clone, PartialEq)]
pub enum Against {
    Same,
    /// The new picture and one with the differences marked lie next to the reference.
    Different {
        difference: PictureDifference,
        new: PathBuf,
        marked: PathBuf,
    },
    /// Nobody has approved a picture yet. The new one is there to look at.
    Missing {
        new: PathBuf,
    },
}

/// Compares with a reference picture. Never changes the reference: only a person does that, with [`approve`].
pub fn against_reference(
    reference: &Path,
    picture: &Picture,
    tolerance: &Tolerance,
    output: &Path,
) -> Result<Against> {
    let name = reference
        .file_stem()
        .map_or("picture".into(), |n| n.to_string_lossy().into_owned());
    let new = output.join(format!("{name}.new.png"));
    if !reference.exists() {
        picture.save(&new)?;
        return Ok(Against::Missing { new });
    }
    let approved = Picture::load(reference)?;
    let Some(difference) = compare_pictures(&approved, picture, tolerance) else {
        return Ok(Against::Same);
    };
    let marked = output.join(format!("{name}.difference.png"));
    picture.save(&new)?;
    difference_picture(&approved, picture, tolerance).save(&marked)?;
    Ok(Against::Different {
        difference,
        new,
        marked,
    })
}

/// Makes a new picture the reference. A person has looked at it: never call this from a test or for an agent.
pub fn approve(new: &Path, reference: &Path) -> Result<()> {
    // Reading it first makes sure that a reference is always a picture.
    let picture = Picture::load(new)?;
    if let Some(folder) = reference.parent() {
        fs::create_dir_all(folder).map_err(Error::writing(reference))?;
    }
    picture.save(reference)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [u8; 4] = [255; 4];

    fn dot(picture: &mut Picture, x: u32, y: u32, color: [u8; 4]) {
        let at = ((y * picture.width + x) * 4) as usize;
        picture.pixels[at..at + 4].copy_from_slice(&color);
    }

    #[test]
    fn the_same_picture_is_the_same() {
        let a = Picture::filled(50, 40, WHITE);
        assert_eq!(
            compare_pictures(&a, &a.clone(), &Tolerance::default()),
            None
        );
    }

    #[test]
    fn one_pixel_is_found_and_placed() {
        let a = Picture::filled(100, 100, WHITE);
        let mut b = a.clone();
        dot(&mut b, 40, 70, [255, 250, 255, 255]);
        let d = compare_pictures(&a, &b, &Tolerance::default()).unwrap();
        assert_eq!((d.pixels, d.largest, d.areas.len()), (1, 5, 1));
        assert!(d.areas[0].contains(40.0, 70.0));
        let close = Tolerance {
            color: 5,
            ..Tolerance::default()
        };
        assert_eq!(compare_pictures(&a, &b, &close), None);
        let few = Tolerance {
            pixels: 1,
            ..Tolerance::default()
        };
        assert_eq!(compare_pictures(&a, &b, &few), None);
    }

    #[test]
    fn places_far_apart_are_listed_apart() {
        let a = Picture::filled(200, 200, WHITE);
        let mut b = a.clone();
        dot(&mut b, 1, 1, [0; 4]);
        for x in 100..150 {
            dot(&mut b, x, 150, [0; 4]);
        }
        let d = compare_pictures(&a, &b, &Tolerance::default()).unwrap();
        assert_eq!(d.areas.len(), 2);
        assert!(d.areas[0].contains(120.0, 150.0));
        assert!(
            d.describe()
                .starts_with("51 pixels differ, most of them at 96, 144")
        );
    }

    #[test]
    fn a_clock_can_be_left_out() {
        let a = Picture::filled(100, 100, WHITE);
        let mut b = a.clone();
        dot(&mut b, 95, 5, [0; 4]);
        let clock = Tolerance {
            ignore: vec![Rect {
                x: 90.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            }],
            ..Tolerance::default()
        };
        assert_eq!(compare_pictures(&a, &b, &clock), None);
        dot(&mut b, 5, 5, [0; 4]);
        assert_eq!(compare_pictures(&a, &b, &clock).unwrap().pixels, 1);
    }

    #[test]
    fn sizes_are_compared_first() {
        let a = Picture::filled(10, 10, WHITE);
        let b = Picture::filled(10, 12, WHITE);
        let d = compare_pictures(&a, &b, &Tolerance::default()).unwrap();
        assert_eq!(d.describe(), "10x12 instead of 10x10");
        // Marking them still works, and what is new is marked.
        let marked = difference_picture(&a, &b, &Tolerance::default());
        assert_eq!(marked.pixel(0, 11), [255, 0, 0, 255]);
        assert_eq!(marked.pixel(0, 0), WHITE);
    }

    #[test]
    fn saved_pictures_come_back_the_same() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.png");
        let mut a = Picture::filled(33, 21, [10, 20, 30, 40]);
        dot(&mut a, 3, 3, [1, 2, 3, 4]);
        a.save(&path).unwrap();
        assert_eq!(Picture::load(&path).unwrap(), a);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_that_only_claims_to_be_a_picture() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.png");
        fs::write(&path, b"\x89PNG\r\n\x1a\nnot really").unwrap();
        let error = Picture::load(&path).unwrap_err().to_string();
        assert!(error.contains("isn't a PNG"), "{error}");
        // A few bytes that promise 4 billion pixels must not take the memory for them.
        let mut huge = Vec::new();
        PngEncoder::new(&mut huge)
            .write_image(&[0; 4], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        huge[16..24].copy_from_slice(&[0, 0, 0xff, 0xff, 0, 0, 0xff, 0xff]);
        fs::write(&path, &huge).unwrap();
        assert!(Picture::load(&path).is_err());
    }

    #[test]
    fn cutting_out_never_leaves_the_picture() {
        let a = Picture::filled(10, 10, WHITE);
        let all = |x, y, width, height| {
            a.crop(&Rect {
                x,
                y,
                width,
                height,
            })
        };
        assert_eq!(all(-5.0, -5.0, 100.0, 100.0).width, 10);
        assert_eq!(all(8.0, 8.0, 5.0, 1.0).width, 2);
        let outside = all(50.0, 0.0, 5.0, 5.0);
        assert_eq!((outside.width, outside.pixels.len()), (0, 0));
    }

    #[test]
    fn only_a_person_changes_a_reference() {
        let folder = tempfile::tempdir().unwrap();
        let out = folder.path().join("out");
        fs::create_dir(&out).unwrap();
        let reference = folder.path().join("references/files-home.png");
        let old = Picture::filled(20, 20, WHITE);
        let exact = Tolerance::default();
        let Against::Missing { new } = against_reference(&reference, &old, &exact, &out).unwrap()
        else {
            panic!("a picture nobody has approved must not pass")
        };
        assert!(!reference.exists());
        approve(&new, &reference).unwrap();
        assert_eq!(
            against_reference(&reference, &old, &exact, &out).unwrap(),
            Against::Same
        );
        let changed = Picture::filled(20, 20, [0, 0, 0, 255]);
        let result = against_reference(&reference, &changed, &exact, &out).unwrap();
        assert!(matches!(result, Against::Different { .. }));
        assert_eq!(Picture::load(&reference).unwrap(), old);
    }
}
