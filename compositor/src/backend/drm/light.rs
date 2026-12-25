//! The night light: how warm a color temperature is, and how a graphics card shows it.
//!
//! The card changes the colors on their way to the display. Nothing is drawn again, screenshots keep their colors, and it costs
//! nothing at rest. Cards can do this in one of three ways. The first one that works is taken: a table for the brightness of
//! each color, a matrix of colors, and the table that older drivers have.

use std::os::fd::AsFd;

use smithay::{
    backend::drm::DrmDevice,
    reexports::drm::control::{Device, crtc, property},
};

/// The light of an ordinary display. Nothing is changed from here on.
const DAY: u32 = 6500;
/// The warmest light that the formula is good for, and the warmest one that can be set, which is nearly red.
const LAMP: u32 = 1700;
const EMBER: (u32, [f64; 3]) = (1000, [1.0, 0.18, 0.0]);

/// How much of red, green and blue is left at this temperature, from 0 to 1, as numbers in a picture count.
pub fn colors(kelvin: Option<u32>) -> [f64; 3] {
    let Some(kelvin) = kelvin.filter(|kelvin| *kelvin < DAY) else {
        return [1.0; 3];
    };
    if kelvin < LAMP {
        let (coldest, ember) = EMBER;
        let lamp = colors(Some(LAMP));
        let part = f64::from(kelvin.max(coldest) - coldest) / f64::from(LAMP - coldest);
        return [0, 1, 2].map(|color| ember[color] + (lamp[color] - ember[color]) * part);
    }
    let now = glow(f64::from(kelvin));
    let day = glow(f64::from(DAY));
    let parts = [0, 1, 2].map(|color| (now[color] / day[color]).max(0.0));
    let most = parts.iter().copied().fold(f64::MIN_POSITIVE, f64::max);
    // From the amount of light to numbers in a picture.
    parts.map(|part| (part / most).powf(1.0 / 2.2))
}

/// The light of something this hot, as amounts of red, green and blue.
fn glow(kelvin: f64) -> [f64; 3] {
    // The color of a black body, by Kim and others, good between 1667 and 25000 K.
    let t = 1000.0 / kelvin;
    let x = if kelvin <= 4000.0 {
        -0.266_123_9 * t.powi(3) - 0.234_358_9 * t.powi(2) + 0.877_695_6 * t + 0.179_910
    } else {
        -3.025_846_9 * t.powi(3) + 2.107_037_9 * t.powi(2) + 0.222_634_7 * t + 0.240_390
    };
    let y = if kelvin <= 2222.0 {
        -1.106_381_4 * x.powi(3) - 1.348_110_2 * x.powi(2) + 2.185_558_32 * x - 0.202_196_83
    } else if kelvin <= 4000.0 {
        -0.954_947_6 * x.powi(3) - 1.374_185_93 * x.powi(2) + 2.091_370_15 * x - 0.167_488_67
    } else {
        3.081_758_0 * x.powi(3) - 5.873_386_70 * x.powi(2) + 3.751_129_97 * x - 0.370_014_83
    };
    let (big_x, big_z) = (x / y, (1.0 - x - y) / y);
    // To the red, green and blue of sRGB.
    [
        3.2406 * big_x - 1.5372 - 0.4986 * big_z,
        -0.9689 * big_x + 1.8758 + 0.0415 * big_z,
        0.0557 * big_x - 0.2040 + 1.0570 * big_z,
    ]
}

/// The brightness of one color for every step of a table.
fn table(steps: usize, part: f64) -> Vec<u16> {
    let last = steps.saturating_sub(1).max(1) as f64;
    (0..steps)
        .map(|step| (step as f64 / last * part * f64::from(u16::MAX)).round() as u16)
        .collect()
}

