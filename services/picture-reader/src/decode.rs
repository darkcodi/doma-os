//! The kinds of files, and how each becomes plain pixels: the right way up, in sRGB, with eight bits.

use std::io::Cursor;

use doma_pictures::answer::{Head, Outcome};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, Limits, RgbaImage,
    codecs::{gif::GifDecoder, jpeg::JpegDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::Orientation,
};
use jxl_oxide::integration::JxlDecoder;
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

use crate::{No, Small, avif, cage, drawing, exif, jpeg, size};

/// The most pixels: 16384 x 16384.
pub const MOST: u64 = 1 << 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// PNG, JPEG, GIF, WebP, BMP, TIFF, ICO.
    Known(ImageFormat),
    Jxl,
    /// AVIF and HEIC, which are built the same way.
    Heif,
    Svg,
}

/// By what is in the file. Names lie.
pub fn kind(file: &[u8]) -> Option<Kind> {
    if file.starts_with(&[0xff, 0x0a]) || file.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n") {
        return Some(Kind::Jxl);
    }
    if file.get(4..8) == Some(b"ftyp") {
        return Some(Kind::Heif);
    }
    if let Ok(format) = image::guess_format(file) {
        use ImageFormat::*;
        let is_known = matches!(format, Png | Jpeg | Gif | WebP | Bmp | Tiff | Ico);
        return is_known.then_some(Kind::Known(format));
    }
    drawing::is_one(file).then_some(Kind::Svg)
}

/// A picture that was read.
pub struct Read {
    /// The size of the picture itself, the right way up. `picture` can be smaller, and a drawing larger.
    pub own: (u32, u32),
    pub picture: DynamicImage,
    pub moves: bool,
}

/// What is needed: a picture whose longer side has this many pixels or more, or one with at most so many pixels.
#[derive(Debug, Clone, Copy)]
pub enum Need {
    Side(u32),
    Pixels(u64),
}

/// A picture with no side longer than this.
pub fn small(file: &[u8], side: u32, fonts: &drawing::Fonts) -> Result<Small, No> {
    let read = read(file, Need::Side(side), fonts)?;
    Ok(Small {
        own: read.own,
        pixels: size::small(read.picture, side),
        delay: None,
    })
}

/// A picture with smaller copies of itself.
pub struct Whole {
    head: Head,
    levels: Vec<size::Pixels>,
}

pub fn whole(file: &[u8], most: u64, fonts: &drawing::Fonts) -> Result<Whole, No> {
    let read = read(file, Need::Pixels(most), fonts)?;
    let (picture, is_clear) = size::Pixels::of(read.picture);
    let levels = size::levels(picture, most);
    Ok(Whole {
        head: Head {
            outcome: Outcome::Fine,
            width: read.own.0,
            height: read.own.1,
            is_clear,
            moves: read.moves,
            delay: 0,
            levels: levels.len() as u32,
        },
        levels,
    })
}

impl Whole {
    pub fn write(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        self.head.write(out)?;
        for level in &self.levels {
            out.write_all(&level.width.to_le_bytes())?;
            out.write_all(&level.height.to_le_bytes())?;
        }
        for level in &self.levels {
            out.write_all(level.pixels.as_flattened())?;
        }
        out.flush()
    }
}

fn read(file: &[u8], need: Need, fonts: &drawing::Fonts) -> Result<Read, No> {
    if file.is_empty() {
        return Err(No::Damaged);
    }
    match kind(file).ok_or(No::Unknown)? {
        Kind::Known(ImageFormat::Jpeg) => read_jpeg(file, need),
        Kind::Known(format) => known(file, format),
        Kind::Jxl => finish(JxlDecoder::new(Cursor::new(file))?, false),
        Kind::Heif => heif(file, need),
        Kind::Svg => drawing::read(file, need, fonts),
    }
}

