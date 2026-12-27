//! What can't be drawn with rectangles and letters, finished in every size.

use alloc::vec::Vec;

/// Four bytes for each pixel, as the firmware wants them.
pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

macro_rules! packed {
    ($($size:literal)*) => {
        [$(($size, include_bytes!(concat!(env!("OUT_DIR"), "/banner-", $size)))),*]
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

/// The houses at night, with the name, in one of the sizes of `scale::SIZES`.
pub fn banner(hundredths: u32) -> Picture {
    let found = PACKED.iter().find(|(size, _)| *size == hundredths);
    let all = unpack(found.unwrap_or(&PACKED[0]).1);
    let side = |place: usize| i32::from(u16::from_le_bytes([all[place], all[place + 1]]));
    let pixels = all[4..].as_chunks().0.iter();
    Picture {
        width: side(0),
        height: side(2),
        pixels: pixels.map(|pixel| u32::from_le_bytes(*pixel)).collect(),
    }
}
