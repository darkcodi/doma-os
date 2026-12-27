//! How large everything is: the same as on the screen for the passphrase, which comes next (`nix/splash/size.sh`).

/// The sizes there are pictures for, in hundredths.
pub const SIZES: [u32; 9] = [100, 125, 150, 175, 200, 225, 250, 275, 300];

/// In hundredths. `wanted` is what the computer is set to. `edid` is what the display says about itself, if the firmware
/// passes it on.
pub fn scale(wanted: Option<u32>, edid: Option<&[u8]>, (width, height): (u32, u32)) -> u32 {
    // The dialog always has to fit.
    let most = (width * 100 / 640).min(height * 100 / 480).max(100);
    let scale = wanted
        .or_else(|| of_display(edid?))
        .unwrap_or(match height {
            0..=1500 => 100,
            1501..=1700 => 150,
            1701..=2100 => 175,
            _ => 200,
        });
    let mut sizes = SIZES.into_iter().rev();
    sizes.find(|size| *size <= scale.min(most)).unwrap_or(100)
}

/// The number of quarters that is nearest to what suits its dots for each inch.
fn of_display(edid: &[u8]) -> Option<u32> {
    let at = |place: usize| edid.get(place).copied().map(u32::from);
    let (across, down) = (at(21)? * 10, at(22)? * 10);
    let width = at(56)? + (at(58)? >> 4 << 8);
    let height = at(59)? + (at(61)? >> 4 << 8);
    if across < 100 || down < 60 || (across, down) == (160, 90) || (across, down) == (160, 100) {
        return Some(100);
    }
    // The firmware doesn't say whether a display is built in. The large ones never are.
    let ordinary: u64 = if across < 400 { 135 } else { 110 };
    let most = (width * 4 / 960).min(height * 4 / 540).min(12);
    let square = |number: u32| u64::from(number).pow(2);
    let mut quarters = 4;
    while quarters < most
        && square(2 * quarters + 1) * (square(across) + square(down)) * ordinary.pow(2) * 100
            <= (square(width) + square(height)) * 64516 * 64
    {
        quarters += 1;
    }
    Some(quarters * 25)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(across: u8, down: u8, width: u32, height: u32) -> [u8; 128] {
        let mut edid = [0; 128];
        (edid[21], edid[22]) = (across, down);
        (edid[56], edid[58]) = (width as u8, (width >> 8 << 4) as u8);
        (edid[59], edid[61]) = (height as u8, (height >> 8 << 4) as u8);
        edid
    }

    #[test]
    fn a_laptop_gets_larger_letters_than_a_display_on_a_desk() {
        let of = |edid: [u8; 128], size| scale(None, Some(&edid), size);
        assert_eq!(of(display(31, 17, 1920, 1080), (1920, 1080)), 125);
        assert_eq!(of(display(31, 17, 2560, 1440), (2560, 1440)), 150);
        assert_eq!(of(display(53, 30, 1920, 1080), (1920, 1080)), 100);
        assert_eq!(of(display(0, 0, 1920, 1080), (1920, 1080)), 100);
        // What the computer is set to goes first, as long as the dialog fits.
        let edid = display(31, 17, 1920, 1080);
        assert_eq!(scale(Some(150), Some(&edid), (1920, 1080)), 150);
        assert_eq!(scale(Some(300), Some(&edid), (1024, 768)), 150);
        assert_eq!(scale(Some(140), None, (1920, 1080)), 125);
        assert_eq!(scale(None, None, (3840, 2160)), 200);
        assert_eq!(scale(None, Some(&[0; 3]), (800, 600)), 100);
    }
}
