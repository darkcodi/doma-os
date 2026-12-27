//! What the menu before the start takes along (`crates/boot-menu`). It has no files to read fonts and drawings from, and
//! nothing that could draw an SVG, so it gets a finished picture, and the letters as outlines.

use crate::Result;
use crate::assets::Assets;
use crate::logo::Logo;
use crate::pen::Pen;
use crate::theme::{self, BANNER};

/// The letters of a font as `Letters::packed` writes them.
pub fn letters(assets: &Assets, bold: bool) -> Vec<u8> {
    assets.letters(bold).packed(12)
}

/// The houses at night in one size: the width, the height, and four bytes for each pixel, which are blue, green, red and
/// nothing, as the firmware wants them.
pub fn banner(assets: &Assets, hundredths: u32) -> Result<(u32, u32, Vec<u8>)> {
    let logo = Logo::new(assets.icon("64/doma")?);
    let mut banner = Pen::new(assets, BANNER, f64::from(hundredths) / 100.0);
    theme::night(&mut banner);
    let (ground, light) = (assets.color("night"), assets.color("light"));
    theme::banner(&mut banner, Some(ground), &logo.night(), light);
    let picture = banner.picture()?;
    let pixels = picture.data().as_chunks().0.iter();
    let pixels = pixels.flat_map(|[red, green, blue, _]| [*blue, *green, *red, 0]);
    Ok((picture.width(), picture.height(), pixels.collect()))
}
