//! AVIF: one picture of an AV1 film, or several beside each other, in the container that HEIC has, too.
//!
//! How the decoder is called follows `crates/images/src/lib.rs` of [Olo](https://github.com/benmyles/olo) (MIT).

use std::ptr::NonNull;

use heifer_isobmff::{HeifFile, boxes::Property};
use image::{DynamicImage, GenericImage, RgbaImage, imageops};
use rav1d::{
    include::dav1d::{
        data::Dav1dData,
        dav1d::{Dav1dContext, Dav1dSettings},
        headers::{
            DAV1D_MC_BT709, DAV1D_MC_BT2020_CL, DAV1D_MC_BT2020_NCL, DAV1D_MC_IDENTITY,
            DAV1D_PIXEL_LAYOUT_I400, DAV1D_PIXEL_LAYOUT_I420, DAV1D_PIXEL_LAYOUT_I422,
        },
        picture::Dav1dPicture,
    },
    src::lib::{
        dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings,
        dav1d_get_picture, dav1d_open, dav1d_picture_unref, dav1d_send_data,
    },
};

use crate::{No, decode::MOST};

const AGAIN: i32 = -libc::EAGAIN;

/// How the picture is coded, `av01` or `hvc1`. If it is put together from tiles, how those are.
pub fn codec(parts: &HeifFile) -> Option<[u8; 4]> {
    let mut id = parts.primary_id;
    // Nobody nests them deeper.
    for _ in 0..4 {
        let coded = parts.item(id).ok()?.item_type.0;
        if !matches!(&coded, b"grid" | b"iovl") {
            return Some(coded);
        }
        id = *parts.referenced_items(id, b"dimg").first()?;
    }
    None
}

/// Decodes an item, with its opacity, cropped, turned and mirrored as the file says.
pub fn read(parts: &HeifFile, id: u32) -> Result<DynamicImage, No> {
    let mut picture = plain(parts, id)?;
    // Another picture says how opaque this one is.
    let beside = parts.referencing_items(id, b"auxl").into_iter().find(|other| {
        parts.item_properties(*other).is_ok_and(|mut all| {
            all.any(|property| matches!(property, Property::AuxiliaryType(kind) if kind.contains("alpha")))
        })
    });
    if let Some(beside) = beside {
        let opacity = plain(parts, beside)?;
        if opacity.dimensions() == picture.dimensions() {
            for (pixel, opacity) in picture.pixels_mut().zip(opacity.pixels()) {
                pixel.0[3] = opacity.0[0];
            }
        }
    }
    let has_opacity = beside.is_some();
    for property in parts.item_properties(id).map_err(|_| No::Damaged)? {
        picture = match property {
            Property::Rotation(1) => imageops::rotate270(&picture),
            Property::Rotation(2) => imageops::rotate180(&picture),
            Property::Rotation(3) => imageops::rotate90(&picture),
            Property::Mirror(true) => imageops::flip_vertical(&picture),
            Property::Mirror(false) => imageops::flip_horizontal(&picture),
            _ => picture,
        };
    }
    let picture = DynamicImage::from(picture);
    Ok(match has_opacity {
        true => picture,
        false => picture.into_rgb8().into(),
    })
}

fn plain(parts: &HeifFile, id: u32) -> Result<RgbaImage, No> {
    let item = parts.item(id).map_err(|_| No::Damaged)?;
    match &item.item_type.0 {
        b"av01" => {
            let data = parts.item_data(id).map_err(|_| No::Damaged)?;
            decode(&data)
        }
        b"grid" => {
            let grid = parts.grid(id).map_err(|_| No::Damaged)?;
            let (width, height) = (grid.output_width, grid.output_height);
            if u64::from(width) * u64::from(height) > MOST {
                return Err(No::TooLarge);
            }
            let mut whole = RgbaImage::new(width, height);
            for (at, tile) in parts.referenced_items(id, b"dimg").iter().enumerate() {
                if &parts.item(*tile).map_err(|_| No::Damaged)?.item_type.0 != b"av01" {
                    return Err(No::Unknown);
                }
                let tile = plain(parts, *tile)?;
                let columns = u32::from(grid.columns).max(1);
                let (x, y) = (
                    at as u32 % columns * tile.width(),
                    at as u32 / columns * tile.height(),
                );
                if x < width && y < height {
                    // The last ones may be larger than the room for them.
                    let (across, down) =
                        (tile.width().min(width - x), tile.height().min(height - y));
                    let part = imageops::crop_imm(&tile, 0, 0, across, down).to_image();
                    whole.copy_from(&part, x, y).map_err(|_| No::Damaged)?;
                }
            }
            Ok(whole)
        }
        _ => Err(No::Unknown),
    }
}

/// A decoder that is closed in any case.
struct Decoder(Option<Dav1dContext>);

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: it came from `dav1d_open`, and nobody uses it any more.
        unsafe { dav1d_close(Some(NonNull::from(&mut self.0))) };
    }
}

