//! The middle of a picture, for a photo that stands beside a name.

use crate::{Problem, Small, small};
use std::path::Path;

/// The square in the middle of a picture, no wider than this. Whoever made the file may have made any picture of it.
pub fn square(file: &Path, side: u32) -> Result<Small, Problem> {
    Ok(middle(small(file, side)?))
}

fn middle(whole: Small) -> Small {
    let side = whole.width.min(whole.height);
    if whole.width == whole.height {
        return whole;
    }
    let left = ((whole.width - side) / 2) as usize;
    let above = ((whole.height - side) / 2) as usize;
    let rows = whole.pixels.chunks_exact(whole.width.max(1) as usize);
    let rows = rows.skip(above).take(side as usize);
    Small {
        width: side,
        height: side,
        pixels: rows
            .flat_map(|row| &row[left..left + side as usize])
            .copied()
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_is_as_wide_as_high() {
        let of = |width: u32, height: u32| {
            let pixels = (0..width * height).map(|at| [at as u8, 0, 0, 255]);
            let small = Small {
                width,
                height,
                pixels: pixels.collect(),
            };
            let square = middle(small);
            assert_eq!(square.pixels.len() as u32, square.width * square.height);
            let first = square.pixels.first().map(|pixel| pixel[0]);
            (square.width, square.height, first)
        };
        assert_eq!(of(4, 2), (2, 2, Some(1)));
        assert_eq!(of(2, 6), (2, 2, Some(4)));
        assert_eq!(of(3, 3), (3, 3, Some(0)));
        assert_eq!(of(9, 0), (0, 0, None));
    }
}
