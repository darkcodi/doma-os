//! What the menu before the start takes along (`crates/boot-menu`). It has no files to read fonts and drawings from, and
//! nothing that could draw an SVG, so it gets finished pictures, and the letters as outlines.

use crate::Result;
use crate::assets::Assets;
use crate::logo::Logo;
use crate::pen::Pen;
use crate::theme::{self, BANNER};

/// The letters of a font as `Letters::packed` writes them.
pub fn letters(assets: &Assets, bold: bool) -> Vec<u8> {
    assets.letters(bold).packed(12)
}

/// Every picture in one size, in the order in which the menu knows them: the banner at night, and the houses on the ground
/// of the desktop. Four bytes for each pixel: blue, green, red and nothing, as the firmware wants them.
pub fn pictures(assets: &Assets, hundredths: u32) -> Result<Vec<(u32, u32, Vec<u8>)>> {
    let scale = f64::from(hundredths) / 100.0;
    let logo = Logo::new(assets.icon("64/doma")?);
    let mut banner = Pen::new(assets, BANNER, scale);
    theme::night(&mut banner);
    let (ground, light) = (assets.color("night"), assets.color("light"));
    theme::banner(&mut banner, Some(ground), &logo.night(), light);
    let mut houses = Pen::new(assets, (48, 48), scale);
    houses.fill([0, 0, 48, 48], assets.color("desk"));
    houses.put((0, 0, 48), &logo.day, 32);
    let mut small = Pen::new(assets, (32, 32), scale);
    small.fill([0, 0, 32, 32], assets.color("face"));
    small.put((0, 0, 32), &assets.icon("32/doma")?, 32);
    let mut warning = Pen::new(assets, (16, 16), scale);
    warning.fill([0, 0, 16, 16], assets.color("face"));
    warning.put((0, 0, 16), &assets.icon("16/warning")?, 16);
    [banner, houses, small, warning]
        .into_iter()
        .map(|pen| {
            let picture = pen.picture()?;
            let pixels = picture.data().as_chunks().0.iter();
            let pixels = pixels.flat_map(|[red, green, blue, _]| [*blue, *green, *red, 0]);
            Ok((picture.width(), picture.height(), pixels.collect()))
        })
        .collect()
}
