//! What is on the display of a machine.

use std::collections::BTreeSet;

pub type Color = [u8; 3];

/// Each pixel has three bytes: red, green and blue.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

impl Picture {
    /// From the format that QEMU and ImageMagick write: PPM, with 255 as the most.
    pub fn from_ppm(file: &[u8]) -> Option<Picture> {
        let mut parts = file.splitn(4, |byte| *byte == b'\n');
        let (kind, size, most) = (parts.next()?, parts.next()?, parts.next()?);
        let (width, height) = str::from_utf8(size).ok()?.split_once(' ')?;
        let picture = Picture {
            width: width.parse().ok()?,
            height: height.parse().ok()?,
            bytes: parts.next()?.to_vec(),
        };
        let whole = picture.bytes.len() == picture.width * picture.height * 3;
        (kind == b"P6" && most == b"255" && whole).then_some(picture)
    }

    pub fn at(&self, x: usize, y: usize) -> Color {
        let start = (y * self.width + x) * 3;
        [
            self.bytes[start],
            self.bytes[start + 1],
            self.bytes[start + 2],
        ]
    }

    /// A part of it.
    pub fn part(&self, x: usize, y: usize, width: usize, height: usize) -> Picture {
        let row = |y: usize| &self.bytes[(y * self.width + x) * 3..][..width * 3];
        Picture {
            width,
            height,
            bytes: (y..y + height).flat_map(row).copied().collect(),
        }
    }

    pub fn pixels(&self) -> impl Iterator<Item = Color> {
        self.bytes.as_chunks().0.iter().copied()
    }

    pub fn colors(&self) -> BTreeSet<Color> {
        self.pixels().collect()
    }
}

/// A failed `assert_eq!` doesn't print three million numbers.
impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} x {} pixels in {} colors",
            self.width,
            self.height,
            self.colors().len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_cut_out_of_the_middle() {
        let mut file = b"P6\n4 3\n255\n".to_vec();
        file.extend((0..12).flat_map(|n| [n, 0, 9]));
        let picture = Picture::from_ppm(&file).unwrap();
        assert_eq!(picture.at(3, 1), [7, 0, 9]);
        let part = picture.part(1, 1, 2, 2);
        assert_eq!(
            part.pixels().collect::<Vec<_>>(),
            [[5, 0, 9], [6, 0, 9], [9, 0, 9], [10, 0, 9]]
        );
        assert_eq!(Picture::from_ppm(b"P6\n4 3\n255\nshort"), None);
    }
}
