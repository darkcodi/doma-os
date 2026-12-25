//! Pictures that come with a notification.

use doma_deskbar::model::tray::Pixels;

/// The hint `image-data`: width, height, bytes in a line, whether there is alpha, bits in a color, colors in a pixel, and the
/// bytes.
pub type ImageData = (i32, i32, i32, bool, i32, i32, Vec<u8>);

/// It is shown 32 pixels large, on a display with twice the pixels 64.
const ENOUGH: usize = 64;
const MOST: usize = 4096;

/// Checks what an app sent and makes it as small as it is needed. `None` if it isn't what it says.
pub fn read(data: ImageData) -> Option<Pixels> {
    let (width, height, line, alpha, bits, colors, bytes) = data;
    let size = |n: i32| usize::try_from(n).ok().filter(|n| (1..=MOST).contains(n));
    let (width, height) = (size(width)?, size(height)?);
    let line = usize::try_from(line).ok()?;
    let step = if alpha { 4 } else { 3 };
    let fits = bits == 8
        && usize::try_from(colors) == Ok(step)
        && line >= width * step
        // The last line can end where its pixels do.
        && bytes.len() >= line.checked_mul(height - 1)?.checked_add(width * step)?;
    if !fits {
        return None;
    }
    // Several pixels become one. Every pixel of the result is somewhere in the picture, whatever its shape.
    let by = (width.max(height) / ENOUGH).max(1);
    let (small_width, small_height) = ((width / by).max(1), (height / by).max(1));
    let mut rgba = Vec::with_capacity(small_width * small_height * 4);
    for y in 0..small_height {
        for x in 0..small_width {
            let mut sum = [0u32; 4];
            let mut count = 0;
            for dy in 0..by {
                for dx in 0..by {
                    let (x, y) = (x * by + dx, y * by + dy);
                    if x >= width || y >= height {
                        continue;
                    }
                    let at = y * line + x * step;
                    let opaque = if alpha { u32::from(bytes[at + 3]) } else { 255 };
                    for (sum, value) in sum.iter_mut().zip(&bytes[at..at + 3]) {
                        *sum += u32::from(*value) * opaque;
                    }
                    sum[3] += opaque;
                    count += 1;
                }
            }
            let color = |sum: u32, by: u32| sum.checked_div(by).unwrap_or(0).min(255) as u8;
            rgba.extend([
                color(sum[0], sum[3]),
                color(sum[1], sum[3]),
                color(sum[2], sum[3]),
                color(sum[3], count),
            ]);
        }
    }
    Some(Pixels {
        width: small_width as u32,
        height: small_height as u32,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pictures_with_and_without_alpha() {
        // Two pixels in a line, with two bytes that belong to nobody.
        let line = [1, 2, 3, 4, 5, 6, 0, 0];
        let picture = read((2, 2, 8, false, 8, 3, line.repeat(2))).unwrap();
        assert_eq!(picture.rgba[..8], [1, 2, 3, 255, 4, 5, 6, 255]);
        let picture = read((1, 1, 4, true, 8, 4, vec![1, 2, 3, 4])).unwrap();
        assert_eq!(picture.rgba, [1, 2, 3, 4]);
    }

    #[test]
    fn a_large_picture_gets_small() {
        let picture = read((640, 320, 1920, false, 8, 3, vec![9; 1920 * 320])).unwrap();
        assert_eq!((picture.width, picture.height), (64, 32));
        assert!(picture.rgba.chunks(4).all(|p| p == [9, 9, 9, 255]));
        let thin = read((2000, 1, 6000, false, 8, 3, vec![9; 6000])).unwrap();
        assert_eq!((thin.width, thin.height), (64, 1));
    }

    #[test]
    fn numbers_that_do_not_fit_are_refused() {
        let ok = || vec![0; 16];
        assert!(read((2, 2, 8, true, 8, 4, ok())).is_some());
        for bad in [
            (2, 2, 8, true, 8, 4, vec![0; 15]),
            (2, 2, 7, true, 8, 4, ok()),
            (2, 2, 8, false, 8, 4, ok()),
            (2, 2, 8, true, 16, 4, ok()),
            (0, 2, 8, true, 8, 4, ok()),
            (-2, 2, 8, true, 8, 4, ok()),
            (2, 2, -8, true, 8, 4, ok()),
            (2, 4096, i32::MAX, true, 8, 4, ok()),
            (i32::MAX, i32::MAX, i32::MAX, true, 8, 4, ok()),
        ] {
            assert_eq!(read(bad), None);
        }
    }
}
