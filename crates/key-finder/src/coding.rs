//! The few codes that keys are written in.

/// The checksum at the end of GitHub's and npm's tokens.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut sum = !0u32;
    for byte in bytes {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg());
        }
    }
    !sum
}

const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// A number as six letters and digits, as GitHub writes its checksums.
pub fn base62(mut number: u32) -> [u8; 6] {
    let mut text = [b'0'; 6];
    for place in text.iter_mut().rev() {
        *place = BASE62[(number % 62) as usize];
        number /= 62;
    }
    text
}

/// Base64, the usual and that for addresses, with or without `=` at its end.
pub fn base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut held, mut bits) = (0u32, 0);
    for letter in text.iter().filter(|b| !b.is_ascii_whitespace()) {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(bytes)
}

const BECH32: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";

fn bech32_sum(values: impl Iterator<Item = u8>) -> u32 {
    const STEPS: [u32; 5] = [
        0x3b6a_57b2,
        0x2650_8e6d,
        0x1ea1_19fa,
        0x3d42_33dd,
        0x2a14_62b3,
    ];
    values.fold(1, |sum, value| {
        let top = sum >> 25;
        let next = (sum & 0x1ff_ffff) << 5 ^ u32::from(value);
        (0..5)
            .filter(|i| top >> i & 1 == 1)
            .fold(next, |sum, i| sum ^ STEPS[i])
    })
}

fn bech32_name(name: &str) -> Vec<u8> {
    let name = name.to_lowercase();
    let high = name.bytes().map(|b| b >> 5);
    high.chain([0])
        .chain(name.bytes().map(|b| b & 31))
        .collect()
}

/// Whether the checksum of a key such as `AGE-SECRET-KEY-1...` is right. `name` is what stands before the last `1`.
pub fn bech32_is_right(name: &str, data: &[u8]) -> bool {
    let values: Option<Vec<u8>> = data
        .iter()
        .map(|b| {
            BECH32
                .iter()
                .position(|letter| *letter == b.to_ascii_lowercase())
                .map(|at| at as u8)
        })
        .collect();
    values.is_some_and(|values| bech32_sum(bech32_name(name).into_iter().chain(values)) == 1)
}

#[cfg(any(test, feature = "fake"))]
pub fn bech32_finish(name: &str, data: &[u8]) -> String {
    let values: Vec<u8> = data.iter().map(|b| b & 31).collect();
    let all = bech32_name(name)
        .into_iter()
        .chain(values.iter().copied())
        .chain([0; 6]);
    let sum = bech32_sum(all) ^ 1;
    let sum = (0..6).map(|i| (sum >> (5 * (5 - i)) & 31) as u8);
    values
        .iter()
        .copied()
        .chain(sum)
        .map(|v| char::from(BECH32[v as usize]).to_ascii_uppercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_sums() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(&base62(0), b"000000");
        assert_eq!(&base62(62 * 62 + 61), b"00010z");
        assert_eq!(base64(b"aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64(b"_-8").unwrap(), [0xff, 0xef]);
        assert!(base64(b"no!").is_none());
        // From the page that describes Bech32.
        assert!(bech32_is_right("a", b"2UEL5L"));
        assert!(!bech32_is_right("a", b"2UEL5Q"));
    }
}