fn known(file: &[u8], format: ImageFormat) -> Result<Read, No> {
    let bytes = Cursor::new(file);
    match format {
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(bytes, limits())?;
            let moves = decoder.is_apng()?;
            finish(decoder, moves)
        }
        ImageFormat::Gif => {
            // Whether there is a second frame is only known after the first.
            let frames = image::AnimationDecoder::into_frames(GifDecoder::new(bytes.clone())?);
            let moves = frames.take(2).filter(|frame| frame.is_ok()).count() == 2;
            finish(GifDecoder::new(bytes)?, moves)
        }
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(bytes)?;
            let moves = decoder.has_animation();
            finish(decoder, moves)
        }
        _ => finish(
            image::ImageReader::with_format(bytes, format).into_decoder()?,
            false,
        ),
    }
}

pub fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(cage::MEMORY / 2);
    limits
}

fn fits((width, height): (u32, u32)) -> Result<(), No> {
    match (width, height) {
        (0, _) | (_, 0) => Err(No::Damaged),
        _ if u64::from(width) * u64::from(height) > MOST => Err(No::TooLarge),
        _ => Ok(()),
    }
}

fn finish(mut decoder: impl ImageDecoder, moves: bool) -> Result<Read, No> {
    fits(decoder.dimensions())?;
    decoder.set_limits(limits())?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let profile = decoder.icc_profile().ok().flatten();
    let picture = DynamicImage::from_decoder(decoder)?;
    let picture = upright(picture, turned, profile.as_deref());
    Ok(Read {
        own: (picture.width(), picture.height()),
        picture,
        moves,
    })
}

