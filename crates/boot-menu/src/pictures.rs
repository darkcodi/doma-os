//! What can't be drawn with rectangles and letters, finished in every size.

use alloc::vec::Vec;

/// Four bytes for each pixel, as the firmware wants them.
pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

pub struct Pictures {
    /// The houses at night, with the name.
    pub banner: Picture,
    /// By day, on the ground of the desktop.
    pub houses: Picture,
    /// Small, on a window.
    pub sign: Picture,
    pub warning: Picture,
}

macro_rules! packed {
    ($($size:literal)*) => {
        [$(($size, include_bytes!(concat!(env!("OUT_DIR"), "/pictures-", $size)))),*]
    };
}
static PACKED: [(u32, &[u8]); 9] = packed!(100 125 150 175 200 225 250 275 300);
static LETTERS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/letters"));

pub fn letters() -> [crate::letters::Font; 2] {
    crate::letters::read(&unpack(LETTERS))
}

fn unpack(packed: &[u8]) -> Vec<u8> {
    miniz_oxide::inflate::decompress_to_vec(packed).expect("what was packed while this was built")
}

impl Pictures {
    /// In one of the sizes of `scale::SIZES`.
    pub fn read(hundredths: u32) -> Pictures {
        let found = PACKED.iter().find(|(size, _)| *size == hundredths);
        let all = unpack(found.unwrap_or(&PACKED[0]).1);
        let mut rest = &all[..];
        let mut next = || {
            let side = |place: usize| i32::from(u16::from_le_bytes([rest[place], rest[place + 1]]));
            let (width, height) = (side(0), side(2));
            let (pixels, after) = rest[4..].split_at((width * height * 4) as usize);
            rest = after;
            let pixels = pixels.as_chunks().0.iter();
            Picture {
                width,
                height,
                pixels: pixels.map(|pixel| u32::from_le_bytes(*pixel)).collect(),
            }
        };
        Pictures {
            banner: next(),
            houses: next(),
            sign: next(),
            warning: next(),
        }
    }
}
