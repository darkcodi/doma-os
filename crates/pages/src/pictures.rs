//! A picture on a page, and as it stands in a PDF.

use crate::{Form, Place};
use doma_toolkit::Picture;
use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};

/// Pixels in an inch, for a picture in its own size. As on a display at 100%.
const INCH: f32 = 96.0;

/// How large it is in its own size, in points.
pub fn own_size(pixels: (u32, u32)) -> (f32, f32) {
    let of = |pixels: u32| pixels as f32 * 72.0 / INCH;
    (of(pixels.0), of(pixels.1))
}

/// In the middle of the page, as large as the margins let it be, or in its own size if that fits.
pub fn place(form: &Form, pixels: (u32, u32), own: bool) -> Place {
    let [top, right, bottom, left] = form.margins;
    let room = (
        (form.width - left - right).max(1.0),
        (form.height - top - bottom).max(1.0),
    );
    let size = own_size((pixels.0.max(1), pixels.1.max(1)));
    let fits = (room.0 / size.0).min(room.1 / size.1);
    let by = if own { fits.min(1.0) } else { fits };
    let (width, height) = (size.0 * by, size.1 * by);
    Place {
        left: left + (room.0 - width) / 2.0,
        top: top + (room.1 - height) / 2.0,
        width,
        height,
    }
}

/// The pixels as PDF has them.
pub(crate) struct Packed {
    pub gray: bool,
    /// `None` if they are packed as in a PNG, and otherwise it is a JPEG.
    pub is_jpeg: bool,
    pub bytes: Vec<u8>,
}

/// On white, because paper has no holes.
pub(crate) fn pack(picture: &Picture) -> Result<Packed, String> {
    const GOOD: u8 = 94;
    let on_white = |pixel: &[u8; 4]| {
        let white = 255 - pixel[3];
        [
            pixel[0].saturating_add(white),
            pixel[1].saturating_add(white),
            pixel[2].saturating_add(white),
        ]
    };
    let gray = picture.pixels.iter().all(|pixel| {
        let [red, green, blue, _] = *pixel;
        red == green && green == blue
    });
    let each = if gray { 1 } else { 3 };
    let mut plain = Vec::with_capacity(picture.pixels.len() * each);
    for pixel in picture.pixels.iter() {
        plain.extend_from_slice(&on_white(pixel)[..each]);
    }
    let packed = as_png(&plain, picture.width as usize * each, each)?;
    // A drawing gets small like that, with every pixel as it was. A photo doesn't, and nobody sees what a JPEG leaves out.
    let is_photo = picture.pixels.len() > 250_000 && packed.len() > picture.pixels.len() / 2;
    if !is_photo {
        return Ok(Packed {
            gray,
            is_jpeg: false,
            bytes: packed,
        });
    }
    let mut bytes = Vec::new();
    let kind = if gray {
        ExtendedColorType::L8
    } else {
        ExtendedColorType::Rgb8
    };
    let photo = JpegEncoder::new_with_quality(&mut bytes, GOOD);
    let done = photo.write_image(&plain, picture.width, picture.height, kind);
    done.map_err(|error| format!("The picture can't be packed: {error}"))?;
    Ok(Packed {
        gray,
        is_jpeg: true,
        bytes,
    })
}

/// Each row as the difference to the one above or to the pixel before, whichever is smaller, and all of it packed.
fn as_png(plain: &[u8], row: usize, each: usize) -> Result<Vec<u8>, String> {
    let mut rows = Vec::with_capacity(plain.len() + plain.len() / row.max(1) + 1);
    let nothing = vec![0; row];
    let mut above = nothing.as_slice();
    for now in plain.chunks_exact(row) {
        let left = |at: usize| if at < each { 0 } else { now[at - each] };
        let cost = |of: &dyn Fn(usize) -> u8| -> u64 {
            (0..row)
                .map(|at| u64::from((now[at].wrapping_sub(of(at)) as i8).unsigned_abs()))
                .sum()
        };
        let is_left = cost(&left) < cost(&|at| above[at]);
        rows.push(if is_left { 1 } else { 2 });
        if is_left {
            rows.extend((0..row).map(|at| now[at].wrapping_sub(left(at))));
        } else {
            rows.extend((0..row).map(|at| now[at].wrapping_sub(above[at])));
        }
        above = now;
    }
    crate::pdf::packed(&rows)
}
