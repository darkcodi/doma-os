//! Smaller copies.

use image::{DynamicImage, RgbaImage};

use crate::decode::faded;

/// No copy is smaller than this.
const LEAST: u32 = 256;

/// Rows of pixels without gaps. The colors are multiplied with the opacity.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Pixels {
    /// Also whether something shows through. Many files have room for that and don't use it.
    pub fn of(picture: DynamicImage) -> (Pixels, bool) {
        let (width, height) = (picture.width(), picture.height());
        let has_room = picture.color().has_alpha();
        let picture = picture.into_rgba8();
        let is_clear = has_room && picture.pixels().any(|pixel| pixel.0[3] < 255);
        let picture = if is_clear { faded(picture) } else { picture };
        let pixels = picture.into_raw().as_chunks().0.to_vec();
        let pixels = Pixels {
            width,
            height,
            pixels,
        };
        (pixels, is_clear)
    }

    /// Half as large. Every new pixel is the middle of four old ones.
    fn half(&self) -> Pixels {
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let line = self.width as usize;
        // A line of one pixel has no neighbor. It is its own.
        let right = usize::from(self.width > 1);
        let below = if self.height > 1 { line } else { 0 };
        let mut pixels = vec![[0; 4]; width as usize * height as usize];
        for (y, row) in pixels.chunks_exact_mut(width as usize).enumerate() {
            let above = &self.pixels[y * 2 * line..];
            let under = &above[below..];
            for (x, new) in row.iter_mut().enumerate() {
                let four = [
                    above[x * 2],
                    above[x * 2 + right],
                    under[x * 2],
                    under[x * 2 + right],
                ];
                for (part, new) in new.iter_mut().enumerate() {
                    let sum: u16 = four.iter().map(|pixel| u16::from(pixel[part])).sum();
                    *new = ((sum + 2) / 4) as u8;
                }
            }
        }
        Pixels {
            width,
            height,
            pixels,
        }
    }
}

/// The picture and its copies, each half as large as the one before, beginning with no more than `most` pixels.
pub fn levels(picture: Pixels, most: u64) -> Vec<Pixels> {
    let mut first = picture;
    while u64::from(first.width) * u64::from(first.height) > most
        && first.width.max(first.height) > 1
    {
        first = first.half();
    }
    let mut levels = vec![first];
    while let Some(last) = levels.last()
        && last.width.min(last.height) / 2 >= LEAST
        && levels.len() < doma_pictures::answer::LEVELS
    {
        let next = last.half();
        levels.push(next);
    }
    levels
}

/// No side longer than this, and no larger than it is. The colors are multiplied with the opacity.
pub fn small(picture: DynamicImage, side: u32) -> RgbaImage {
    let picture = match picture {
        DynamicImage::ImageRgba8(picture) => DynamicImage::from(faded(picture)),
        other => other,
    };
    let (width, height) = (picture.width(), picture.height());
    let by = (f64::from(side) / f64::from(width.max(height).max(1))).min(1.0);
    let length = |own: u32| (f64::from(own) * by).round().max(1.0) as u32;
    if by >= 1.0 {
        return picture.into_rgba8();
    }
    picture
        .thumbnail_exact(length(width), length(height))
        .into_rgba8()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(width: u32, height: u32) -> Pixels {
        let picture =
            image::RgbImage::from_fn(width, height, |x, _| image::Rgb([(x % 2 * 200) as u8; 3]));
        Pixels::of(picture.into()).0
    }

    #[test]
    fn copies_are_halves_down_to_what_is_worth_it() {
        let sizes = |width, height, most| -> Vec<(u32, u32)> {
            let levels = levels(grey(width, height), most);
            levels
                .iter()
                .map(|level| (level.width, level.height))
                .collect()
        };
        assert_eq!(
            sizes(1200, 1100, 1 << 30),
            [(1200, 1100), (600, 550), (300, 275)]
        );
        assert_eq!(sizes(1200, 1100, 400_000), [(600, 550), (300, 275)]);
        assert_eq!(sizes(3, 1, 1), [(1, 1)]);
        assert_eq!(sizes(1, 900, 100), [(1, 56)]);
        assert_eq!(grey(4, 4).half().pixels, [[100, 100, 100, 255]; 4]);
    }
}
