//! Pictures that other programs send. Every length is checked, because a wrong one would otherwise end in a crash.

use crate::model::tray::Pixels;

/// Width, height, and A, R, G, B for each pixel, as `org.kde.StatusNotifierItem` has it.
pub type Pixmap = (i32, i32, Vec<u8>);

/// Enough for 16 logical pixels on any display.
const ENOUGH: u32 = 48;
/// Nobody needs a larger icon, and it would only take memory.
const MOST: u32 = 1024;

/// Telegram Desktop's Linux tray has no mute flag. Its own palettes use the same opaque
/// `trayCounterBgMute` behind the digits. Only trust a patch in that corner, not a grey logo.
pub(super) fn telegram_muted(picture: &Pixels) -> bool {
    let side = picture.width as usize;
    if side < 16 || picture.width != picture.height {
        return false;
    }
    let mut grey = 0;
    for (y, row) in picture
        .rgba
        .as_chunks::<4>()
        .0
        .chunks_exact(side)
        .enumerate()
    {
        for pixel in &row[side / 2..] {
            if *pixel == [136, 136, 136, 255] {
                if y < side / 4 {
                    return false;
                }
                if y >= side / 2 {
                    grey += 1;
                }
            }
        }
    }
    // Even a single digit leaves well over a quarter of the lower right quadrant filled.
    grey >= side * side / 16
}

/// The best of several sizes: the smallest one that is large enough, or else the largest.
pub fn best(pixmaps: Vec<Pixmap>) -> Option<Pixels> {
    pixmaps
        .into_iter()
        .filter_map(check)
        .min_by_key(|(width, height, _)| {
            let size = *width.min(height);
            if size >= ENOUGH {
                (0, size)
            } else {
                (1, u32::MAX - size)
            }
        })
        .map(|(width, height, argb)| {
            let rgba = argb
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[1], p[2], p[3], p[0]])
                .collect();
            smaller(Pixels {
                width,
                height,
                rgba,
            })
        })
        // Some send an empty picture instead of none.
        .filter(|picture| picture.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 0))
}

fn check((width, height, argb): Pixmap) -> Option<(u32, u32, Vec<u8>)> {
    let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    let fits = (1..=MOST).contains(&width) && (1..=MOST).contains(&height);
    (fits && argb.len() == width as usize * height as usize * 4).then_some((width, height, argb))
}

/// Puts several pixels together into one, as long as enough are left.
fn smaller(picture: Pixels) -> Pixels {
    let by = picture.width.min(picture.height) / ENOUGH;
    if by < 2 {
        return picture;
    }
    let (width, height) = (picture.width / by, picture.height / by);
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u32; 4];
            for (dx, dy) in (0..by).flat_map(|dy| (0..by).map(move |dx| (dx, dy))) {
                let at = ((y * by + dy) * picture.width + x * by + dx) as usize * 4;
                let pixel = &picture.rgba[at..at + 4];
                let alpha = u32::from(pixel[3]);
                // A pixel that can't be seen has no color either.
                for (sum, value) in sum.iter_mut().zip(&pixel[..3]) {
                    *sum += u32::from(*value) * alpha;
                }
                sum[3] += alpha;
            }
            let color = |sum: u32, alpha: u32| sum.checked_div(alpha).unwrap_or(0).min(255) as u8;
            rgba.extend([
                color(sum[0], sum[3]),
                color(sum[1], sum[3]),
                color(sum[2], sum[3]),
                (sum[3] / (by * by)).min(255) as u8,
            ]);
        }
    }
    Pixels {
        width,
        height,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixmap(size: i32) -> Pixmap {
        (size, size, [200, 10, 20, 30].repeat((size * size) as usize))
    }

    #[test]
    fn only_telegrams_muted_badge_in_the_corner_counts() {
        let grey = [255, 136, 136, 136];
        for size in [16, 22, 32, 48, 64, 128, 256] {
            let mut image = pixmap(size);
            let side = size as usize;
            let muted = |p| telegram_muted(&best(vec![p]).unwrap());
            image.2[(side * side - 1) * 4..].copy_from_slice(&grey);
            assert!(!muted(image.clone()), "one stray pixel");
            // A round, one-digit badge. The two extra dots for hundreds only make it wider.
            let radius = side / 4;
            let center = side - radius;
            for (y, row) in image.2.chunks_exact_mut(side * 4).enumerate() {
                for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    if x.abs_diff(center).pow(2) + y.abs_diff(center).pow(2) < radius.pow(2) {
                        pixel.copy_from_slice(if x == center { &[255; 4] } else { &grey });
                    }
                }
            }
            assert!(muted(image.clone()), "a muted badge at {side}");
            image.2 = grey.repeat(side * side);
            assert!(!muted(image), "a monochrome icon");
        }
    }

    #[test]
    fn takes_the_size_that_fits_best() {
        let width = |sizes: &[i32]| {
            best(sizes.iter().map(|s| pixmap(*s)).collect())
                .unwrap()
                .width
        };
        assert_eq!(width(&[16, 24, 32]), 32);
        assert_eq!(width(&[16, 64, 256]), 64);
        assert_eq!(width(&[48, 64]), 48);
        assert_eq!(width(&[256]), 51, "five by five become one");
    }

    #[test]
    fn colors_change_places_and_survive_getting_smaller() {
        for size in [2, 256] {
            let picture = best(vec![pixmap(size)]).unwrap();
            assert_eq!(picture.rgba[..4], [10, 20, 30, 200]);
            assert_eq!(
                picture.rgba.len(),
                picture.width as usize * picture.height as usize * 4
            );
        }
    }

    #[test]
    fn a_wrong_length_or_size_is_no_picture() {
        for bad in [
            (2, 2, vec![255; 15]),
            (2, 2, vec![255; 17]),
            (0, 0, vec![]),
            (-1, -4, vec![255; 16]),
            (i32::MAX, i32::MAX, vec![255; 4]),
            (2048, 1, vec![255; 8192]),
            (1, 1, vec![0, 255, 255, 255]),
        ] {
            assert_eq!(best(vec![bad]), None);
        }
        assert_eq!(best(vec![]), None);
        assert!(
            best(vec![(2, 2, vec![1]), pixmap(4)]).is_some(),
            "the others still count"
        );
    }
}
