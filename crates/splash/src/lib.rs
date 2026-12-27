//! Draws the screen that asks for the passphrase of the disk, and both boot menus, from Doma's own logo, colors and font.
//! `main.rs` says when.

pub mod assets;
pub mod firmware;
mod letters;
mod logo;
pub mod menu;
pub mod pen;
mod steps;
pub mod theme;
pub mod words;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use assets::Assets;
use pen::Pen;

pub type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How large things are, in hundredths. doma.script takes the one that suits the display.
pub const SIZES: [u32; 9] = [100, 125, 150, 175, 200, 225, 250, 275, 300];

/// Draws the same picture in every size.
struct Everywhere<'a> {
    assets: &'a Assets,
    out: PathBuf,
}

impl<'a> Everywhere<'a> {
    fn new(assets: &'a Assets, out: &Path) -> Self {
        Everywhere {
            assets,
            out: out.into(),
        }
    }

    fn draw(&self, name: &str, size: (i32, i32), draw: impl Fn(&mut Pen)) -> Result {
        for hundredths in SIZES {
            let mut pen = Pen::new(self.assets, size, f64::from(hundredths) / 100.0);
            draw(&mut pen);
            pen.save(&self.out.join(format!("{hundredths}/{name}.png")))?;
        }
        Ok(())
    }

    /// A line of 14 pixels. Its letters stand on the eleventh.
    fn line(&self, name: &str, width: i32, text: &str, color: &str, style: pen::Style) -> Result {
        self.draw(name, (width, 14), |pen| pen.text(1, 11, text, color, style))
    }
}
