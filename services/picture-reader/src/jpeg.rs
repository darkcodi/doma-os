//! JPEG at a part of its size: only an eighth, a quarter or half of each block is worked out, which is much less than all of
//! it. The rest of Doma's formats have nothing like that.

use image::RgbImage;
use jpeg_decoder::{Decoder, PixelFormat};

use crate::{cage, decode::Need};

/// The picture at the smallest size that is enough. `None` if that is its own, or for the few files this can't read: then all
/// of it has to be decoded.
pub fn scaled(file: &[u8], own: (u32, u32), need: Need) -> Option<RgbImage> {
    let part = [8, 4, 2].into_iter().find(|part| {
        let (width, height) = (own.0.div_ceil(*part), own.1.div_ceil(*part));
        match need {
            Need::Side(side) => width.max(height) >= side,
            // The largest that isn't too large, so an eighth only if a quarter doesn't do.
            Need::Pixels(most) => {
                let twice =
                    u64::from(own.0.div_ceil(part / 2)) * u64::from(own.1.div_ceil(part / 2));
                twice > most
            }
        }
    })?;
    let mut decoder = Decoder::new(file);
    decoder.set_max_decoding_buffer_size(cage::MEMORY as usize / 2);
    let least = |side: u32| u16::try_from(side.div_ceil(part)).ok();
    let (width, height) = decoder.scale(least(own.0)?, least(own.1)?).ok()?;
    let pixels = decoder.decode().ok()?;
    let pixels = match decoder.info()?.pixel_format {
        PixelFormat::RGB24 => pixels,
        PixelFormat::L8 => pixels.into_iter().flat_map(|grey| [grey; 3]).collect(),
        PixelFormat::L16 | PixelFormat::CMYK32 => return None,
    };
    RgbImage::from_raw(width.into(), height.into(), pixels)
}

/// The small picture that a camera has put into a photo, if it is large enough and shows the same.
pub fn if_it_fits(inside: &[u8], own: (u32, u32), side: u32) -> Option<RgbImage> {
    let picture = image::load_from_memory_with_format(inside, image::ImageFormat::Jpeg).ok()?;
    let picture = picture.into_rgb8();
    let (width, height) = picture.dimensions();
    let ratio = |(width, height): (u32, u32)| f64::from(width) / f64::from(height.max(1));
    // Some cameras add black bars, and some programs crop a photo and forget this one.
    let is_same = (ratio((width, height)) / ratio(own) - 1.0).abs() < 0.02;
    (is_same && width.max(height) >= side).then_some(picture)
}
