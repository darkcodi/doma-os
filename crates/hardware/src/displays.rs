//! The displays that are plugged in, by what they say about themselves (EDID).

use crate::files::Files;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Display {
    /// `DELL U2720Q`. The one of a laptop often has none.
    pub name: String,
    pub built_in: bool,
    /// From corner to corner.
    pub inches: Option<f32>,
    /// What it shows best.
    pub pixels: Option<(u32, u32)>,
}

/// `name` is that of its plug: `card1-eDP-1`.
pub(crate) fn read(files: &Files, name: &str) -> Display {
    let at = format!("sys/class/drm/{name}");
    let plug = name.split_once('-').map_or(name, |(_, plug)| plug);
    // The kernel lists the best one first.
    let pixels = files.read(format!("{at}/modes")).and_then(|modes| {
        let (width, height) = modes.lines().next()?.split_once('x')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    });
    let edid = std::fs::read(files.path(format!("{at}/edid"))).unwrap_or_default();
    Display {
        name: name_in(&edid).unwrap_or_default(),
        built_in: ["eDP", "LVDS", "DSI"]
            .iter()
            .any(|start| plug.starts_with(start)),
        inches: inches(&edid),
        pixels,
    }
}

/// Four pieces of 18 bytes, always at the same place. The first is what the display shows best.
fn pieces(edid: &[u8]) -> impl Iterator<Item = &[u8; 18]> {
    let pieces = edid.get(54..126).unwrap_or_default();
    pieces.as_chunks::<18>().0.iter()
}

fn name_in(edid: &[u8]) -> Option<String> {
    let piece = pieces(edid).find(|piece| piece[..4] == [0, 0, 0, 0xfc])?;
    let name = piece[5..].split(|byte| *byte == b'\n').next()?;
    Some(String::from_utf8_lossy(name).trim().into())
}

fn inches(edid: &[u8]) -> Option<f32> {
    let piece = pieces(edid).next()?;
    let part = |low: u8, high: u8| f32::from(low) + 256.0 * f32::from(high);
    let mut width = part(piece[12], piece[14] >> 4);
    let mut height = part(piece[13], piece[14] & 15);
    // Some only know it in centimeters.
    if piece[..2] == [0, 0] || width < 50.0 || height < 50.0 {
        (width, height) = (10.0 * f32::from(edid[21]), 10.0 * f32::from(edid[22]));
    }
    (width > 0.0 && height > 0.0).then(|| width.hypot(height) / 25.4)
}