/// A photo from a camera has a small one in it, and any other can be decoded at a part of its size.
fn read_jpeg(file: &[u8], need: Need) -> Result<Read, No> {
    let mut decoder = JpegDecoder::new(Cursor::new(file))?;
    let own = decoder.dimensions();
    fits(own)?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let profile = decoder.icc_profile().ok().flatten();
    let found = match need {
        Need::Side(side) => {
            let exif = decoder.exif_metadata().ok().flatten();
            let inside = exif.as_deref().and_then(exif::thumbnail);
            inside.and_then(|inside| jpeg::if_it_fits(inside, own, side))
        }
        Need::Pixels(_) => None,
    };
    let found = found.or_else(|| jpeg::scaled(file, own, need));
    let picture = match found {
        Some(picture) => picture.into(),
        None => {
            decoder.set_limits(limits())?;
            DynamicImage::from_decoder(decoder)?
        }
    };
    let picture = upright(picture, turned, profile.as_deref());
    let across = matches!(
        turned,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    Ok(Read {
        own: if across { (own.1, own.0) } else { own },
        picture,
        moves: false,
    })
}

/// What a phone writes, or a browser: the codec decides which.
fn heif(file: &[u8], need: Need) -> Result<Read, No> {
    let parts = heifer_isobmff::HeifFile::parse(file).map_err(|_| No::Damaged)?;
    let coded = avif::codec(&parts).ok_or(No::Damaged)?;
    let profile = parts.icc_profile(parts.primary_id).ok().flatten();
    if &coded == b"av01" {
        let picture = avif::read(&parts, parts.primary_id)?;
        let picture = upright(picture, Orientation::NoTransforms, profile);
        return Ok(Read {
            own: (picture.width(), picture.height()),
            picture,
            moves: false,
        });
    }
    #[cfg(feature = "heic")]
    if &coded == b"hvc1" {
        return heic(file, &parts, need, profile);
    }
    let _ = need;
    Err(No::Unknown)
}

#[cfg(feature = "heic")]
fn heic(
    file: &[u8],
    parts: &heifer_isobmff::HeifFile,
    need: Need,
    profile: Option<&[u8]>,
) -> Result<Read, No> {
    // Its own pixels have 16 bits each, so this is about what fits into the cage.
    const MOST_HERE: u64 = 1 << 27;
    let options = heifer::Options {
        max_threads: cage::THREADS,
        max_pixels: MOST_HERE,
    };
    // Phones put a small picture beside the photo.
    if let Need::Side(side) = need {
        let small = parts.referencing_items(parts.primary_id, b"thmb");
        let small = small
            .first()
            .and_then(|id| heifer::decode_item(parts, *id, 0).ok());
        if let Some(small) = small.filter(|small| small.width.max(small.height) >= side)
            && let Some(own) = size_of(parts)
        {
            // It is turned already, and may say so in another way than the photo.
            let across = (small.width > small.height) != (own.0 > own.1);
            let picture = opened(&small)?;
            return Ok(Read {
                own: if across { (own.1, own.0) } else { own },
                picture: upright(picture, Orientation::NoTransforms, profile),
                moves: false,
            });
        }
    }
    if size_of(parts).is_some_and(|(w, h)| u64::from(w) * u64::from(h) > MOST_HERE) {
        return Err(No::TooLarge);
    }
    let picture = heifer::decode_with_options(file, &options).map_err(|error| match error {
        heifer::Error::Unsupported(_) => No::Unknown,
        _ => No::Damaged,
    })?;
    let picture = upright(opened(&picture)?, Orientation::NoTransforms, profile);
    Ok(Read {
        own: (picture.width(), picture.height()),
        picture,
        moves: false,
    })
}

/// How large the photo is, before it is turned.
#[cfg(feature = "heic")]
fn size_of(parts: &heifer_isobmff::HeifFile) -> Option<(u32, u32)> {
    parts.image_size(parts.primary_id).ok().flatten()
}

#[cfg(feature = "heic")]
fn opened(picture: &heifer::Image) -> Result<DynamicImage, No> {
    let (width, height) = (picture.width, picture.height);
    let opened = match picture.has_alpha {
        true => RgbaImage::from_raw(width, height, picture.to_rgba8()).map(DynamicImage::from),
        false => {
            image::RgbImage::from_raw(width, height, picture.to_rgb8()).map(DynamicImage::from)
        }
    };
    opened.ok_or(No::Damaged)
}

/// Turns it as its camera was held, and brings its colors to sRGB.
fn upright(mut picture: DynamicImage, turned: Orientation, profile: Option<&[u8]>) -> DynamicImage {
    picture.apply_orientation(turned);
    // Everything after this has eight bits, and red, green and blue.
    let mut picture = if picture.color().has_alpha() {
        DynamicImage::from(picture.into_rgba8())
    } else {
        DynamicImage::from(picture.into_rgb8())
    };
    if let Some(profile) = profile {
        to_srgb(&mut picture, profile);
    }
    picture
}

/// A profile that nobody can read, or for grey, changes nothing.
fn to_srgb(picture: &mut DynamicImage, profile: &[u8]) {
    let Ok(from) = ColorProfile::new_from_slice(profile) else {
        return;
    };
    if from.color_space != DataColorSpace::Rgb {
        return;
    }
    let to = ColorProfile::new_srgb();
    let layout = match picture.color().has_alpha() {
        true => Layout::Rgba,
        false => Layout::Rgb,
    };
    let options = TransformOptions::default();
    let Ok(change) = from.create_transform_8bit(layout, &to, layout, options) else {
        return;
    };
    let line = picture.width() as usize * layout.channels();
    let bytes: &mut [u8] = match picture {
        DynamicImage::ImageRgb8(picture) => picture,
        DynamicImage::ImageRgba8(picture) => picture,
        _ => return,
    };
    let mut row = vec![0; line];
    for line in bytes.chunks_exact_mut(line) {
        if change.transform(line, &mut row).is_ok() {
            line.copy_from_slice(&row);
        }
    }
}

/// The colors multiplied with the opacity, or the color of nothing gets into the edges.
pub fn faded(mut picture: RgbaImage) -> RgbaImage {
    let fade = |color: u8, by: u8| ((u16::from(color) * u16::from(by) + 127) / 255) as u8;
    for image::Rgba([r, g, b, a]) in picture.pixels_mut() {
        (*r, *g, *b) = (fade(*r, *a), fade(*g, *a), fade(*b, *a));
    }
    picture
}