/// The first picture in there.
fn decode(data: &[u8]) -> Result<RgbaImage, No> {
    if data.is_empty() {
        return Err(No::Damaged);
    }
    let mut settings = std::mem::MaybeUninit::<Dav1dSettings>::uninit();
    let mut decoder = Decoder(None);
    let mut left = Dav1dData::default();
    let mut found = Dav1dPicture::default();
    // SAFETY: every pointer is to something above that lives until the end. `dav1d_data_create` returns room for as many
    // bytes as it was asked for, or null.
    unsafe {
        dav1d_default_settings(NonNull::new_unchecked(settings.as_mut_ptr()));
        let mut settings = settings.assume_init();
        settings.n_threads = 1;
        settings.max_frame_delay = 1;
        settings.frame_size_limit = MOST as u32;
        let context = Some(NonNull::from(&mut decoder.0));
        if dav1d_open(context, Some(NonNull::from(&mut settings))).0 < 0 {
            return Err(No::Damaged);
        }
        let room = dav1d_data_create(Some(NonNull::from(&mut left)), data.len());
        if room.is_null() {
            return Err(No::TooLarge);
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), room, data.len());
        let got = loop {
            if left.sz > 0 {
                let sent = dav1d_send_data(decoder.0, Some(NonNull::from(&mut left))).0;
                if sent < 0 && sent != AGAIN {
                    break sent;
                }
            }
            let got = dav1d_get_picture(decoder.0, Some(NonNull::from(&mut found))).0;
            if got != AGAIN || left.sz == 0 {
                break got;
            }
        };
        if left.sz > 0 {
            dav1d_data_unref(Some(NonNull::from(&mut left)));
        }
        if got < 0 {
            return Err(No::Damaged);
        }
        let picture = to_rgb(&found);
        dav1d_picture_unref(Some(NonNull::from(&mut found)));
        picture
    }
}

/// From brightness and two colors to red, green and blue.
///
/// # Safety
/// It has to be a picture that the decoder returned and that wasn't given back yet.
unsafe fn to_rgb(picture: &Dav1dPicture) -> Result<RgbaImage, No> {
    let (width, height) = (picture.p.w.max(0) as u32, picture.p.h.max(0) as u32);
    if width == 0 || height == 0 {
        return Err(No::Damaged);
    }
    let (across, down, is_grey) = match picture.p.layout {
        DAV1D_PIXEL_LAYOUT_I400 => (0, 0, true),
        DAV1D_PIXEL_LAYOUT_I420 => (1, 1, false),
        DAV1D_PIXEL_LAYOUT_I422 => (1, 0, false),
        _ => (0, 0, false),
    };
    // SAFETY: the decoder says so with every picture.
    let (matrix, is_full) = picture.seq_hdr.map_or((0, false), |head| unsafe {
        (head.as_ref().mtrx, head.as_ref().color_range != 0)
    });
    let bits = picture.p.bpc as u32;
    let (red, blue) = match matrix {
        DAV1D_MC_BT709 => (0.2126, 0.0722),
        DAV1D_MC_BT2020_NCL | DAV1D_MC_BT2020_CL => (0.2627, 0.0593),
        // Also what most files mean that say nothing.
        _ => (0.299, 0.114),
    };
    let most = ((1u32 << bits) - 1) as f32;
    let step = (1u32 << (bits - 8)) as f32;
    let (black, bright, wide) = match is_full {
        true => (0.0, most, most),
        false => (16.0 * step, 219.0 * step, 224.0 * step),
    };
    let middle = 128.0 * step;
    let sample = |plane: usize, x: u32, y: u32| -> f32 {
        let Some(base) = picture.data[plane] else {
            return 0.0;
        };
        let line = picture.stride[usize::from(plane > 0)];
        // SAFETY: each plane has `height` rows that begin `line` bytes after each other, with `width` samples of one or two
        // bytes. For the two colors, both are shifted.
        unsafe {
            let row = base.as_ptr().cast::<u8>().offset(line * y as isize);
            match bits {
                8 => f32::from(*row.add(x as usize)),
                _ => f32::from(*row.cast::<u16>().add(x as usize)),
            }
        }
    };
    let byte = |part: f32| (part * 255.0 + 0.5) as u8;
    Ok(RgbaImage::from_fn(width, height, |x, y| {
        let light = (sample(0, x, y) - black) / bright;
        if is_grey {
            let grey = byte(light);
            return image::Rgba([grey, grey, grey, 255]);
        }
        let (u, v) = (
            sample(1, x >> across, y >> down),
            sample(2, x >> across, y >> down),
        );
        if matrix == DAV1D_MC_IDENTITY {
            // Green, blue and red as they are.
            return image::Rgba([
                byte(v / most),
                byte(sample(0, x, y) / most),
                byte(u / most),
                255,
            ]);
        }
        let (u, v) = ((u - middle) / wide, (v - middle) / wide);
        let r = light + 2.0 * (1.0 - red) * v;
        let b = light + 2.0 * (1.0 - blue) * u;
        let g = (light - red * r - blue * b) / (1.0 - red - blue);
        image::Rgba([byte(r), byte(g), byte(b), 255])
    }))
}
