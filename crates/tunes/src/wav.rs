//! Writes a sound as a WAV file with 16 bits, which every program reads.

use crate::{RATE, Sound};

pub fn bytes(sound: &Sound) -> Vec<u8> {
    let size = sound.len() as u32 * 4;
    let mut file = Vec::with_capacity(size as usize + 44);
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    // Plain numbers, on two sides.
    file.extend(1u16.to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 4).to_le_bytes());
    file.extend(4u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    for (left, right) in sound.sides[0].iter().zip(&sound.sides[1]) {
        for value in [left, right] {
            let value = (value.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
            file.extend(value.to_le_bytes());
        }
    }
    file
}