/// As the kernel reads it: red, green, blue and nothing, 16 bits each.
fn table_bytes(steps: usize, parts: [f64; 3]) -> Vec<u8> {
    let [red, green, blue] = parts.map(|part| table(steps, part));
    let mut bytes = Vec::with_capacity(steps * 8);
    for step in 0..steps {
        for value in [red[step], green[step], blue[step], 0] {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
    }
    bytes
}

/// Nine numbers with 32 bits before and 32 after the point.
fn matrix_bytes(parts: [f64; 3]) -> Vec<u8> {
    let one = (1_u64 << 32) as f64;
    (0..9)
        .flat_map(|index| {
            let value = match index % 4 {
                0 => (parts[index / 4] * one) as u64,
                _ => 0,
            };
            value.to_ne_bytes()
        })
        .collect()
}

/// Shows this temperature on a display. Returns whether the card can do it.
pub fn show(device: &DrmDevice, crtc: crtc::Handle, kelvin: Option<u32>) -> bool {
    let parts = colors(kelvin);
    let shown = by_property(device, crtc, "GAMMA_LUT", |device| {
        let (_, steps) = find(device, crtc, "GAMMA_LUT_SIZE")?;
        let steps = usize::try_from(steps).ok().filter(|steps| *steps > 1)?;
        Some(table_bytes(steps, parts))
    }) || by_property(device, crtc, "CTM", |_| Some(matrix_bytes(parts)))
        || by_old_table(device, crtc, parts);
    if !shown && parts != [1.0; 3] {
        tracing::warn!("This graphics card can't show warmer colors");
    }
    shown
}

fn by_property(
    device: &DrmDevice,
    crtc: crtc::Handle,
    name: &str,
    content: impl FnOnce(&DrmDevice) -> Option<Vec<u8>>,
) -> bool {
    let Some((property, before)) = find(device, crtc, name) else {
        return false;
    };
    let Some(mut content) = content(device) else {
        return false;
    };
    let result = drm_ffi::mode::create_property_blob(device.as_fd(), &mut content)
        .and_then(|blob| device.set_property(crtc, property, blob.blob_id.into()));
    if let Err(error) = &result {
        tracing::debug!("{name} can't be set: {error}");
        return false;
    }
    // The kernel keeps what is in use, so the old one can go.
    if before != 0
        && let Err(error) = device.destroy_property_blob(before)
    {
        tracing::trace!("The old {name} belonged to somebody else: {error}");
    }
    true
}

fn by_old_table(device: &DrmDevice, crtc: crtc::Handle, parts: [f64; 3]) -> bool {
    let steps = match device.get_crtc(crtc) {
        Ok(info) if info.gamma_length() > 1 => info.gamma_length() as usize,
        _ => return false,
    };
    let [red, green, blue] = parts.map(|part| table(steps, part));
    device.set_gamma(crtc, &red, &green, &blue).is_ok()
}

fn find(
    device: &DrmDevice,
    crtc: crtc::Handle,
    name: &str,
) -> Option<(property::Handle, property::RawValue)> {
    let properties = device.get_properties(crtc).ok()?;
    properties.into_iter().find(|(property, _)| {
        device
            .get_property(*property)
            .is_ok_and(|info| info.name().to_str() == Ok(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_day_nothing_changes() {
        for kelvin in [None, Some(6500), Some(9000)] {
            assert_eq!(colors(kelvin), [1.0; 3]);
        }
    }

    #[test]
    fn warmer_means_less_blue_and_never_more_of_anything() {
        let mut before = colors(Some(6400));
        for kelvin in (1000..6400).rev().step_by(100) {
            let [red, green, blue] = colors(Some(kelvin));
            assert_eq!(red, 1.0, "{kelvin} K");
            assert!(green <= before[1] && blue <= before[2], "{kelvin} K");
            assert!((0.0..=1.0).contains(&blue) && blue <= green, "{kelvin} K");
            before = [red, green, blue];
        }
    }

    #[test]
    fn the_usual_evening_looks_like_a_lamp() {
        // What other night lights show at 3400 K, within a few hundredths.
        let [_, green, blue] = colors(Some(3400));
        assert!((green - 0.76).abs() < 0.05, "{green}");
        assert!((blue - 0.55).abs() < 0.07, "{blue}");
    }

    #[test]
    fn a_table_goes_from_black_to_the_color() {
        assert_eq!(table(256, 1.0)[0], 0);
        assert_eq!(table(256, 1.0)[255], u16::MAX);
        assert_eq!(table(256, 0.5)[255], 32768);
        assert_eq!(table(1, 0.5).len(), 1);
        let bytes = table_bytes(1024, [1.0, 0.5, 0.0]);
        assert_eq!(bytes.len(), 1024 * 8);
        assert_eq!(bytes[1023 * 8..][..4], [255, 255, 0, 128]);
    }

    #[test]
    fn a_matrix_leaves_colors_apart() {
        let bytes = matrix_bytes([1.0, 0.5, 0.25]);
        let numbers: Vec<u64> = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|bytes| u64::from_ne_bytes(*bytes))
            .collect();
        let one = 1_u64 << 32;
        assert_eq!(numbers, [one, 0, 0, 0, one / 2, 0, 0, 0, one / 4]);
    }
}
